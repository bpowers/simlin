// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Values to WebAssembly.
//!
//! A value is worked out on the stack where it is first wanted, and held in a
//! local if it is wanted again. What only one arm of a choice wants is worked out
//! there, and what others want too is before the choice. A value that was held in
//! an arm is worked out again if it is wanted after it, or read from its place if
//! it has one by then, which is always right, since what a value is made of stays as
//! it is until the value is stored ([`super::values`]).

use super::asm::*;
use super::tables::Curve;
use super::values::{Act, Choice, Id, Part, Value};
use super::{BINARY, FUNCTIONS, TERNARY, UNARY};
use crate::arithmetic::{approx_eq, truthy};
use crate::ir::{Binary, Reducer, Ternary, Unary};
use crate::machine::nothing;
use simlin_base::names::Map;

/// What every function is given: where the memory of a run is, where the numbers
/// of its lookup tables are, and what it gives back to the engine's functions.
pub const PARAMETERS: &[u8] = &[I32, I32, I32];
const MEMORY: u32 = 0;
const NUMBERS: u32 = 1;
const LENT: u32 = 2;

/// Work that is less than this is done whether or not it turns out to be wanted.
const CHEAP: u32 = 6;

/// The numbers equal to one, as equations mean it: the least and the greatest.
pub type Ranges = Map<u64, (f64, f64)>;

struct Writer<'a> {
    part: &'a Part,
    ranges: &'a mut Ranges,
    code: Code,
    locals: Locals,
    /// Which of `FUNCTIONS` it calls.
    calls: Vec<usize>,
    /// The local that has each value, if one has.
    held: Vec<Option<u32>>,
    /// The place that has each value, once it is stored.
    stored: Vec<Option<u32>>,
    /// How many times each is still wanted.
    left: Vec<u32>,
    /// The values that are held since the outermost arm of a choice began, in
    /// order.
    in_arms: Vec<Id>,
    arms: u32,
}

/// A module whose function does what a part does.
pub fn write(part: &Part, ranges: &mut Ranges) -> Vec<u8> {
    let mut w = Writer {
        part,
        ranges,
        code: Code::default(),
        locals: Locals::new(PARAMETERS.len()),
        calls: Vec::new(),
        held: vec![None; part.values.len()],
        stored: vec![None; part.values.len()],
        left: part.uses.clone(),
        in_arms: Vec::new(),
        arms: 0,
    };
    for act in &part.acts {
        match *act {
            Act::Store(place, value) => {
                w.code.get(MEMORY);
                w.number(value);
                w.code.store(place);
                w.stored[value as usize] = Some(place);
            }
            Act::Interpret(from, to) => {
                w.code.get(LENT);
                w.code.i32(from as i32);
                w.code.i32(to as i32);
                w.call("interpret");
            }
        }
    }
    let imports: Vec<&Import> = w.calls.iter().map(|&f| &FUNCTIONS[f]).collect();
    module(&imports, PARAMETERS, &w.locals, &w.code)
}

