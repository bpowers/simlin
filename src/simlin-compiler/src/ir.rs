// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The form equations are compiled from: a tree of operations over an
//! equation's axes.
//!
//! An axis is a loop over a dimension's elements. The first axes of an equation
//! are its variable's own dimensions, and a reduction adds more. An operation
//! is evaluated once for each point of the axes it depends on, so what does not
//! vary along an axis is computed outside that loop without anyone deciding to
//! move it there.

use crate::arithmetic::{self, truthy};
use crate::belt::Part;
use crate::finding::Limits;
use crate::table::Mode;
use simlin_base::ast::BinaryOp;
use simlin_base::dimensions::{DimId, Dims, MapId, NONE};
use simlin_base::names::Map;
use simlin_base::parse::Span;

/// An operation, with all that it works on: an index into [`Exprs`].
pub type ExprId = u32;
/// An axis of an equation: its number among them.
pub type AxisId = u8;
/// A set of axes, a bit for each.
pub type AxisSet = u32;
/// How many axes a set has bits for.
pub const AXES: usize = 32;

/// A variable of the compiled project: an index into `Flat::vars`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct VarId(pub u32);

/// What an axis goes along.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Axis {
    pub dim: DimId,
    pub len: u32,
}

/// Where a load reads along one of a variable's dimensions.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Index {
    /// One element, or no element at all ([`NONE`]), which reads as not a
    /// number.
    At(u32),
    /// The element at the axis's own position.
    Axis(AxisId),
    /// The element a map gives for the axis's position.
    Map(AxisId, MapId),
    /// A position from 1 on that is computed as the model runs. Outside the
    /// dimension it reads not a number.
    Computed(ExprId),
}

/// Where a load reads, an [`Index`] for each dimension of the variable: a run
/// of them in [`Exprs`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Access {
    at: u32,
    len: u32,
}

/// What an operation of many arguments works on: a run of [`ExprId`]s in
/// [`Exprs`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Args {
    at: u32,
    len: u32,
}

/// What the clock says, and where in memory it is: these are the first five
/// places.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clock {
    Time,
    Dt,
    Start,
    Stop,
    /// How long it is from one saved row to the next.
    Save,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unary {
    Not,
    Abs,
    Arccos,
    Arcsin,
    Arctan,
    Cos,
    Cosh,
    Exp,
    Int,
    Ln,
    Log10,
    Round,
    Sign,
    Sin,
    Sinh,
    Sqrt,
    Tan,
    Tanh,
    Trunc,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    Max,
    Min,
    Pow,
    Mod,
    Quantum,
    /// What a division cut to a whole number leaves.
    Rem,
}

impl From<BinaryOp> for Binary {
    fn from(op: BinaryOp) -> Binary {
        match op {
            BinaryOp::Add => Binary::Add,
            BinaryOp::Sub => Binary::Sub,
            BinaryOp::Mul => Binary::Mul,
            BinaryOp::Div => Binary::Div,
            BinaryOp::Exp => Binary::Pow,
            BinaryOp::Mod => Binary::Mod,
            BinaryOp::Lt => Binary::Lt,
            BinaryOp::Lte => Binary::Le,
            BinaryOp::Gt => Binary::Gt,
            BinaryOp::Gte => Binary::Ge,
            BinaryOp::Eq => Binary::Eq,
            BinaryOp::Neq => Binary::Ne,
            BinaryOp::And => Binary::And,
            BinaryOp::Or => Binary::Or,
        }
    }
}

/// Operations on three values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ternary {
    If,
    /// `If` where the first is known to be 0 or 1.
    Pick,
    SafeDiv,
    Sshape,
    /// Reads the clock too.
    Pulse,
    /// Reads the clock too.
    Ramp,
    /// The first, once the third is past the second, and 0 before.
    Step,
}

/// How the values along some axes become one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reducer {
    Sum,
    Product,
    Mean,
    Max,
    Min,
    Stddev,
}

