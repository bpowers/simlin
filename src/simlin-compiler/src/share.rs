// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which expressions are the same, and which hold still during a run.
//!
//! Every operation in a list of equations gets a number, two getting one number
//! exactly when they compute the same value from the same values. What is
//! computed more than once at each step is then computed once and kept, and
//! what does not change from step to step is computed as the run starts.

use crate::ir::{Access, AxisSet, Clock, ExprId, Index, Op, Ternary, bits, points};
use crate::lower::{Class, Equation, Flat};
use crate::order::Often;
use simlin_base::names::Map;

/// What is known of a value.
#[derive(Clone, Copy, Default, Debug)]
pub struct Value {
    /// How many times the equations write it.
    pub uses: u32,
    /// Whether it is the same at every step.
    pub still: bool,
    /// Whether it is more than a read of memory.
    pub work: bool,
}

/// What makes two values the same: the operation, and the numbers of what it
/// works on. An axis is by its number and its length, since a value is over all
/// of them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Const(u64),
    Clock(u8),
    Position(u8, u32),
    PositionIn(u8, u32),
    /// A list, by the one that is all of it but its last, and that.
    List(u32, u32),
    /// An index, by its kind and two numbers that say what it is.
    Index(u8, u32, u32),
    /// The points of the axes something goes along, which it need not read by
    /// any of them.
    Points(AxisSet, u64),
    Load(u32, u32),
    Unary(u8, u32),
    Binary(u8, u32, u32),
    Ternary(u8, u32, u32, u32),
    Lookup(u8, u32, u32, u32),
    Reduce(u8, u32, u32),
    Select(u32, u32),
    Array(u8, u32, u32),
    /// What a belt gives, by the operation: no two are the same.
    Belt(u32),
}

/// The values of some equations, by number. Number 0 is of none.
#[derive(Default)]
pub struct Values {
    numbers: Map<Key, u32>,
    pub all: Vec<Value>,
    /// For each operation, its value's number; 0 for one not seen.
    pub of: Vec<u32>,
}

impl Values {
    pub fn new(flat: &Flat) -> Values {
        Values {
            numbers: Map::default(),
            all: vec![Value::default()],
            of: vec![0; flat.exprs.len()],
        }
    }

    fn number(&mut self, key: Key, still: bool, work: bool) -> u32 {
        let next = self.all.len() as u32;
        let n = *self.numbers.entry(key).or_insert(next);
        if n == next {
            self.all.push(Value {
                uses: 0,
                still,
                work,
            });
        }
        self.all[n as usize].uses += 1;
        n
    }

    fn still(&self, n: u32) -> bool {
        self.all[n as usize].still
    }

    /// Numbers an expression of `e`.
    pub fn visit(&mut self, flat: &Flat, often: &[Often], e: &Equation, x: ExprId) -> u32 {
        let len = |a: u8| e.axes[a as usize].len;
        let along = |v: &mut Self, set: AxisSet| {
            v.number(Key::Points(set, points(&e.axes, set)), false, false)
        };
        let list = |v: &mut Self, before: u32, n: u32| v.number(Key::List(before, n), false, false);
        let n = match flat.exprs.op(x) {
            Op::Const(v) => self.number(Key::Const(v.to_bits()), true, false),
            Op::Nowhere(..) => self.number(Key::Const(f64::NAN.to_bits()), true, false),
            Op::Clock(c) => self.number(Key::Clock(c as u8), c != Clock::Time, false),
            Op::Position(a) => self.number(Key::Position(a, len(a)), true, false),
            // A map is as long as what it is along.
            Op::PositionIn(a, m) => self.number(Key::PositionIn(a, m.0), true, false),
            Op::Load(v, access) => {
                let (at, fixed) = self.access(flat, often, e, access);
                let holds = often[v.0 as usize] != Often::Step
                    && matches!(flat.var(v).class, Class::Value | Class::Initial);
                self.number(
                    Key::Load(v.0, at),
                    holds && fixed,
                    flat.exprs.is_computed(access),
                )
            }
            Op::Unary(op, a) => {
                let a = self.visit(flat, often, e, a);
                self.number(Key::Unary(op as u8, a), self.still(a), true)
            }
            Op::Binary(op, a, b) => {
                let [a, b] = [a, b].map(|x| self.visit(flat, often, e, x));
                self.number(
                    Key::Binary(op as u8, a, b),
                    self.still(a) && self.still(b),
                    true,
                )
            }
            Op::Ternary(op, a, b, c) => {
                let [a, b, c] = [a, b, c].map(|x| self.visit(flat, often, e, x));
                let by_clock = matches!(op, Ternary::Pulse | Ternary::Ramp);
                let still = self.still(a) && self.still(b) && self.still(c) && !by_clock;
                self.number(Key::Ternary(op as u8, a, b, c), still, true)
            }
            Op::Lookup(mode, v, access, a) => {
                let (at, fixed) = self.access(flat, often, e, access);
                let a = self.visit(flat, often, e, a);
                let mode = mode.map_or(0, |m| m as u8 + 1);
                self.number(Key::Lookup(mode, v.0, at, a), fixed && self.still(a), true)
            }
            Op::Reduce(reducer, set, a) => {
                let a = self.visit(flat, often, e, a);
                let along = along(self, set);
                self.number(Key::Reduce(reducer as u8, along, a), self.still(a), true)
            }
            op @ (Op::Select(set, args) | Op::Array(_, set, args)) => {
                // The axes one by one: an array's shape is more than how many
                // points it has.
                let mut all = bits(set).fold(0, |all, a| {
                    let axis = along(self, 1 << a);
                    list(self, all, axis)
                });
                let shape = all;
                let mut still = true;
                for &a in flat.exprs.args(args) {
                    let a = self.visit(flat, often, e, a);
                    still &= self.still(a);
                    all = list(self, all, a);
                }
                let key = if let Op::Array(f, ..) = op {
                    Key::Array(f as u8, shape, all)
                } else {
                    Key::Select(shape, all)
                };
                self.number(key, still, true)
            }
            Op::Belt(_, _, access, args) => {
                self.access(flat, often, e, access);
                for &a in flat.exprs.args(args) {
                    self.visit(flat, often, e, a);
                }
                self.number(Key::Belt(x), false, true)
            }
        };
        // An expression may have been made since.
        if self.of.len() <= x as usize {
            self.of.resize(x as usize + 1, 0);
        }
        self.of[x as usize] = n;
        n
    }

    /// Numbers where a variable is read, and says whether that holds still.
    fn access(
        &mut self,
        flat: &Flat,
        often: &[Often],
        e: &Equation,
        access: Access,
    ) -> (u32, bool) {
        let (mut all, mut still) = (0, true);
        for i in flat.exprs.indexes(access) {
            let key = match *i {
                Index::At(at) => Key::Index(0, at, 0),
                Index::Axis(a) => Key::Index(1, u32::from(a), e.axes[a as usize].len),
                Index::Map(a, m) => Key::Index(2, u32::from(a), m.0),
                Index::Computed(x) => {
                    let n = self.visit(flat, often, e, x);
                    still &= self.still(n);
                    Key::Index(3, n, 0)
                }
            };
            let n = self.number(key, false, false);
            all = self.number(Key::List(all, n), false, false);
        }
        (all, still)
    }
}
