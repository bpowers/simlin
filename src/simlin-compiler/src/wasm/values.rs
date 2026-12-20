// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a stretch of instructions does, as values and what becomes of them.
//!
//! An instruction works on arrays in memory, and what it gives goes to memory for
//! the next one to read. Here each element is a value by itself that knows what
//! it is made of, so that generated code can work a whole equation out without
//! writing down what is on the way, and has an element's equation in one piece.
//! Only the variables' places are written, and the values that are kept.
//!
//! What has many elements and what is rare stays with the interpreter, a stretch
//! of instructions at a time. Before one everything that has a value is in
//! memory, and after it nothing is known, so nobody has to know what it reads
//! and writes.

use super::known::Known;
use super::tables::{Curve, Curves};
use crate::ir::{Binary, Reducer, Ternary, Unary};
use crate::machine::action;
use crate::names::Map;
use crate::program::{A, B, C, Code, Instruction, Program};
use crate::table::Mode;

/// The most elements an instruction may have to be worked out one by one.
const FEW: u32 = 64;

/// A value: an index into [`Part::values`].
pub type Id = u32;
const NONE: Id = u32::MAX;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Value {
    Number(f64),
    /// What is at a place in memory.
    At(u32),
    Unary(Unary, Id),
    Binary(Binary, Id, Id),
    Ternary(Ternary, Id, Id, Id),
    /// Some values as one, in their order.
    Fold(Reducer, List),
    /// The same of those whose pair, the value before each in the list, is not 0,
    /// weighed by that if the flag says so; and what it is if there are none.
    Select(Reducer, bool, List, Id),
    /// One of the values that a choice gives, by the choice and which it is.
    Chosen(u32, u32),
    /// Where in a grid a value is: the hint to search from is the last.
    Found(Curve, Id, u32),
    /// Where the row of a curve's grid is that a search found.
    Row(Curve, Id),
    /// How far past the grid's point there a value is.
    Past(Curve, Id, Id),
    /// What a curve has there, by the search, the row and how far past.
    OnCurve(Curve, Id, Id, Id),
    /// What a table gives by the interpreter's own reading.
    Lookup(u32, Mode, Id, u32),
}

/// A run of values in [`Part::lists`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct List {
    pub at: u32,
    pub len: u32,
}

/// Values of which there are two, one if a condition holds and one if not.
pub struct Choice {
    pub condition: Id,
    /// Whether the condition is 0 or 1, and any other number holds.
    pub exact: bool,
    /// The values it gives, each a [`Value::Chosen`]: the first, the others after
    /// it.
    pub gives: Id,
    pub then: List,
    pub otherwise: List,
}

/// What is done with values, in order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Store(u32, Id),
    /// Has the interpreter run instructions from one to before another, counted from
    /// the part's first.
    Interpret(u32, u32),
}

/// What one function does.
#[derive(Default)]
pub struct Part {
    pub values: Vec<Value>,
    /// How many times each value is wanted.
    pub uses: Vec<u32>,
    /// Roughly how long each takes to work out, with all it is made of.
    pub cost: Vec<u32>,
    pub lists: Vec<Id>,
    pub choices: Vec<Choice>,
    pub acts: Vec<Act>,
}

impl Part {
    pub fn list(&self, list: List) -> &[Id] {
        &self.lists[list.at as usize..][..list.len as usize]
    }

    /// Calls `f` for each value that one is made of, as many times as its code has it.
    pub fn parts(&self, value: Value, f: &mut dyn FnMut(Id)) {
        match value {
            Value::Number(_) | Value::At(_) => {}
            Value::Unary(_, a)
            | Value::Found(_, a, _)
            | Value::Row(_, a)
            | Value::Lookup(_, _, a, _) => f(a),
            Value::Binary(_, a, b) | Value::Past(_, a, b) => [a, b].into_iter().for_each(f),
            Value::Ternary(_, a, b, c) => [a, b, c].into_iter().for_each(f),
            // The row has the value and the slope.
            Value::OnCurve(_, found, row, past) => [found, row, past, row].into_iter().for_each(f),
            Value::Fold(_, list) => self.list(list).iter().for_each(|&v| f(v)),
            Value::Select(_, _, list, none) => {
                self.list(list).iter().for_each(|&v| f(v));
                f(none);
            }
            // The choice wants what it is made of, once for all that it gives.
            Value::Chosen(..) => {}
        }
    }