/// Functions that take whole arrays and give an array. Each is all there is to
/// the equation of a variable that is made for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArrayFunction {
    SortOrder,
    Rank,
    ElmMap,
    AllocateAvailable,
    AllocateByPriority,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Const(f64),
    Clock(Clock),
    /// The position along an axis, from 1 on.
    Position(AxisId),
    /// The position from 1 on that a map gives for the one along an axis.
    PositionIn(AxisId, MapId),
    Load(VarId, Access),
    /// A load that reads no element whatever its other indexes are, by the
    /// variable, along which of its dimensions, and whether it is before the
    /// first or past the last, if that is known: not a number.
    Nowhere(VarId, u32, Option<bool>),
    Unary(Unary, ExprId),
    Binary(Binary, ExprId, ExprId),
    Ternary(Ternary, ExprId, ExprId, ExprId),
    /// Looks a value up in a table of a variable, in the table's own mode
    /// unless one is given.
    Lookup(Option<Mode>, VarId, Access, ExprId),
    /// Combines the values along the axes in the set.
    Reduce(Reducer, AxisSet, ExprId),
    /// `VECTOR SELECT(selection, values, if none, action, _)` along the axes in
    /// the set.
    Select(AxisSet, Args),
    /// Gives an array over the axes in the set, once for each point of the
    /// rest.
    Array(ArrayFunction, AxisSet, Args),
    /// Asks something of the belt of a conveyor, or has it go on. Where a belt is
    /// loaded or goes on, that is all there is to the equation. Some arguments of
    /// [`Part::Move`] stand for what they read from and not for its value: a
    /// lookup for the table, and a belt's size for the belt.
    Belt(Part, VarId, Access, Args),
}

/// There are many of them, so one more number in the longest makes every compile
/// slower.
const _: () = assert!(size_of::<Op>() == 24);

/// Every operation of a project's equations.
#[derive(Clone, Default, Debug)]
pub struct Exprs {
    ops: Vec<Op>,
    /// The axes each operation depends on.
    axes: Vec<AxisSet>,
    /// How many operations tall the tree under each one is.
    heights: Vec<u32>,
    /// Where in its equation's text each operation was written.
    spans: Vec<Span>,
    /// The text that operations pushed now come from.
    pub here: Span,
    indexes: Vec<Index>,
    /// Of the indexes that are no element, whether each that a subscript was
    /// worked out to is before the first, by its place in `indexes`.
    before: Vec<(u32, bool)>,
    lists: Vec<ExprId>,
    /// By the arm of an `IF` that is its value whatever else is so, the one that
    /// is not. Only a person has a use for that: it is no part of an equation.
    passed_over: Map<ExprId, Vec<PassedOver>>,
}

/// The arm of an `IF` that is never taken, as its condition is a constant.
#[derive(Clone, Copy, Debug)]
pub struct PassedOver {
    pub arm: ExprId,
    /// Whether it is the one for a condition that holds.
    pub is_then: bool,
    /// Where the `IF` is.
    pub span: Span,
}

impl Exprs {
    pub fn op(&self, x: ExprId) -> Op {
        self.ops[x as usize]
    }

    /// How many operations there are.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// The axes an operation depends on.
    pub fn axes(&self, x: ExprId) -> AxisSet {
        self.axes[x as usize]
    }

    pub fn height(&self, x: ExprId) -> u32 {
        self.heights[x as usize]
    }

    pub fn span(&self, x: ExprId) -> Span {
        self.spans[x as usize]
    }

    /// Says that an operation is what all of a text came to.
    pub fn set_span(&mut self, x: ExprId, span: Span) {
        self.spans[x as usize] = span;
    }

    pub fn indexes(&self, a: Access) -> &[Index] {
        &self.indexes[a.at as usize..(a.at + a.len) as usize]
    }

    pub fn args(&self, a: Args) -> &[ExprId] {
        &self.lists[a.at as usize..(a.at + a.len) as usize]
    }

    pub fn access(&mut self, indexes: &[Index]) -> Access {
        let at = self.indexes.len() as u32;
        self.indexes.extend_from_slice(indexes);
        Access {
            at,
            len: indexes.len() as u32,
        }
    }

