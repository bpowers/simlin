// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Equations in order to a program for the register machine.

mod alike;
mod large;
mod read;
mod value;

use crate::belt::Part;
use crate::finding::Limits;
use crate::ir::{AXES, Axis, AxisId, AxisSet, ExprId, Index, Op, VarId, bits, points};
use crate::lower::{Class, Equation, Flat, Target, set_of};
use crate::machine::dispatch;
use crate::order::{Often, Plan};
use crate::program::{AFTER_CLOCK, B, Code, Instruction, NAN_AT, Program, Slot};
use crate::share::Values;
use crate::table::Table;
use simlin_base::dimensions::NONE;
use simlin_base::names::Map;

/// Marks a place in the pool of constants, which goes after what is kept once the
/// extent of that is known.
const POOL: u32 = 1 << 31;
/// Marks a place among what is kept, which goes after the temporaries.
const KEPT: u32 = POOL | 1 << 30;
/// What is kept starts at a multiple of so many places, so that it does so still
/// when an equation takes a few more temporaries.
const ROUND: u32 = 64;
/// The most numbers a value may be that is kept from one equation to another,
/// or from one step to the next. More would be memory to save time that is
/// short.
const KEEP: u64 = 1 << 21;

/// A value in memory, over some axes, the last of them side by side.
#[derive(Clone, Copy)]
struct Value {
    at: u32,
    axes: AxisSet,
}

struct Emit<'a> {
    flat: &'a Flat,
    limits: &'a Limits,
    /// Whether equations work out together what they can.
    shares: bool,
    program: Program,
    out: Vec<Instruction>,
    /// Where in `out` what is worked out by itself starts.
    starts: Vec<u32>,
    /// The equation being emitted.
    equation: &'a Equation,
    /// Constants.
    pool: Vec<f64>,
    /// How many numbers there is room for among what is kept.
    keeps: u32,
    /// Where in the pool each constant is, by its bits, and each list of the
    /// positions along an axis, by its length.
    constants: Map<u64, u32>,
    positions: Map<u32, u32>,
    values: Values,
    /// Where each value is kept that is, by its number, once it is there.
    kept: Vec<Option<u32>>,
    /// The axis a loop is going along, if it is in one, and where its position
    /// along it is kept.
    moving: Option<(AxisId, u32)>,
    /// What was worked out before the loops of this equation, over all its
    /// axes.
    held: Map<ExprId, Value>,
    /// Where the temporaries start, the end of those in use, and the end of the
    /// most there have been.
    temporaries: u32,
    top: u32,
    high: u32,
}

/// Compiles the equations of a plan.
pub fn emit(flat: &Flat, plan: &Plan, limits: &Limits) -> Program {
    program(flat, plan, limits, true, &[], &[]).0
}

/// Equations to work out once more, each by itself, over the memory of a program
/// at any step. They share nothing with the program's own. Some have others before
/// them, whose values then go where they always do.
#[derive(Clone, Default, Debug)]
pub struct Again {
    /// For each equation asked for, its instructions and how many values they
    /// give.
    pub equations: Vec<(Vec<Instruction>, u32)>,
    /// Where each puts its values, side by side in the order of the points of
    /// its outer axes: a place that no variable has.
    pub to: u32,
}

/// The same program, in which each variable that `own` holds has a place of its
/// own, whatever it is another name for, and what works out the equations of
/// `again` once more.
pub fn emit_again(
    flat: &Flat,
    plan: &Plan,
    limits: &Limits,
    own: &[bool],
    again: &[Vec<u32>],
) -> (Program, Again) {
    program(flat, plan, limits, true, own, again)
}

/// Where such a program has its variables: one with no instructions yet.
pub fn places(flat: &Flat, plan: &Plan, own: &[bool]) -> Program {
    layout(flat, plan, &names_for(flat, own))
}

/// The variables that are another by a second name, but for those that are to
/// have a place of their `own`.
fn names_for(flat: &Flat, own: &[bool]) -> Vec<Option<(VarId, u32)>> {
    let mut same = aliases(flat);
    let own = same.iter_mut().zip(own).filter(|(_, own)| **own);
    own.for_each(|(same, _)| *same = None);
    same
}