    fn push(&mut self, value: Value) -> Id {
        let mut cost = match value {
            Value::Number(_) | Value::At(_) => 0,
            Value::Unary(op, _) if super::calls_unary(op) => 16,
            Value::Binary(op, ..) if super::calls_binary(op) => 16,
            Value::Binary(Binary::Div, ..) | Value::Unary(Unary::Sqrt, _) => 4,
            Value::Chosen(..) | Value::Found(..) | Value::Lookup(..) | Value::Select(..) => 16,
            _ => 1,
        };
        let mut uses = std::mem::take(&mut self.uses);
        self.parts(value, &mut |v| {
            uses[v as usize] += 1;
            cost = self.cost[v as usize].saturating_add(cost);
        });
        self.uses = uses;
        self.values.push(value);
        self.uses.push(0);
        self.cost.push(cost);
        self.values.len() as Id - 1
    }

    fn add_list(&mut self, values: impl IntoIterator<Item = Id>) -> List {
        let at = self.lists.len() as u32;
        self.lists.extend(values);
        List {
            at,
            len: self.lists.len() as u32 - at,
        }
    }
}

/// How many elements an instruction works on, if it is one of those that are worked
/// out an element at a time.
pub fn elements(i: &Instruction) -> Option<u32> {
    let all = match i.code {
        Code::Copy
        | Code::Fill
        | Code::Gather
        | Code::Scatter
        | Code::Unary(_)
        | Code::ArrayArray(_)
        | Code::ArrayValue(_)
        | Code::ValueArray(_)
        | Code::Ternary(_)
        | Code::Lookup(_)
        | Code::Advance
        | Code::Skip
        | Code::SkipZero
        | Code::Jump => 1,
        Code::Select => i.c,
        Code::Reduce(reducer) if reducer != Reducer::Stddev => i.c,
        Code::Reduce(_)
        | Code::Place
        | Code::Fetch
        | Code::Window
        | Code::Fold(_)
        | Code::Again
        | Code::Array(_)
        | Code::Shift
        | Code::Belt(_) => return None,
    };
    let all = u64::from(i.n) * u64::from(all);
    (all <= u64::from(FEW)).then_some(all as u32)
}

/// Reads the instructions of one phase, a part at a time.
pub struct Reader<'a, 'k> {
    program: &'a Program,
    code: &'a [Instruction],
    starts: &'a [u32],
    known: &'k mut Known<'a>,
    curves: &'k Curves,
    /// For the first instruction of each loop, the one after its last.
    loops: Map<u32, u32>,
    part: Part,
    /// Where the part starts.
    from: u32,
    /// The first value that the instruction being read made.
    instruction_from: Id,
    /// The value at each place, if anything read or wrote it in this part.
    current: Vec<Id>,
    /// The places that have one, the temporaries apart from the rest.
    variables: Vec<u32>,
    temporaries: Vec<u32>,
    /// The temporaries whose value is not in memory.
    unwritten: Vec<u32>,
    /// What each place had before something in an arm of a choice wrote it.
    before: Vec<(u32, Id)>,
    arms: u32,
    /// Searches by what was sought and in which grid.
    found: Map<(Id, u32), Id>,
    /// Whether the instructions are not as the compiler makes them, so that what
    /// is here does not mean what they do.
    is_odd: bool,
}

impl<'a, 'k> Reader<'a, 'k> {
    pub fn new(
        program: &'a Program,
        (code, starts): (&'a [Instruction], &'a [u32]),
        known: &'k mut Known<'a>,
        curves: &'k Curves,
    ) -> Reader<'a, 'k> {
        let last = |(at, i): (usize, &Instruction)| (at as u32 + 1 - i.b, at as u32 + 1);
        let loops = code.iter().enumerate();
        let loops = loops.filter(|(_, i)| i.code == Code::Again).map(last);
        Reader {
            program,
            code,
            starts,
            known,
            curves,
            loops: loops.collect(),
            part: Part::default(),
            from: 0,
            instruction_from: 0,
            current: vec![NONE; program.image.len()],
            variables: Vec::new(),
            temporaries: Vec::new(),
            unwritten: Vec::new(),
            before: Vec::new(),
            arms: 0,
            found: Map::default(),
            is_odd: false,
        }
    }