    /// Says of an access whose index along a dimension is no element that it is
    /// before the first, or past the last.
    pub fn set_before(&mut self, a: Access, dimension: usize, before: bool) {
        self.before.push((a.at + dimension as u32, before));
    }

    /// What was said by [`Exprs::set_before`].
    pub fn is_before(&self, a: Access, dimension: usize) -> Option<bool> {
        let at = a.at + dimension as u32;
        self.before.iter().rev().find(|b| b.0 == at).map(|b| b.1)
    }

    pub fn list(&mut self, args: &[ExprId]) -> Args {
        let at = self.lists.len() as u32;
        self.lists.extend_from_slice(args);
        Args {
            at,
            len: args.len() as u32,
        }
    }

    /// Whether an access has an index that is computed as the model runs.
    pub fn is_computed(&self, a: Access) -> bool {
        self.indexes(a)
            .iter()
            .any(|i| matches!(i, Index::Computed(_)))
    }

    /// The axes an access depends on.
    pub fn access_axes(&self, a: Access) -> AxisSet {
        self.indexes(a).iter().fold(0, |set, i| {
            set | match *i {
                Index::At(_) => 0,
                Index::Axis(a) | Index::Map(a, _) => 1 << a,
                Index::Computed(x) => self.axes(x),
            }
        })
    }

    pub fn push(&mut self, op: Op) -> ExprId {
        let nowhere = |a: Access| self.indexes(a).iter().position(|i| *i == Index::At(NONE));
        let op = if let Op::Load(v, a) | Op::Belt(_, v, a, _) = op
            && let Some(dimension) = nowhere(a)
        {
            Op::Nowhere(v, dimension as u32, self.is_before(a, dimension))
        } else {
            op
        };
        let all = |args: Args| self.args(args).iter().fold(0, |set, &x| set | self.axes(x));
        let axes = match op {
            Op::Const(_) | Op::Clock(_) | Op::Nowhere(..) => 0,
            Op::Position(a) | Op::PositionIn(a, _) => 1 << a,
            Op::Load(_, a) => self.access_axes(a),
            Op::Unary(_, a) => self.axes(a),
            Op::Binary(_, a, b) => self.axes(a) | self.axes(b),
            Op::Ternary(_, a, b, c) => self.axes(a) | self.axes(b) | self.axes(c),
            Op::Lookup(_, _, a, x) => self.access_axes(a) | self.axes(x),
            Op::Reduce(_, along, x) => self.axes(x) & !along,
            Op::Select(along, args) => all(args) & !along,
            Op::Array(_, result, args) => all(args) | result,
            Op::Belt(_, _, a, args) => self.access_axes(a) | all(args),
        };
        self.ops.push(op);
        self.axes.push(axes);
        self.spans.push(self.here);
        let x = self.ops.len() as ExprId - 1;
        let mut below = 0;
        self.parts(x, &mut |part| below = below.max(self.height(part)));
        self.heights.push(below + 1);
        x
    }

    /// Has a load read its variable by other indexes, which depend on the same
    /// axes.
    pub fn load_from(&mut self, x: ExprId, indexes: &[Index]) {
        let access = self.access(indexes);
        if let Op::Load(_, a) = &mut self.ops[x as usize] {
            *a = access;
        }
    }

    /// Has an expression be a read of a variable that has its value along the
    /// axes it depends on.
    pub fn read_from(&mut self, x: ExprId, v: VarId) {
        let indexes: Vec<Index> = bits(self.axes(x)).map(Index::Axis).collect();
        self.ops[x as usize] = Op::Load(v, self.access(&indexes));
    }

    pub fn number(&mut self, v: f64) -> ExprId {
        self.push(Op::Const(v))
    }

    fn known(&self, x: ExprId) -> Option<f64> {
        if let Op::Const(v) = self.op(x) {
            Some(v)
        } else {
            None
        }
    }