/// The same with nothing shared: every variable has a place of its own, and
/// every equation instructions of its own that work out all it needs. It gives
/// the same values bit for bit, so a run of it is a check on what is shared.
#[cfg(test)]
pub fn emit_alone(flat: &Flat, plan: &Plan, limits: &Limits) -> Program {
    program(flat, plan, limits, false, &[], &[]).0
}

fn program(
    flat: &Flat,
    plan: &Plan,
    limits: &Limits,
    shares: bool,
    own: &[bool],
    again: &[Vec<u32>],
) -> (Program, Again) {
    let same = if shares {
        names_for(flat, own)
    } else {
        vec![None; flat.vars.len()]
    };
    let mut program = layout(flat, plan, &same);
    // The last table is empty: what an element with no table reads.
    program.tables = flat.tables.iter().cloned().chain([Table::none()]).collect();
    program.shapes = flat.conveyors.iter().map(|c| c.shape.clone()).collect();
    let temporaries = program.image.len() as u32;
    let Some(equation) = flat.equations.first() else {
        return (program, Again::default());
    };
    let mut e = Emit {
        flat,
        limits,
        shares,
        program,
        out: Vec::new(),
        starts: Vec::new(),
        equation,
        pool: Vec::new(),
        keeps: 0,
        constants: Map::default(),
        positions: Map::default(),
        values: Values::new(flat),
        kept: Vec::new(),
        moving: None,
        held: Map::default(),
        temporaries,
        top: temporaries,
        high: temporaries,
    };
    e.numbers();
    // A variable that is another by a second name needs no equation.
    let wanted = |list: &[u32]| -> Vec<u32> {
        list.iter()
            .copied()
            .filter(|&i| same[flat.equations[i as usize].var.0 as usize].is_none())
            .collect()
    };
    let (start, once, step) = (wanted(&plan.start), wanted(&plan.once), wanted(&plan.step));
    let of_states = |lagged: bool| {
        let class = move |c: Class| {
            if lagged {
                matches!(c, Class::Previous | Class::Delayed | Class::Belt)
            } else {
                c == Class::Stock
            }
        };
        flat.vars
            .iter()
            .enumerate()
            .filter(move |(_, var)| class(var.class))
    };
    let next: Vec<u32> = [false, true]
        .into_iter()
        .flat_map(of_states)
        .flat_map(|(_, v)| v.equations.0..v.equations.1)
        .collect();
    e.equations(&start);
    e.program.start = std::mem::take(&mut e.out);
    e.equations(&once);
    // What has no number is never kept.
    for &i in step.iter().chain(&next).filter(|_| shares) {
        let equation = &flat.equations[i as usize];
        e.values.visit(flat, &plan.often, equation, equation.x);
    }
    e.kept = vec![None; e.values.all.len()];
    // What holds still from step to step is worked out once, after everything
    // it reads.
    for &i in step.iter().chain(&next) {
        e.begin(i);
        e.keep(e.equation.x, true);
    }
    e.program.once = std::mem::take(&mut e.out);
    e.starts.clear();
    e.equations(&step);
    e.program.step = std::mem::take(&mut e.out);
    e.program.starts[0] = std::mem::take(&mut e.starts);
    let in_step = e.kept.clone();
    for lagged in [false, true] {
        // Runge-Kutta works out the stocks' part again for each stage, at other
        // times, so what is kept there is not for the lagged values to read.
        e.kept.clone_from(&in_step);
        for (v, var) in of_states(lagged) {
            let slot = e.program.slots[v];
            let next = e.program.next + slot.at - e.program.states.at;
            for i in var.equations.0..var.equations.1 {
                e.begin(i);
                e.keep(e.equation.x, false);
                if lagged {
                    e.assign(next);
                } else {
                    e.assign_next(next, slot.at);
                }
            }
            if var.class == Class::Delayed {
                let (time, delays) = (e.program.slots[var.tables.0 as usize].at, e.program.delays);
                e.push(Code::Shift, 0, var.len, next, slot.at, time, delays);
                e.program.delays += var.len;
            }
        }
        if lagged && e.program.belts.len > 0 {
            e.push(Code::Belt(Part::Turn), 0, 1, 0, 0, 0, 0);
        }
        let out = std::mem::take(&mut e.out);
        *(if lagged {
            &mut e.program.lag
        } else {
            &mut e.program.advance
        }) = out;
        e.program.starts[1 + usize::from(lagged)] = std::mem::take(&mut e.starts);
    }
    // What is kept is of the step that worked it out.
    e.kept.clear();
    let again = again.iter().map(|all| e.by_themselves(all)).collect();
    e.finish(again)
}