    /// What the instructions from `from` on do, up to where a part of about `size`
    /// operations ends, and where that is; or nothing if they are not what this
    /// knows.
    pub fn part(&mut self, from: u32, size: usize) -> Option<(Part, u32)> {
        let mut at = from;
        self.from = from;
        while (at as usize) < self.code.len() && !self.is_odd {
            if self.starts.binary_search(&at).is_ok() {
                self.forget_temporaries();
                if self.is_end(size) {
                    break;
                }
            }
            at = self.instruction(at);
        }
        self.forget_all();
        let part = std::mem::take(&mut self.part);
        (!self.is_odd).then_some((part, at))
    }

    /// Whether the part ends before an equation. Some equations are where one can,
    /// whatever came before, so that one that grows does not move the ends of all
    /// that come after it.
    fn is_end(&self, size: usize) -> bool {
        let done = self.part.values.len();
        let can = match self.part.acts.last() {
            Some(Act::Store(place, _)) => place.wrapping_mul(0x9e37_79b9) >> 29 == 0,
            _ => false,
        };
        done >= size && can || done >= 2 * size
    }

    fn forget_temporaries(&mut self) {
        for p in self.temporaries.drain(..) {
            self.current[p as usize] = NONE;
        }
        self.unwritten.clear();
    }

    fn forget_all(&mut self) {
        self.forget_temporaries();
        for p in self.variables.drain(..) {
            self.current[p as usize] = NONE;
        }
        self.found.clear();
    }

    fn is_temporary(&self, place: u32) -> bool {
        let all = self.program.temporaries;
        (all.at..all.at + all.len).contains(&place)
    }

    fn put(&mut self, place: u32, value: Id) {
        if self.current[place as usize] == NONE {
            let temporary = self.is_temporary(place);
            (if temporary {
                &mut self.temporaries
            } else {
                &mut self.variables
            })
            .push(place);
        }
        self.current[place as usize] = value;
    }

    /// The value at a place.
    fn read(&mut self, place: u32) -> Id {
        let known = self.current[place as usize];
        if known != NONE {
            return known;
        }
        let value = match self.known.constant(place) {
            Some(number) => Value::Number(number),
            None => Value::At(place),
        };
        let value = self.part.push(value);
        self.put(place, value);
        value
    }

    /// Gives a place another value.
    fn write(&mut self, place: u32, value: Id) {
        let old = self.current[place as usize];
        // A value that is read from memory is read when it is wanted, so its place
        // has to stay as it is for as long as that can be. An equation writes what it
        // does not read, and whatever it reads comes before; and what an instruction
        // reads itself, to put something else there, nothing else wants.
        self.is_odd |=
            old < self.instruction_from && self.part.values[old as usize] == Value::At(place);
        if self.arms > 0 {
            self.before.push((place, old));
        }
        self.put(place, value);
        if self.arms == 0 {
            self.settle(place, value);
        }
    }

    /// Notes what has to be in memory.
    fn settle(&mut self, place: u32, value: Id) {
        if self.is_temporary(place) {
            self.unwritten.push(place);
        } else {
            self.store(place, value);
        }
    }

    fn store(&mut self, place: u32, value: Id) {
        self.part.uses[value as usize] += 1;
        self.part.acts.push(Act::Store(place, value));
    }

    /// Leaves some instructions to the interpreter.
    fn interpret(&mut self, from: u32, to: u32) {
        for place in std::mem::take(&mut self.unwritten) {
            self.store(place, self.current[place as usize]);
        }
        self.forget_all();
        let [from, to] = [from, to].map(|at| at - self.from);
        match self.part.acts.last_mut() {
            Some(Act::Interpret(_, end)) if *end == from => *end = to,
            _ => self.part.acts.push(Act::Interpret(from, to)),
        }
    }

    /// The instruction at a place in the code, with what belongs to it, and where
    /// the next one is.
    fn instruction(&mut self, at: u32) -> u32 {
        let i = self.code[at as usize];
        let end = match i.code {
            _ if self.loops.contains_key(&at) => self.loops[&at],
            Code::Skip | Code::SkipZero => self.end_of_choice(at),
            _ => at + 1,
        };
        // A jump is a part of a choice.
        self.is_odd |= i.code == Code::Jump;
        if self.is_odd {
            return end;
        }
        if (at..end).all(|at| self.is_plain(at)) {
            self.plain(at);
        } else {
            self.interpret(at, end);
        }
        end
    }