    /// Two constants combine now, where that gives the same bits as the machine
    /// would. A power is left to the machine: what `powf` gives differs from
    /// one platform to another (its documentation says so).
    pub fn binary(&mut self, op: Binary, a: ExprId, b: ExprId) -> ExprId {
        if let (Some(l), Some(r)) = (self.known(a), self.known(b))
            && op != Binary::Pow
        {
            return self.number(arithmetic::binary(op, l, r));
        }
        self.push(Op::Binary(op, a, b))
    }

    pub fn unary(&mut self, op: Unary, a: ExprId) -> ExprId {
        if let (Unary::Not, Some(v)) = (op, self.known(a)) {
            return self.number(arithmetic::unary(op, v));
        }
        self.push(Op::Unary(op, a))
    }

    /// `IF`: one arm alone where the condition is a constant.
    pub fn choose(&mut self, condition: ExprId, then: ExprId, otherwise: ExprId) -> ExprId {
        let Some(v) = self.known(condition) else {
            return self.push(Op::Ternary(Ternary::If, condition, then, otherwise));
        };
        let is_then = !truthy(v);
        let (taken, arm) = if is_then {
            (otherwise, then)
        } else {
            (then, otherwise)
        };
        let span = self.here;
        let all = self.passed_over.entry(taken).or_default();
        all.push(PassedOver { arm, is_then, span });
        taken
    }

    /// The arms that were passed over for one.
    pub fn passed_over(&self, taken: ExprId) -> &[PassedOver] {
        self.passed_over.get(&taken).map_or(&[], |all| all)
    }

    /// The value of an expression that reads nothing but positions, at a point:
    /// `at` is where that is along an axis, from 0 on.
    pub fn value_at(
        &self,
        x: ExprId,
        dims: &Dims,
        at: &dyn Fn(AxisId) -> Option<u32>,
    ) -> Option<f64> {
        let go = |x| self.value_at(x, dims, at);
        Some(match self.op(x) {
            Op::Const(v) => v,
            Op::Position(a) => f64::from(at(a)?) + 1.0,
            Op::PositionIn(a, m) => match dims.map(m)[at(a)? as usize] {
                NONE => f64::NAN,
                position => f64::from(position) + 1.0,
            },
            Op::Unary(op, a) => arithmetic::unary(op, go(a)?),
            Op::Binary(op, a, b) => arithmetic::binary(op, go(a)?, go(b)?),
            Op::Ternary(Ternary::If, c, t, f) => {
                if truthy(go(c)?) {
                    go(t)?
                } else {
                    go(f)?
                }
            }
            _ => return None,
        })
    }

    /// A copy of `x` with its axes changed as `change` says.
    pub fn copy(&mut self, x: ExprId, change: &mut dyn Change) -> ExprId {
        let span = self.span(x);
        let op = match self.op(x) {
            op @ (Op::Const(_) | Op::Clock(_) | Op::Nowhere(..)) => op,
            Op::Position(a) => change.position(a),
            Op::PositionIn(a, m) => match change.index(Index::Map(a, m)) {
                Index::Map(a, m) => Op::PositionIn(a, m),
                Index::At(at) if at != NONE => Op::Const(f64::from(at) + 1.0),
                _ => Op::Const(f64::NAN),
            },
            Op::Load(v, a) => Op::Load(v, self.copy_access(a, change)),
            Op::Unary(op, a) => {
                let a = self.copy(a, change);
                self.here = span;
                return self.unary(op, a);
            }
            Op::Binary(op, a, b) => {
                let (a, b) = (self.copy(a, change), self.copy(b, change));
                self.here = span;
                return self.binary(op, a, b);
            }
            Op::Ternary(op, a, b, c) => {
                let (a, b, c) = (
                    self.copy(a, change),
                    self.copy(b, change),
                    self.copy(c, change),
                );
                self.here = span;
                if op == Ternary::If {
                    return self.choose(a, b, c);
                }
                Op::Ternary(op, a, b, c)
            }
            Op::Lookup(m, v, a, x) => {
                Op::Lookup(m, v, self.copy_access(a, change), self.copy(x, change))
            }
            Op::Reduce(r, along, x) => Op::Reduce(r, change.set(along), self.copy(x, change)),
            Op::Select(along, args) => Op::Select(change.set(along), self.copy_args(args, change)),
            Op::Array(f, result, args) => {
                Op::Array(f, change.set(result), self.copy_args(args, change))
            }
            Op::Belt(part, v, a, args) => Op::Belt(
                part,
                v,
                self.copy_access(a, change),
                self.copy_args(args, change),
            ),
        };
        self.here = span;
        self.push(op)
    }

