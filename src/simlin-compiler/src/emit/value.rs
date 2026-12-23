// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Expressions to instructions.

use super::alike::binary_code;
use super::{Emit, POOL, Value, strides};
use crate::belt::{Part, Place};
use crate::ir::{AXES, ArrayFunction, AxisSet, Binary, Clock, ExprId, Op, Ternary, Unary, bits};
use crate::lower::set_of;
use crate::program::{A, B, C, Code};
use crate::table::Mode;
use simlin_base::dimensions::NONE;

impl Emit<'_> {
    /// The axes an operation's value is over: in a loop there is one position at a
    /// time along its axis.
    pub(super) fn axes(&self, x: ExprId) -> AxisSet {
        self.flat.exprs.axes(x) & !self.moving.map_or(0, |(a, _)| 1 << a)
    }

    /// Works out `x` at every point of `axes`, some of which it depends on, to
    /// `d`.
    pub(super) fn into(&mut self, x: ExprId, axes: AxisSet, d: u32) {
        let own = self.axes(x);
        let n = self.size(axes);
        if own != axes && n != 1 {
            let v = self.value(x, None);
            return self.widen(v, axes, d);
        }
        let v = self.value(x, Some(d));
        if v.at != d {
            self.push(Code::Copy, A, n, d, v.at, 0, 0);
        }
    }

    /// Puts a value at every point of more axes than it is over.
    fn widen(&mut self, v: Value, axes: AxisSet, d: u32) {
        if self.size(v.axes) == 1 {
            return self.push(Code::Fill, 0, self.size(axes), d, v.at, 0, 0);
        }
        let by = strides(v.axes, |a| self.axis_len(a));
        let mut places = Vec::with_capacity(self.size(axes) as usize);
        self.each_point(axes, |point| {
            places.push(
                v.at + bits(v.axes)
                    .map(|a| point[a as usize] * by[a as usize])
                    .sum::<u32>(),
            );
        });
        let at = self.program.places.len() as u32;
        let n = places.len() as u32;
        self.program.places.extend(places);
        self.push(Code::Gather, 0, n, d, 0, at, 0);
    }

    /// Calls `f` for each point of some axes, the last axis fastest.
    pub(super) fn each_point(&self, axes: AxisSet, mut f: impl FnMut(&[u32; AXES])) {
        let over: Vec<(usize, u32)> = bits(axes).map(|a| (a as usize, self.axis_len(a))).collect();
        let mut point = [0; AXES];
        for _ in 0..self.size(axes) {
            f(&point);
            for &(a, len) in over.iter().rev() {
                point[a] += 1;
                if point[a] < len {
                    break;
                }
                point[a] = 0;
            }
        }
    }

    /// A value as an operand over `axes`: its place, and 1 if it is an array
    /// and 0 if one value.
    pub(super) fn operand(&mut self, v: Value, axes: AxisSet) -> (u32, u8) {
        if v.axes == axes {
            return (v.at, if axes != 0 { 1 } else { 0 });
        }
        if self.size(v.axes) == 1 {
            return (v.at, 0);
        }
        (self.spread(v, axes), 1)
    }

    /// A value at every point of `axes`, in a place of its own if it is not so
    /// already.
    pub(super) fn spread(&mut self, v: Value, axes: AxisSet) -> u32 {
        if v.axes == axes || self.size(axes) == 1 {
            return v.at;
        }
        let d = self.temporary(self.size(axes));
        self.widen(v, axes, d);
        d
    }

    /// Works out `x` over the axes it depends on, to `want` if given and it has
    /// to go anywhere.
    pub(super) fn value(&mut self, x: ExprId, want: Option<u32>) -> Value {
        let axes = self.axes(x);
        let n = self.size(axes);
        if let Some(v) = self.found(x) {
            return if v.axes == axes {
                v
            } else {
                Value {
                    at: self.window(v, axes),
                    axes,
                }
            };
        }
        let exprs = &self.flat.exprs;
        let own = |e: &mut Self| want.unwrap_or_else(|| e.temporary(n));
        let at = match exprs.op(x) {
            Op::Const(v) => self.constant(v),
            Op::Nowhere(..) => self.constant(f64::NAN),
            Op::Clock(Clock::Time) => 0,
            Op::Clock(Clock::Dt) => 1,
            Op::Clock(Clock::Start) => 2,
            Op::Clock(Clock::Stop) => 3,
            Op::Clock(Clock::Save) => 4,
            Op::Position(_) => {
                let pool = &mut self.pool;
                *self.positions.entry(n).or_insert_with(|| {
                    pool.extend((1..=n).map(f64::from));
                    (pool.len() as u32 - n) | POOL
                })
            }
            Op::PositionIn(_, m) => {
                let at = self.pool.len() as u32 | POOL;
                let number = |&e: &u32| {
                    if e == NONE {
                        f64::NAN
                    } else {
                        f64::from(e) + 1.0
                    }
                };
                self.pool.extend(self.flat.dims.map(m).iter().map(number));
                at
            }
            Op::Load(v, access) => self.load(v, access, axes, want),
            Op::Unary(op, a) => {
                let a = self.value(a, None).at;
                let d = own(self);
                self.push(Code::Unary(op), A, n, d, a, 0, 0);
                d
            }
            Op::Binary(op, a, b) => {
                let (a, b) = (self.value(a, None), self.value(b, None));
                let ((a, la), (b, lb)) = (self.operand(a, axes), self.operand(b, axes));
                let d = own(self);
                self.push(binary_code(op, la, lb), 0, n, d, a, b, 0);
                d
            }
            Op::Ternary(Ternary::If, c, t, f)
                if self.axes(c) == 0 && self.cost(t) + self.cost(f) > 1 =>
            {
                let d = own(self);
                let exact = self.is_truth(c);
                let c = self.value(c, None).at;
                self.branch((c, exact), |e| e.into(t, axes, d), |e| e.into(f, axes, d));
                d
            }
            Op::Ternary(op, a, b, c) => {
                let op = if op == Ternary::If && self.is_truth(a) {
                    Ternary::Pick
                } else {
                    op
                };
                let [a, b, c] = [a, b, c].map(|x| self.value(x, None));
                let [(a, la), (b, lb), (c, lc)] = [a, b, c].map(|v| self.operand(v, axes));
                let d = own(self);
                self.push(
                    Code::Ternary(op),
                    (la * A) | (lb * B) | (lc * C),
                    n,
                    d,
                    a,
                    b,
                    c,
                );
                d
            }
            Op::Lookup(mode, v, access, x) => {
                let x = self.value(x, None);
                let x = self.operand(x, axes);
                let tables = self.tables(v, access, axes);
                let d = own(self);
                self.look_up(mode, n, d, x, tables);
                d
            }
            Op::Reduce(reducer, along, of) => {
                match exprs.loop_axis(x, &self.equation.axes, self.limits) {
                    Some(a) => self.reduce_in_a_loop(reducer, along, of, a, axes, want),
                    None => {
                        let v = self.value(of, None);
                        let v = self.over_rows(v, axes, along);
                        let d = own(self);
                        self.push(Code::Reduce(reducer), 0, n, d, v, 0, self.size(along));
                        d
                    }
                }
            }
            Op::Select(along, args) => {
                let args = exprs.args(args);
                let places = [0, 1, 2, 3].map(|i| {
                    let v = self.value(args[i], None);
                    if i < 2 {
                        self.over_rows(v, axes, along)
                    } else {
                        self.spread(v, axes)
                    }
                });
                let d = own(self);
                let at = self.program.places.len() as u32;
                self.program.places.extend(places);
                self.push(Code::Select, 0, n, d, 0, at, self.size(along));
                d
            }
            Op::Array(f, result, args) => return self.array(f, result, exprs.args(args), want),
            Op::Belt(part, v, access, args) => {
                let (belts, shape) = self.belts(v, access, axes);
                let args = self.of_belt(part, shape, exprs.args(args), axes);
                let d = own(self);
                self.push(Code::Belt(part), 0, n, d, belts, args, shape);
                d
            }
        };
        Value { at, axes }
    }

    /// Where a value is already, over all its axes: kept from another equation,
    /// or held from before a loop.
    pub(super) fn found(&self, x: ExprId) -> Option<Value> {
        let kept = self
            .kept
            .get(self.values.of[x as usize] as usize)
            .copied()
            .flatten();
        let kept = kept.map(|at| Value {
            at,
            axes: self.flat.exprs.axes(x),
        });
        kept.or_else(|| self.held.get(&x).copied())
    }

    /// A value at every point of `axes` and, for each, of those that something
    /// goes along. What an equation is over comes before what it goes along, so
    /// for each point the rest are side by side.
    pub(super) fn over_rows(&mut self, v: Value, axes: AxisSet, along: AxisSet) -> u32 {
        debug_assert!(axes == 0 || along == 0 || axes.ilog2() < along.trailing_zeros());
        self.spread(v, axes | along)
    }

    /// Looks `n` numbers up, one or each its own, in one table or each in its
    /// own.
    pub(super) fn look_up(
        &mut self,
        mode: Option<Mode>,
        n: u32,
        d: u32,
        (x, lane): (u32, u8),
        tables: Vec<u32>,
    ) {
        let one = tables.iter().all(|&t| t == tables[0]);
        let at = self.program.places.len() as u32;
        self.program
            .places
            .extend(if one { &tables[..1] } else { &tables[..] });
        let hints = self.program.hints;
        self.program.hints += n;
        self.push(
            Code::Lookup(mode),
            (lane * A) | if one { 0 } else { B },
            n,
            d,
            x,
            at,
            hints,
        );
    }

    /// An array function, which is all there is to the equation of a variable
    /// made for it. The last of the variable's axes are those that it goes
    /// along at once, and for each point of the rest it is another.
    fn array(
        &mut self,
        f: ArrayFunction,
        result: AxisSet,
        args: &[ExprId],
        want: Option<u32>,
    ) -> Value {
        let axes = set_of(self.equation.outer as usize);
        let groups = axes & !result;
        let d = want.unwrap_or_else(|| self.temporary(self.size(axes)));
        let places = if f == ArrayFunction::ElmMap {
            let (bases, slot) = self.map_bases(args[0], axes);
            let offsets = self.value(args[1], None);
            let extent = match self.flat.exprs.op(args[2]) {
                Op::Const(n) => n as u32,
                _ => slot.len,
            };
            vec![bases, self.spread(offsets, axes), slot.at, extent]
        } else {
            // The first arguments are arrays, and the rest have a value for
            // each group.
            let arrays = if matches!(f, ArrayFunction::SortOrder | ArrayFunction::Rank) {
                1
            } else {
                2
            };
            let mut places = Vec::with_capacity(args.len());
            for (i, &x) in args.iter().enumerate() {
                let v = self.value(x, None);
                places.push(self.spread(
                    v,
                    if i < arrays {
                        axes | self.flat.exprs.axes(x)
                    } else {
                        groups
                    },
                ));
            }
            places
        };
        let at = self.program.places.len() as u32;
        self.program.places.extend(places);
        self.push(
            Code::Array(f),
            0,
            self.size(groups),
            d,
            0,
            at,
            self.size(result),
        );
        Value { at: d, axes }
    }

    /// Where in `places` the arguments of what a belt of some shape is asked are:
    /// for each, where the first element's is, and how far on the next one's.
    fn of_belt(&mut self, part: Part, shape: u32, args: &[ExprId], axes: AxisSet) -> u32 {
        let exprs = &self.flat.exprs;
        let shape = &self.flat.conveyors[shape as usize].shape;
        // Which of them stand for what they read from.
        let mut stand = vec![false; args.len()];
        if part == Part::Move {
            let mut at = 3 + shape.leaks.len();
            for place in &shape.places {
                at += 1;
                match place {
                    Place::Entry | Place::Even | Place::Content => {}
                    Place::Table => {
                        stand[at] = true;
                        at += 1;
                    }
                    Place::Source(_) => {
                        stand[at] = true;
                        let Op::Belt(_, from, ..) = exprs.op(args[at]) else {
                            unreachable!("that is what its source is given by")
                        };
                        let from = self.flat.var(from).tables.0;
                        at += 1 + self.flat.conveyors[from as usize].shape.leaks.len();
                    }
                }
            }
        }
        let mut pairs = Vec::with_capacity(2 * args.len());
        for (&x, stands) in args.iter().zip(stand) {
            let pair = match exprs.op(x) {
                Op::Lookup(_, v, access, _) if stands => {
                    let mut tables = self.tables(v, access, axes);
                    tables.resize(self.size(axes) as usize, tables[0]);
                    let at = self.program.places.len() as u32;
                    self.program.places.extend(tables);
                    (at, 0)
                }
                Op::Belt(_, v, access, _) if stands => self.belts(v, access, axes),
                _ => {
                    let v = self.value(x, None);
                    let (at, lane) = self.operand(v, axes);
                    (at, u32::from(lane))
                }
            };
            pairs.extend([pair.0, pair.1]);
        }
        let at = self.program.places.len() as u32;
        self.program.places.extend(pairs);
        at
    }

    /// Roughly how many instructions an expression takes.
    pub(super) fn cost(&self, x: ExprId) -> u32 {
        if self.found(x).is_some() {
            return 0;
        }
        match self.flat.exprs.op(x) {
            Op::Const(_)
            | Op::Nowhere(..)
            | Op::Clock(_)
            | Op::Position(_)
            | Op::PositionIn(..)
            | Op::Load(..) => 0,
            Op::Unary(Unary::Abs | Unary::Not | Unary::Int | Unary::Sqrt, a) => self.cost(a) + 1,
            Op::Unary(_, a) => self.cost(a) + 8,
            Op::Binary(op, a, b) => {
                self.cost(a) + self.cost(b) + if op == Binary::Pow { 8 } else { 1 }
            }
            Op::Ternary(_, a, b, c) => 1 + self.cost(a) + self.cost(b) + self.cost(c),
            Op::Lookup(..) | Op::Reduce(..) | Op::Select(..) | Op::Array(..) | Op::Belt(..) => 4,
        }
    }
}