impl Writer<'_> {
    fn call(&mut self, name: &str) {
        let f = FUNCTIONS.iter().position(|f| f.name.ends_with(name));
        let f = f.expect("the engine has it");
        let known = self.calls.iter().position(|&known| known == f);
        self.code.call(known.unwrap_or(self.calls.len()) as u32);
        if known.is_none() {
            self.calls.push(f);
        }
    }

    fn of(&self, v: Id) -> Value {
        self.part.values[v as usize]
    }

    /// What `value` leaves for a value: a truth is an integer, and so is where
    /// something is.
    fn type_of(&self, v: Id) -> u8 {
        match self.of(v) {
            Value::Found(..) | Value::Row(..) => I32,
            _ if self.is_truth(v) => I32,
            _ => F64,
        }
    }

    /// Whether a value is 0 or 1 by what it is.
    fn is_truth(&self, v: Id) -> bool {
        use Binary::{And, Eq, Ge, Gt, Le, Lt, Ne, Or};
        match self.of(v) {
            Value::Binary(op, ..) => matches!(op, Lt | Le | Gt | Ge | Eq | Ne | And | Or),
            Value::Unary(op, _) => op == Unary::Not,
            _ => false,
        }
    }

    /// Puts a value on the stack as a number.
    fn number(&mut self, v: Id) {
        self.value(v);
        if self.is_truth(v) {
            self.code.ops(&[F64_FROM_I32]);
        }
    }

    /// Puts on the stack whether a value holds, which any but 0 does, and what is
    /// not a number too.
    fn truth(&mut self, v: Id) {
        if let Value::Number(n) = self.of(v) {
            return self.code.i32(i32::from(truthy(n)));
        }
        self.value(v);
        if !self.is_truth(v) {
            // All that is equal to 0 is within this of it.
            self.code.ops(&[F64_ABS]);
            self.code.f64(f64::EPSILON);
            self.code.ops(&[F64_LE, I32_EQZ]);
        }
    }

    /// Puts a value on the stack, from where it is held or worked out.
    fn value(&mut self, v: Id) {
        if let Value::Number(n) = self.of(v) {
            return self.code.f64(n);
        }
        let left = &mut self.left[v as usize];
        *left = left.saturating_sub(1);
        let wanted = *left > 0;
        if let Some(local) = self.held[v as usize] {
            self.code.get(local);
            if !wanted {
                self.let_go(v);
            }
            return;
        }
        match self.stored[v as usize] {
            // What was put there may be made of what was there before.
            Some(place) if !self.is_truth(v) => {
                self.code.get(MEMORY);
                self.code.load(place);
            }
            _ => self.work_out(v),
        }
        // A choice may have left it in a local.
        if wanted && self.held[v as usize].is_none() {
            let local = self.locals.take(self.type_of(v));
            self.code.tee(local);
            self.hold(v, local);
        }
    }

    fn hold(&mut self, v: Id, local: u32) {
        self.held[v as usize] = Some(local);
        if self.arms > 0 {
            self.in_arms.push(v);
        }
    }

    fn let_go(&mut self, v: Id) {
        if let Some(local) = self.held[v as usize].take() {
            self.locals.give(local);
        }
    }

    /// What is done in an arm of a choice. What is first held there may not have
    /// been worked out after it.
    fn arm(&mut self, work: impl FnOnce(&mut Self)) {
        let from = self.in_arms.len();
        self.arms += 1;
        work(self);
        self.arms -= 1;
        for v in self.in_arms.split_off(from) {
            self.let_go(v);
        }
    }

    /// Works out what is in a value that others want too, before an arm that has the
    /// value: each arm would work it out by itself.
    fn ahead(&mut self, v: Id) {
        if self.cost(v) == 0 {
            return;
        }
        if self.left[v as usize] > 1 {
            self.work_out(v);
            if self.held[v as usize].is_none() {
                let local = self.locals.take(self.type_of(v));
                self.code.set(local);
                self.hold(v, local);
            } else {
                self.code.ops(&[DROP]);
            }
            return;
        }
        let part = self.part;
        if let Value::Chosen(choice, _) = self.of(v) {
            let choice = &part.choices[choice as usize];
            self.ahead(choice.condition);
            let arms = part
                .list(choice.then)
                .iter()
                .chain(part.list(choice.otherwise));
            arms.for_each(|&v| self.ahead(v));
        } else {
            part.parts(self.of(v), &mut |v| self.ahead(v));
        }
    }

    fn cost(&self, v: Id) -> u32 {
        let is_stored = self.stored[v as usize].is_some() && !self.is_truth(v);
        if is_stored || self.held[v as usize].is_some() {
            0
        } else {
            self.part.cost[v as usize]
        }
    }

    /// Has a local for as long as `f` needs it.
    fn with_local(&mut self, ty: u8, f: impl FnOnce(&mut Self, u32)) {
        let local = self.locals.take(ty);
        f(self, local);
        self.locals.give(local);
    }

    /// Has the two numbers on the stack in locals.
    fn with_two(&mut self, f: impl FnOnce(&mut Self, u32, u32)) {
        self.with_local(F64, |w, right| {
            w.with_local(F64, |w, left| {
                w.code.set(right);
                w.code.set(left);
                f(w, left, right);
            });
        });
    }

    /// Of two locals the first if `op` holds for it and the second, else the
    /// second.
    fn first_if(&mut self, op: u8, first: u32, second: u32) {
        [first, second, first, second]
            .into_iter()
            .for_each(|l| self.code.get(l));
        self.code.ops(&[op, SELECT]);
    }

    fn work_out(&mut self, v: Id) {
        match self.of(v) {
            Value::Number(_) => unreachable!("`value` has those"),
            Value::At(place) => {
                self.code.get(MEMORY);
                self.code.load(place);
            }
            Value::Unary(op, a) => self.unary(op, a),
            Value::Binary(op, a, b) => self.binary(op, a, b),
            Value::Ternary(op, a, b, c) => self.ternary(op, [a, b, c]),
            Value::Fold(reducer, list) => self.with_local(F64, |w, so_far| {
                w.code.f64(nothing(reducer));
                w.code.set(so_far);
                for &x in w.part.list(list) {
                    w.number(x);
                    w.combine(reducer, so_far);
                }
                w.code.get(so_far);
            }),
            Value::Select(reducer, weighs, list, none) => {
                let pairs = self.part.list(list).chunks(2);
                let pairs = pairs.map(|p| (p[0], p[1])).collect();
                self.select(reducer, weighs, pairs, none)
            }
            Value::Chosen(choice, which) => self.choice(choice, which),
            Value::Found(curve, x, hint) => {
                self.code.get(LENT);
                self.code.i32(curve.grid as i32);
                self.code.i32(curve.len as i32);
                self.number(x);
                self.code.i32(hint as i32);
                self.call("find");
            }
            Value::Row(curve, found) => self.in_grid(found, curve.stride),
            Value::Past(curve, x, found) => {
                self.number(x);
                self.in_grid(found, 1);
                self.code.load(curve.grid);
                self.code.ops(&[F64_SUB]);
            }
            Value::OnCurve(curve, found, row, past) => self.on_curve(curve, found, row, past),
            Value::Lookup(table, mode, x, hint) => {
                self.code.get(LENT);
                self.code.i32(table as i32);
                self.code.i32(mode as i32);
                self.number(x);
                self.code.i32(hint as i32);
                self.call("lookup");
            }
        }
    }

    /// Where the numbers of tables start, and `stride` numbers on for each point
    /// that a search went past. What a search finds is twice the point, and one
    /// more if the point has the value.
    fn in_grid(&mut self, found: Id, stride: u32) {
        self.value(found);
        self.code.i32(1);
        self.code.ops(&[I32_SHR_U]);
        self.code.i32(stride as i32 * 8);
        self.code.ops(&[I32_MUL]);
        self.code.get(NUMBERS);
        self.code.ops(&[I32_ADD]);
    }

    fn on_curve(&mut self, curve: Curve, found: Id, row: Id, past: Id) {
        self.with_local(F64, |w, there| {
            w.value(row);
            w.code.load(curve.at);
            w.code.tee(there);
            w.number(past);
            w.value(row);
            w.code.load(curve.at + 1);
            w.code.ops(&[F64_MUL]);
            w.code.get(there);
            w.code.ops(&[F64_ADD]);
            w.value(found);
            w.code.i32(1);
            w.code.ops(&[I32_AND, SELECT]);
        });
    }

    fn unary(&mut self, op: Unary, a: Id) {
        if op == Unary::Not {
            self.truth(a);
            return self.code.ops(&[I32_EQZ]);
        }
        if let Some(number) = UNARY.iter().position(|&o| o == op) {
            self.code.i32(number as i32);
            self.number(a);
            return self.call("unary");
        }
        self.number(a);
        match op {
            Unary::Abs => self.code.ops(&[F64_ABS]),
            Unary::Int => self.code.ops(&[F64_FLOOR]),
            Unary::Round => self.code.ops(&[F64_NEAREST]),
            Unary::Sqrt => self.code.ops(&[F64_SQRT]),
            Unary::Trunc => self.code.ops(&[F64_TRUNC]),
            Unary::Sign => self.with_local(F64, |w, a| {
                w.code.tee(a);
                w.code.f64(0.0);
                w.code.ops(&[F64_GT]);
                w.code.get(a);
                w.code.f64(0.0);
                w.code.ops(&[F64_LT, I32_SUB, F64_FROM_I32]);
            }),
            _ => unreachable!("it is one that the engine has"),
        }
    }

    fn binary(&mut self, op: Binary, a: Id, b: Id) {
        if let Binary::And | Binary::Or = op {
            return self.both(op == Binary::And, a, b);
        }
        if let Binary::Eq | Binary::Ne = op {
            match (self.of(a), self.of(b)) {
                (Value::Number(n), _) if !n.is_nan() => self.is_near(b, n),
                (_, Value::Number(n)) if !n.is_nan() => self.is_near(a, n),
                _ => {
                    self.number(a);
                    self.number(b);
                    self.call("equal");
                }
            }
            if op == Binary::Ne {
                self.code.ops(&[I32_EQZ]);
            }
            return;
        }
        if op == Binary::Pow && self.of(b) == Value::Number(2.0) {
            self.number(a);
            return self.with_local(F64, |w, a| {
                w.code.tee(a);
                w.code.get(a);
                w.code.ops(&[F64_MUL]);
            });
        }
        if let Some(number) = BINARY.iter().position(|&o| o == op) {
            self.code.i32(number as i32);
            self.number(a);
            self.number(b);
            return self.call("binary");
        }
        self.number(a);
        self.number(b);
        let op = match op {
            Binary::Add => F64_ADD,
            Binary::Sub => F64_SUB,
            Binary::Mul => F64_MUL,
            Binary::Div => F64_DIV,
            Binary::Lt => F64_LT,
            Binary::Le => F64_LE,
            Binary::Gt => F64_GT,
            Binary::Ge => F64_GE,
            // The second unless the first is beyond it, which wasm's own do not
            // give where one is not a number.
            Binary::Max => return self.with_two(|w, l, r| w.first_if(F64_GT, l, r)),
            Binary::Min => return self.with_two(|w, l, r| w.first_if(F64_LT, l, r)),
            _ => unreachable!("it is one that the engine has"),
        };
        self.code.ops(&[op]);
    }

    /// Whether two values hold, or either.
    fn both(&mut self, both: bool, a: Id, b: Id) {
        self.truth(a);
        if self.cost(b) < CHEAP {
            self.truth(b);
            return self.code.ops(&[if both { I32_AND } else { I32_OR }]);
        }
        // What is dear is worked out only where it decides.
        self.ahead(b);
        self.code.ops(&[IF, I32]);
        if both {
            self.arm(|w| w.truth(b));
        } else {
            self.code.i32(1);
        }
        self.code.ops(&[ELSE]);
        if both {
            self.code.i32(0);
        } else {
            self.arm(|w| w.truth(b));
        }
        self.code.ops(&[END]);
    }

    /// Whether a value is equal to a number, as equations mean it: it is if it is
    /// between the least and the greatest that are.
    fn is_near(&mut self, x: Id, n: f64) {
        let ends = || (furthest(n, false), furthest(n, true));
        let (least, most) = *self.ranges.entry(n.to_bits()).or_insert_with(ends);
        self.number(x);
        self.with_local(F64, |w, x| {
            w.code.tee(x);
            w.code.f64(least);
            w.code.ops(&[F64_GE]);
            w.code.get(x);
            w.code.f64(most);
            w.code.ops(&[F64_LE, I32_AND]);
        });
    }

    fn ternary(&mut self, op: Ternary, [a, b, c]: [Id; 3]) {
        match op {
            Ternary::If | Ternary::Pick => {
                let exact = op == Ternary::Pick;
                if self.cost(b).max(self.cost(c)) < CHEAP {
                    self.number(b);
                    self.number(c);
                    self.condition(a, exact);
                    self.code.ops(&[SELECT]);
                } else {
                    [b, c].into_iter().for_each(|v| self.ahead(v));
                    self.condition(a, exact);
                    self.either(|w| w.number(b), |w| w.number(c));
                }
            }
            Ternary::SafeDiv => {
                [a, c].into_iter().for_each(|v| self.ahead(v));
                self.number(b);
                self.with_local(F64, |w, below| {
                    w.code.tee(below);
                    w.code.f64(0.0);
                    w.code.ops(&[F64_NE]);
                    let quotient = |w: &mut Self| {
                        w.number(a);
                        w.code.get(below);
                        w.code.ops(&[F64_DIV]);
                    };
                    w.either(quotient, |w| w.number(c));
                });
            }
            Ternary::Step => {
                self.number(a);
                self.code.f64(0.0);
                self.number(c);
                self.number(b);
                self.code.ops(&[F64_GT, SELECT]);
            }
            Ternary::Sshape | Ternary::Pulse | Ternary::Ramp => {
                let number = TERNARY.iter().position(|&o| o == op);
                self.code.get(LENT);
                self.code.i32(number.expect("the engine has it") as i32);
                [a, b, c].into_iter().for_each(|x| self.number(x));
                self.call("ternary");
            }
        }
    }

    /// Whether a value holds, or if it is known to be 0 or 1 whether it is not 0.
    fn condition(&mut self, a: Id, exact: bool) {
        if !exact || self.is_truth(a) || matches!(self.of(a), Value::Number(_)) {
            return self.truth(a);
        }
        self.number(a);
        self.code.f64(0.0);
        self.code.ops(&[F64_NE]);
    }

    /// One number or the other, as what is on the stack is true.
    fn either(&mut self, then: impl FnOnce(&mut Self), otherwise: impl FnOnce(&mut Self)) {
        self.code.ops(&[IF, F64]);
        self.arm(then);
        self.code.ops(&[ELSE]);
        self.arm(otherwise);
        self.code.ops(&[END]);
    }

    /// One of the values of a choice, which are all worked out where the first is
    /// wanted.
    fn choice(&mut self, choice: u32, which: u32) {
        let part = self.part;
        let Choice {
            condition,
            exact,
            gives,
            then,
            otherwise,
        } = part.choices[choice as usize];
        let (then, otherwise) = (part.list(then), part.list(otherwise));
        then.iter().chain(otherwise).for_each(|&v| self.ahead(v));
        self.condition(condition, exact);
        if then.len() == 1 {
            return self.either(|w| w.number(then[0]), |w| w.number(otherwise[0]));
        }
        let locals: Vec<u32> = then.iter().map(|_| self.locals.take(F64)).collect();
        let all = |w: &mut Self, values: &[Id]| {
            for (&v, &local) in values.iter().zip(&locals) {
                w.number(v);
                w.code.set(local);
            }
        };
        self.code.ops(&[IF, EMPTY]);
        self.arm(|w| all(w, then));
        self.code.ops(&[ELSE]);
        self.arm(|w| all(w, otherwise));
        self.code.ops(&[END]);
        self.code.get(locals[which as usize]);
        for (given, &local) in (gives..).zip(&locals) {
            self.hold(given, local);
            if self.left[given as usize] == 0 {
                self.let_go(given);
            }
        }
    }

    /// Adds what is on the stack to a reduction so far.
    fn combine(&mut self, reducer: Reducer, so_far: u32) {
        let op = match reducer {
            Reducer::Max => F64_GT,
            Reducer::Min => F64_LT,
            Reducer::Product | Reducer::Sum | Reducer::Mean | Reducer::Stddev => {
                self.code.get(so_far);
                let is_product = reducer == Reducer::Product;
                self.code.ops(&[if is_product { F64_MUL } else { F64_ADD }]);
                return self.code.set(so_far);
            }
        };
        self.with_local(F64, |w, x| {
            w.code.set(x);
            w.first_if(op, x, so_far);
        });
        self.code.set(so_far);
    }

    /// A reduction of the values that are selected.
    fn select(&mut self, reducer: Reducer, weighs: bool, pairs: Vec<(Id, Id)>, none: Id) {
        pairs.iter().for_each(|p| self.ahead(p.1));
        self.ahead(none);
        self.with_two_locals(|w, so_far, count| {
            w.code.f64(nothing(reducer));
            w.code.set(so_far);
            w.code.f64(0.0);
            w.code.set(count);
            for (on, x) in pairs {
                w.number(on);
                w.with_local(F64, |w, weight| {
                    w.code.tee(weight);
                    w.code.f64(0.0);
                    w.code.ops(&[F64_NE, IF, EMPTY]);
                    w.arm(|w| {
                        w.number(x);
                        if weighs {
                            w.code.get(weight);
                            w.code.ops(&[F64_MUL]);
                        }
                        w.combine(reducer, so_far);
                        w.code.get(count);
                        w.code.f64(1.0);
                        w.code.ops(&[F64_ADD]);
                        w.code.set(count);
                    });
                    w.code.ops(&[END]);
                });
            }
            w.code.get(count);
            w.code.f64(0.0);
            w.code.ops(&[F64_NE]);
            let all = |w: &mut Self| {
                w.code.get(so_far);
                if reducer == Reducer::Mean {
                    w.code.get(count);
                    w.code.ops(&[F64_DIV]);
                }
            };
            w.either(all, |w| w.number(none));
        });
    }

    fn with_two_locals(&mut self, f: impl FnOnce(&mut Self, u32, u32)) {
        self.with_local(F64, |w, a| w.with_local(F64, |w, b| f(w, a, b)));
    }
}

/// The number furthest from `n`, up or down, that is equal to it as equations mean
/// it.
pub fn furthest(n: f64, up: bool) -> f64 {
    // Numbers in order are integers in order, but for how a sign is written.
    let flip = |b: i64| b ^ (((b >> 63) as u64) >> 1) as i64;
    let order = |n: f64| i128::from(flip(n.to_bits() as i64));
    let number = |i: i128| f64::from_bits(flip(i as i64) as u64);
    let end = if up { f64::INFINITY } else { f64::NEG_INFINITY };
    if approx_eq(n, end) {
        return end;
    }
    let (mut near, mut far) = (order(n), order(end));
    while (far - near).abs() > 1 {
        let middle = near + (far - near) / 2;
        *(if approx_eq(n, number(middle)) {
            &mut near
        } else {
            &mut far
        }) = middle;
    }
    number(near)
}