    fn copy_args(&mut self, args: Args, change: &mut dyn Change) -> Args {
        let args = self.args(args).to_vec();
        let args: Vec<ExprId> = args.into_iter().map(|x| self.copy(x, change)).collect();
        self.list(&args)
    }

    fn copy_access(&mut self, a: Access, change: &mut dyn Change) -> Access {
        let mut indexes = self.indexes(a).to_vec();
        for i in &mut indexes {
            *i = if let Index::Computed(x) = *i {
                Index::Computed(self.copy(x, change))
            } else {
                change.index(*i)
            };
        }
        self.access(&indexes)
    }

    /// Calls `f` for each expression an operation works on, those of its
    /// computed indexes too.
    pub fn parts(&self, x: ExprId, f: &mut dyn FnMut(ExprId)) {
        let computed = |a: Access, f: &mut dyn FnMut(ExprId)| {
            for i in self.indexes(a) {
                if let Index::Computed(x) = *i {
                    f(x);
                }
            }
        };
        match self.op(x) {
            Op::Const(_)
            | Op::Clock(_)
            | Op::Nowhere(..)
            | Op::Position(_)
            | Op::PositionIn(..) => {}
            Op::Load(_, a) => computed(a, f),
            Op::Unary(_, a) | Op::Reduce(_, _, a) => f(a),
            Op::Binary(_, a, b) => [a, b].into_iter().for_each(f),
            Op::Ternary(_, a, b, c) => [a, b, c].into_iter().for_each(f),
            Op::Lookup(_, _, a, x) => {
                computed(a, f);
                f(x);
            }
            Op::Select(_, args) | Op::Array(_, _, args) => {
                self.args(args).iter().for_each(|&x| f(x))
            }
            Op::Belt(_, _, a, args) => {
                computed(a, f);
                self.args(args).iter().for_each(|&x| f(x));
            }
        }
    }

    /// Calls `f` for an operation and each that it is made of.
    pub fn each(&self, x: ExprId, f: &mut dyn FnMut(ExprId)) {
        f(x);
        self.parts(x, &mut |x| self.each(x, f));
    }

    /// Whether `test` holds for an operation or any that it is made of.
    pub fn any(&self, x: ExprId, test: &mut dyn FnMut(ExprId) -> bool) -> bool {
        let mut found = test(x);
        self.parts(x, &mut |x| found = found || self.any(x, test));
        found
    }

    /// The axis that a large reduction goes along one position at a time, so that
    /// what it combines is never there all at once. It is the outermost of
    /// those it combines that has positions to go along, which keeps the order
    /// they are combined in, and so the bits.
    pub fn loop_axis(&self, x: ExprId, axes: &[Axis], limits: &Limits) -> Option<AxisId> {
        let Op::Reduce(reducer, set, of) = self.op(x) else {
            return None;
        };
        let a = bits(set).find(|&a| axes[a as usize].len > 1)?;
        let all = points(axes, self.axes(of) | set);
        let at_a_position = all / u64::from(axes[a as usize].len);
        // With little to do at a position, telling the machine what it is takes
        // longer than doing it. That is worth it only where there are so many
        // points that they would take much memory.
        let large = all > limits.at_once && at_a_position >= limits.at_a_position
            || all > limits.at_once * 128 && at_a_position >= limits.at_a_position / 8;
        // A standard deviation goes through what it combines twice.
        (large && reducer != Reducer::Stddev && self.moves(of, a)).then_some(a)
    }