/// Gives each variable a place: first what has a state, then what changes from
/// step to step, then the rest, and after them all room for the states' next
/// values.
fn layout(flat: &Flat, plan: &Plan, same: &[Option<(VarId, u32)>]) -> Program {
    let mut program = Program {
        slots: vec![Slot::default(); flat.vars.len()],
        ..Program::default()
    };
    let mut top = AFTER_CLOCK;
    let mut place = |pick: &dyn Fn(usize) -> bool| {
        let from = top;
        for (v, var) in flat
            .vars
            .iter()
            .enumerate()
            .filter(|(v, _)| same[*v].is_none() && pick(*v))
        {
            program.slots[v] = Slot {
                at: top,
                len: var.len,
            };
            top += var.len;
        }
        Slot {
            at: from,
            len: top - from,
        }
    };
    let class = |v: usize| flat.vars[v].class;
    let stocks = place(&|v| class(v) == Class::Stock);
    let lagged = place(&|v| matches!(class(v), Class::Previous | Class::Delayed));
    let belts = place(&|v| class(v) == Class::Belt);
    let moving = |v: usize| plan.often[v] == Often::Step;
    let values = place(&|v| class(v) == Class::Value && moving(v));
    place(&|v| class(v) == Class::Initial || class(v) == Class::Value && !moving(v));
    program.stocks = stocks;
    program.states = Slot {
        at: stocks.at,
        len: stocks.len + lagged.len + belts.len,
    };
    program.belts = belts;
    program.row = values.at + values.len;
    program.next = top;
    for v in 0..flat.vars.len() {
        let (mut of, mut offset) = (v, 0);
        while let Some((other, from)) = same[of] {
            (of, offset) = (other.0 as usize, offset + from);
        }
        if of != v {
            program.slots[v] = Slot {
                at: program.slots[of].at + offset,
                len: flat.vars[v].len,
            };
        }
    }
    program.image = vec![0.0; (top + program.states.len) as usize];
    program.image[NAN_AT as usize] = f64::NAN;
    program
}

/// The variables that are another by a second name, and where in the other they
/// start: they need no place of their own.
fn aliases(flat: &Flat) -> Vec<Option<(VarId, u32)>> {
    let mut same = vec![None; flat.vars.len()];
    for (v, var) in flat.vars.iter().enumerate() {
        if var.class != Class::Value
            || var.initial != (0, 0)
            || var.equations.1 != var.equations.0 + 1
        {
            continue;
        }
        let equation = &flat.equations[var.equations.0 as usize];
        let Op::Load(of, access) = flat.exprs.op(equation.x) else {
            continue;
        };
        let from = flat.var(of);
        // A number's place is its own, so that giving it another value is
        // asking for that and no more.
        let has_numbers = flat
            .equations(from.equations)
            .iter()
            .any(|e| flat.is_number(e));
        if equation.target != Target::All || has_numbers {
            continue;
        }
        // The last of its indexes are the variable's own axes in order, and
        // those before are fixed.
        let indexes = flat.exprs.indexes(access);
        let Some(fixed) = indexes.len().checked_sub(var.dims.len()) else {
            continue;
        };
        let own = indexes[fixed..]
            .iter()
            .zip(&from.dims[fixed..])
            .zip(&var.dims)
            .enumerate();
        let straight = own
            .into_iter()
            .all(|(a, ((i, d), own))| *i == Index::Axis(a as AxisId) && own.len == d.len);
        let add = |at, (i, d): (&Index, &Axis)| {
            if let Index::At(e) = i {
                Some(at * d.len + e)
            } else {
                None
            }
        };
        let at = indexes[..fixed].iter().zip(&from.dims).try_fold(0, add);
        same[v] = at.filter(|_| straight).map(|at| (of, at * var.len));
    }
    same
}