    /// Where the instructions of a choice end: those for a condition that does not
    /// hold come last, and the others end with a jump past them.
    fn end_of_choice(&mut self, at: u32) -> u32 {
        let otherwise = self.code[at as usize].d;
        let jump = self.code[otherwise as usize - 1];
        self.is_odd |= jump.code != Code::Jump || jump.d < otherwise;
        jump.d.max(at + 1)
    }

    /// Whether an instruction is worked out here, an element at a time.
    fn is_plain(&mut self, at: u32) -> bool {
        let i = self.code[at as usize];
        elements(&i).is_some() && (i.code != Code::Select || self.action(&i).is_some())
    }

    /// What a selection does with what it finds, if that is one thing for all of
    /// it and no equation works it out: the reducer, and whether it weighs.
    fn action(&mut self, i: &Instruction) -> Option<(Reducer, bool)> {
        let place = self.program.places[i.b as usize + 3];
        let first = self.assumed(place)?;
        for k in 1..i.n {
            if self.assumed(place + k)?.to_bits() != first.to_bits() {
                return None;
            }
        }
        action(first)
    }

    /// The number that a place has when the instructions so far are done, if it is
    /// one that no equation works out.
    fn assumed(&mut self, place: u32) -> Option<f64> {
        match self.current[place as usize] {
            NONE => self.known.assumed(place),
            value => match self.part.values[value as usize] {
                Value::Number(n) => Some(n),
                Value::At(from) => self.known.assumed(from),
                _ => None,
            },
        }
    }

    fn plain(&mut self, at: u32) {
        let i = self.code[at as usize];
        let places = &self.program.places[..];
        // An operand that is not an array is the same for all.
        let lane = |on: bool, k: u32| if on { k } else { 0 };
        if let Code::Skip | Code::SkipZero = i.code {
            return self.choice(at, &i);
        }
        self.instruction_from = self.part.values.len() as Id;
        for k in 0..i.n {
            let d = i.d + k;
            let value = match i.code {
                Code::Copy => self.read(i.a + k),
                Code::Fill => self.read(i.a),
                Code::Gather => self.read(places[(i.b + k) as usize]),
                Code::Scatter => {
                    let value = self.read(i.a + k);
                    self.write(places[(i.b + k) as usize], value);
                    continue;
                }
                Code::Unary(op) => {
                    let a = self.read(i.a + k);
                    self.part.push(Value::Unary(op, a))
                }
                Code::ArrayArray(op) | Code::ArrayValue(op) | Code::ValueArray(op) => {
                    let a = self.read(i.a + lane(!matches!(i.code, Code::ValueArray(_)), k));
                    let b = self.read(i.b + lane(!matches!(i.code, Code::ArrayValue(_)), k));
                    self.part.push(Value::Binary(op, a, b))
                }
                Code::Ternary(op) => {
                    let of = [(i.a, A), (i.b, B), (i.c, C)];
                    let [a, b, c] = of.map(|(p, l)| self.read(p + lane(i.lanes & l != 0, k)));
                    self.part.push(Value::Ternary(op, a, b, c))
                }
                Code::Reduce(reducer) => {
                    let all: Vec<Id> = (0..i.c).map(|j| self.read(i.a + k * i.c + j)).collect();
                    let all = self.part.add_list(all);
                    let sum = self.part.push(Value::Fold(reducer, all));
                    if reducer == Reducer::Mean {
                        let count = self.part.push(Value::Number(f64::from(i.c)));
                        self.part.push(Value::Binary(Binary::Div, sum, count))
                    } else {
                        sum
                    }
                }
                Code::Select => {
                    let (reducer, weighs) = self.action(&i).expect("it is plain");
                    let [on, values, none] = [0, 1, 2].map(|a| places[i.b as usize + a]);
                    let pairs = (0..i.c).flat_map(|j| [on + k * i.c + j, values + k * i.c + j]);
                    let pairs: Vec<Id> = pairs.map(|p| self.read(p)).collect();
                    let pairs = self.part.add_list(pairs);
                    let none = self.read(none + k);
                    self.part.push(Value::Select(reducer, weighs, pairs, none))
                }
                Code::Lookup(mode) => {
                    let x = self.read(i.a + lane(i.lanes & A != 0, k));
                    let table = places[(i.b + lane(i.lanes & B != 0, k)) as usize];
                    self.lookup(table, mode, x, i.c + k)
                }
                Code::Advance => {
                    let [now, dt] = [i.a + k, 1].map(|p| self.read(p));
                    let rate = self.read(i.b + lane(i.lanes != 0, k));
                    let change = self.part.push(Value::Binary(Binary::Mul, rate, dt));
                    self.part.push(Value::Binary(Binary::Add, now, change))
                }
                _ => unreachable!("only what is plain comes here"),
            };
            self.write(d, value);
        }
    }