    /// Whether an expression can be had for one position along an axis at a
    /// time: what it reads by that position is a plain read.
    fn moves(&self, x: ExprId, a: AxisId) -> bool {
        let is_along = |i: &Index| matches!(i, Index::Axis(b) | Index::Map(b, _) if *b == a);
        let own = |access: Access| self.indexes(access).iter().any(is_along);
        let one = self.axes(x) >> a & 1 == 0
            || match self.op(x) {
                Op::Load(_, access) => !(own(access) && self.is_computed(access)),
                Op::Lookup(_, _, access, _) => !own(access),
                Op::Select(..) | Op::Array(..) | Op::Belt(..) => false,
                _ => true,
            };
        let mut all = one;
        self.parts(x, &mut |x| all = all && self.moves(x, a));
        all
    }

    /// Calls `f` for each variable an expression reads, tables aside, and where
    /// it reads it. What loads a belt reads nothing of it.
    pub fn reads(&self, x: ExprId, f: &mut dyn FnMut(VarId, Access)) {
        self.each(x, &mut |x| match self.op(x) {
            Op::Belt(Part::Load | Part::List, ..) => {}
            Op::Load(v, a) | Op::Belt(_, v, a, _) => f(v, a),
            _ => {}
        });
    }
}

/// What a copy of an expression does with its axes.
pub trait Change {
    /// What the position along an axis becomes.
    fn position(&mut self, a: AxisId) -> Op;
    /// What an index that is not computed becomes.
    fn index(&mut self, i: Index) -> Index;
    /// What the axes an operation goes along become.
    fn set(&mut self, axes: AxisSet) -> AxisSet;
}

/// Gives each axis another number.
pub struct Renumber(pub [AxisId; AXES]);

impl Change for Renumber {
    fn position(&mut self, a: AxisId) -> Op {
        Op::Position(self.0[a as usize])
    }

    fn index(&mut self, i: Index) -> Index {
        match i {
            Index::Axis(a) => Index::Axis(self.0[a as usize]),
            Index::Map(a, m) => Index::Map(self.0[a as usize], m),
            i => i,
        }
    }

    fn set(&mut self, axes: AxisSet) -> AxisSet {
        bits(axes).fold(0, |set, a| set | 1 << self.0[a as usize])
    }
}

/// Fixes some axes at one position each, and gives the rest other numbers.
pub struct Pin<'a> {
    /// Where the first axes are fixed, [`NONE`] for one that is not.
    pub at: &'a [u32],
    pub rest: Renumber,
    pub dims: &'a Dims,
}

impl Pin<'_> {
    fn fixed(&self, a: AxisId) -> Option<u32> {
        self.at.get(a as usize).copied().filter(|&p| p != NONE)
    }
}

impl Change for Pin<'_> {
    fn position(&mut self, a: AxisId) -> Op {
        self.fixed(a).map_or_else(
            || self.rest.position(a),
            |at| Op::Const(f64::from(at) + 1.0),
        )
    }

    fn index(&mut self, i: Index) -> Index {
        let (Index::Axis(a) | Index::Map(a, _)) = i else {
            return i;
        };
        match (self.fixed(a), i) {
            (None, _) => self.rest.index(i),
            (Some(at), Index::Map(_, m)) => Index::At(self.dims.map(m)[at as usize]),
            (Some(at), _) => Index::At(at),
        }
    }

    fn set(&mut self, axes: AxisSet) -> AxisSet {
        let left = bits(axes)
            .filter(|&a| self.fixed(a).is_none())
            .fold(0, |set, a| set | 1 << a);
        self.rest.set(left)
    }
}

/// The axes in a set, the first first.
pub fn bits(mut set: AxisSet) -> impl Iterator<Item = AxisId> {
    std::iter::from_fn(move || {
        let a = (set != 0).then(|| set.trailing_zeros() as AxisId)?;
        set &= set - 1;
        Some(a)
    })
}

/// How many points a set of axes has, or the most there is a number for.
pub fn points(axes: &[Axis], set: AxisSet) -> u64 {
    bits(set).fold(1, |n, a| n.saturating_mul(u64::from(axes[a as usize].len)))
}