impl<'a> Emit<'a> {
    /// Puts the numbers that a model has for elements where those are.
    fn numbers(&mut self) {
        for e in self
            .flat
            .equations
            .iter()
            .filter(|e| self.flat.is_number(e))
        {
            let Op::Const(v) = self.flat.exprs.op(e.x) else {
                unreachable!("that is what a number is")
            };
            let slot = self.program.slots[e.var.0 as usize];
            for element in (0..e.points())
                .map(|k| self.flat.element(e, k))
                .filter(|&e| e != NONE)
            {
                self.program.image[(slot.at + element) as usize] = v;
            }
        }
    }

    /// The equations of a list, those next to each other for elements of one
    /// variable together where they are alike.
    fn equations(&mut self, list: &[u32]) {
        let mut at = 0;
        while at < list.len() {
            let n = if self.shares {
                self.alike(&list[at..])
            } else {
                1
            };
            self.begin(list[at]);
            if n > 1 {
                self.together(&list[at..at + n]);
            } else {
                self.keep(self.equation.x, false);
                self.assign(self.program.slots[self.equation.var.0 as usize].at);
            }
            at += n;
        }
    }

    /// Instructions that work out some equations in order and put the values of
    /// the last side by side in the first temporaries, and how many those are.
    fn by_themselves(&mut self, all: &[u32]) -> (Vec<Instruction>, u32) {
        let mut n = 0;
        for (left, &i) in (0..all.len()).rev().zip(all) {
            self.begin(i);
            if left > 0 {
                self.assign(self.program.slots[self.equation.var.0 as usize].at);
                continue;
            }
            let axes = set_of(self.equation.outer as usize);
            n = self.size(axes);
            let to = self.temporary(n);
            self.into(self.equation.x, axes, to);
        }
        (std::mem::take(&mut self.out), n)
    }

    fn begin(&mut self, i: u32) {
        self.equation = &self.flat.equations[i as usize];
        self.start();
    }

    /// What comes next is worked out by itself.
    fn start(&mut self) {
        self.top = self.temporaries;
        self.held.clear();
        self.starts.push(self.out.len() as u32);
    }

    /// Works out the values in `x` that are to be kept and are not there yet:
    /// those that hold still if `still`, else those that more than one equation
    /// wants at each step.
    fn keep(&mut self, x: ExprId, still: bool) {
        let n = self.values.of[x as usize] as usize;
        if n == 0 || self.kept[n].is_some() {
            return;
        }
        let v = self.values.all[n];
        let exprs = &self.flat.exprs;
        exprs.parts(x, &mut |x| self.keep(x, still));
        let wanted = v.work && (v.still || !still && v.uses > 1);
        // An array function's result is a variable already.
        let axes = exprs.axes(x);
        if !wanted
            || matches!(exprs.op(x), Op::Array(..))
            || points(&self.equation.axes, axes) > KEEP
        {
            return;
        }
        let at = self.keeps | KEPT;
        self.keeps += self.size(axes);
        self.start();
        self.into(x, axes, at);
        self.start();
        self.kept[n] = Some(at);
    }

    /// The equation begun, to its elements in an array that starts at `base`.
    fn assign(&mut self, base: u32) {
        let axes = set_of(self.equation.outer as usize);
        let (d, scattered) = self.target(base);
        self.into(self.equation.x, axes, d);
        if let Some(part) = scattered {
            self.scatter(d, base, part);
        }
    }

    /// The equation begun, which is a stock's net flow, as the stock's next
    /// values, to `d`: those it has, which are at `from`, and what a step adds.
    /// It is for all of the stock, since a flow never waits for the stock's
    /// elements.
    fn assign_next(&mut self, d: u32, from: u32) {
        debug_assert_eq!(self.equation.target, Target::All);
        let axes = set_of(self.equation.outer as usize);
        let net = self.value(self.equation.x, None);
        let (b, lane) = self.operand(net, axes);
        self.push(Code::Advance, lane * B, self.size(axes), d, from, b, 0);
    }