    /// A read of a table.
    fn lookup(&mut self, table: u32, mode: Option<Mode>, x: Id, hint: u32) -> Id {
        let own = &self.program.tables[table as usize];
        if own.x.is_empty() {
            return self.part.push(Value::Number(f64::NAN));
        }
        let mode = mode.unwrap_or(own.mode);
        let Some(curve) = self.curves.of(table).filter(|_| mode == Mode::Interpolate) else {
            return self.part.push(Value::Lookup(table, mode, x, hint));
        };
        // Finding the place is most of the work, and it is the same place in every
        // table that has its points at the same x's, as those of one data set do.
        let found = match self.found.get(&(x, curve.grid)) {
            Some(&found) => found,
            None => {
                let found = self.part.push(Value::Found(curve, x, hint));
                self.part.push(Value::Row(curve, found));
                self.part.push(Value::Past(curve, x, found));
                self.found.insert((x, curve.grid), found);
                found
            }
        };
        self.part
            .push(Value::OnCurve(curve, found, found + 1, found + 2))
    }

    /// One arm or the other, as a condition holds.
    fn choice(&mut self, at: u32, i: &Instruction) {
        let condition = self.read(i.a);
        let end = self.end_of_choice(at);
        let then = self.arm(at + 1, i.d - 1);
        let otherwise = self.arm(i.d, end);
        // What both give is what the choice does. The rest is on the way to it.
        let places: Vec<u32> = then.iter().map(|w| w.0).collect();
        let of = |arm: &[(u32, Id)], p: u32| arm.iter().find(|w| w.0 == p).map(|w| w.1);
        let places = places
            .into_iter()
            .filter(|&p| of(&otherwise, p).is_some())
            .collect::<Vec<u32>>();
        let [then, otherwise] = [then, otherwise].map(|arm| {
            let values = places.iter().map(|&p| of(&arm, p).expect("both have it"));
            let values: Vec<Id> = values.collect();
            for &v in &values {
                self.part.uses[v as usize] += 1;
            }
            self.part.add_list(values)
        });
        self.part.uses[condition as usize] += 1;
        let number = self.part.choices.len() as u32;
        self.part.choices.push(Choice {
            condition,
            exact: i.code == Code::SkipZero,
            gives: self.part.values.len() as Id,
            then,
            otherwise,
        });
        let first = self.part.values.len() as Id;
        for k in 0..places.len() as u32 {
            self.part.push(Value::Chosen(number, k));
        }
        for (place, value) in places.into_iter().zip(first..) {
            self.write(place, value);
        }
    }

    /// The instructions of an arm, and the values that they give places, the last
    /// that each was given. The places have what they had again.
    fn arm(&mut self, from: u32, to: u32) -> Vec<(u32, Id)> {
        let mark = self.before.len();
        self.arms += 1;
        let mut at = from;
        while at < to {
            self.plain(at);
            let i = self.code[at as usize];
            at = if matches!(i.code, Code::Skip | Code::SkipZero) {
                self.end_of_choice(at)
            } else {
                at + 1
            };
        }
        self.arms -= 1;
        let mut gives = Vec::new();
        for (place, old) in self.before.split_off(mark).into_iter().rev() {
            if !gives.iter().any(|g: &(u32, Id)| g.0 == place) {
                gives.push((place, self.current[place as usize]));
            }
            self.current[place as usize] = old;
        }
        gives.reverse();
        gives
    }
}