    /// Where the equation's values go in an array that starts at `base`.
    /// Elements that are not side by side are worked out so, elsewhere, and
    /// each is then to be put in its place: those are given too.
    fn target(&mut self, base: u32) -> (u32, Option<&'a [u32]>) {
        let flat = self.flat;
        let part = if let Target::Part(p) = self.equation.target {
            &flat.parts[p as usize][..]
        } else {
            &[]
        };
        if part.contains(&NONE) || part.windows(2).any(|w| w[1] != w[0] + 1) {
            return (
                self.temporary(self.size(set_of(self.equation.outer as usize))),
                Some(part),
            );
        }
        (base + flat.element(self.equation, 0), None)
    }

    /// Puts values side by side in the places of some elements. What is for no
    /// element goes nowhere.
    fn scatter(&mut self, from: u32, base: u32, elements: &[u32]) {
        let nowhere = self.temporary(1);
        let places = elements
            .iter()
            .map(|&e| if e == NONE { nowhere } else { base + e });
        let at = self.program.places.len() as u32;
        self.program.places.extend(places);
        self.push(Code::Scatter, 0, elements.len() as u32, 0, from, at, 0);
    }

    #[expect(clippy::too_many_arguments, reason = "an instruction is what it is")]
    fn push(&mut self, code: Code, lanes: u8, n: u32, d: u32, a: u32, b: u32, c: u32) {
        self.out.push(Instruction {
            code,
            op: dispatch(code, n),
            lanes,
            n,
            d,
            a,
            b,
            c,
        });
    }

    /// How many points a set of axes has. `Lower::check_work` made sure that
    /// there is room for them.
    fn size(&self, axes: AxisSet) -> u32 {
        points(&self.equation.axes, axes) as u32
    }

    fn axis_len(&self, a: AxisId) -> u32 {
        self.equation.axes[a as usize].len
    }

    /// Room for `n` numbers until the equation is done.
    fn temporary(&mut self, n: u32) -> u32 {
        self.top += n;
        self.high = self.high.max(self.top);
        self.top - n
    }

    /// The place of a constant.
    fn constant(&mut self, v: f64) -> u32 {
        let pool = &mut self.pool;
        *self.constants.entry(v.to_bits()).or_insert_with(|| {
            pool.push(v);
            (pool.len() as u32 - 1) | POOL
        })
    }

    /// Puts what is kept and the pool after the temporaries.
    fn finish(mut self, mut again: Vec<(Vec<Instruction>, u32)>) -> (Program, Again) {
        let kept = self.high.next_multiple_of(ROUND);
        let constants = kept + self.keeps;
        let fix = |p: &mut u32| {
            if *p & KEPT == KEPT {
                *p = kept + (*p & !KEPT);
            } else if *p & POOL != 0 {
                *p = constants + (*p & !POOL);
            }
        };
        let p = &mut self.program;
        p.temporaries = Slot {
            at: self.temporaries,
            len: self.high - self.temporaries,
        };
        p.constants = constants;
        for i in [
            &mut p.start,
            &mut p.once,
            &mut p.step,
            &mut p.advance,
            &mut p.lag,
        ]
        .into_iter()
        .chain(again.iter_mut().map(|a| &mut a.0))
        .flatten()
        {
            [&mut i.d, &mut i.a, &mut i.b, &mut i.c]
                .into_iter()
                .for_each(fix);
        }
        p.places.iter_mut().for_each(fix);
        p.image.resize(constants as usize, 0.0);
        p.image.extend(&self.pool);
        let (equations, to) = (again, self.temporaries);
        (self.program, Again { equations, to })
    }
}

/// The lengths of steps along each axis of a value over some, the last axis
/// side by side.
fn strides(axes: AxisSet, len: impl Fn(AxisId) -> u32) -> [u32; AXES] {
    let mut out = [0; AXES];
    let mut step = 1;
    for a in bits(axes).collect::<Vec<_>>().into_iter().rev() {
        out[a as usize] = step;
        step *= len(a);
    }
    out
}
