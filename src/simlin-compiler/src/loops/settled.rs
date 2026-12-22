// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The sign of each link that its equation settles, before anything is run.
//!
//! A run can show a sign that the text does not say, and trying the equation at
//! one point shows only the sign at that point. So an equation is walked through
//! with nothing taken for known but what holds at every step: a constant is its
//! value, and whatever else changes is anything that its own equation can give.
//! A source is then said to push its target up where the target can only go up
//! as the source does, from whatever to whatever; one that nothing changes stays
//! on its side of zero. Everything else has no sign until a run shows one.
//!
//! What a run did not move, a constant above all, shows none. Of a run it is known
//! what else there was, so the same walk is made with every value for what it was
//! in that run.

use std::f64::consts::PI;

use super::Ready;
use super::edges::{Node, TRIES, unsettled};
use super::links::{How, Link};
use super::score::Scores;
use crate::arithmetic::{self, truthy};
use crate::finding::Finding;
use crate::ir::{
    AXES, Access, Axis, Binary, Clock, ExprId, Index, Op, Reducer, Ternary, Unary, VarId, points,
};
use crate::lower::{Class, Equation, Flat};
use crate::run::{History, Run};
use crate::table::Mode;
use simlin_base::dimensions::NONE;
use simlin_base::names::Map;

/// How much of equations is walked through: some hundredths of a second. Past it
/// no more signs are known.
const WORK: u64 = 5_000_000;

/// The least and the most that a value can be, and whether it can be no number: that
/// is neither more nor less than anything, and holds as a condition. A stock is a
/// number, or nothing would be known of what reads one.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Range(f64, f64, bool);

const ANY: Range = Range(f64::NEG_INFINITY, f64::INFINITY, false);
const ANY_OR_NONE: Range = Range(f64::NEG_INFINITY, f64::INFINITY, true);
const TRUTH: Range = Range(0.0, 1.0, false);

impl Range {
    fn one(v: f64) -> Range {
        Range::of([v])
    }

    /// Where an end is no number, nothing is known of it.
    fn tidy(self) -> Range {
        let or = |v: f64, other: f64| if v.is_nan() { other } else { v };
        Range(or(self.0, ANY.0), or(self.1, ANY.1), self.2)
    }

    /// The same, of what is no number if something else is none.
    fn unless(self, is_none: bool) -> Range {
        Range(self.0, self.1, self.2 || is_none)
    }

    fn is_zero(self) -> bool {
        self.0 == 0.0 && self.1 == 0.0
    }

    fn has(self, v: f64) -> bool {
        self.0 <= v && v <= self.1
    }

    fn of(values: impl IntoIterator<Item = f64>) -> Range {
        let mut all = Range(f64::INFINITY, f64::NEG_INFINITY, false);
        for v in values {
            if v.is_nan() {
                return ANY_OR_NONE;
            }
            all = Range(all.0.min(v), all.1.max(v), false);
        }
        if all.0 > all.1 { ANY } else { all }
    }

    fn or(self, other: Range) -> Range {
        Range(self.0.min(other.0), self.1.max(other.1), self.2 || other.2)
    }

    /// The value, if there is only one that it can be.
    fn known(self) -> Option<f64> {
        (self.0 == self.1 && !self.2).then_some(self.0)
    }

    /// What a function that only goes up gives.
    fn up(self, f: impl Fn(f64) -> f64) -> Range {
        Range(f(self.0), f(self.1), self.2).tidy()
    }

    fn negative(self) -> Range {
        Range(-self.1, -self.0, self.2)
    }

    fn times(self, other: Range) -> Range {
        // Nothing times what has no bound is nothing: the bound is no value.
        let of = |a: f64, b: f64| if a == 0.0 || b == 0.0 { 0.0 } else { a * b };
        let (Range(a, b, _), Range(c, d, _)) = (self, other);
        Range::of([of(a, c), of(a, d), of(b, c), of(b, d)]).unless(self.2 || other.2)
    }

    /// One over it.
    fn over(self) -> Range {
        if self.0 < 0.0 && self.1 > 0.0 || self.is_zero() {
            return ANY;
        }
        // A bound of zero is come to from the side that the values are on.
        let end = |v: f64, side: f64| if v == 0.0 { side } else { 1.0 / v };
        Range(end(self.1, ANY.0), end(self.0, ANY.1), self.2)
    }

    /// The side of zero that `n` such values multiplied are on.
    fn of_many(self, n: u64) -> Range {
        if n == 0 || self.0 >= 0.0 || self.1 <= 0.0 && n.is_multiple_of(2) {
            Range(0.0, ANY.1, self.2)
        } else if self.1 <= 0.0 {
            Range(ANY.0, 0.0, self.2)
        } else {
            ANY
        }
    }

    /// Every number that is on the same side of zero as all of it.
    fn side(self) -> Range {
        if self.0 >= 0.0 && self.1 > 0.0 {
            Range(0.0, ANY.1, self.2)
        } else if self.1 <= 0.0 && self.0 < 0.0 {
            Range(ANY.0, 0.0, self.2)
        } else {
            ANY
        }
    }

    /// Whether it holds as a condition, if it always does or never does.
    fn holds(self) -> Option<bool> {
        if self.is_zero() {
            (!self.2).then_some(false)
        } else if self.0 > 0.0 && truthy(self.0) || self.1 < 0.0 && truthy(self.1) {
            Some(true)
        } else {
            None
        }
    }
}

/// Which ways a value can go as its source goes up: neither where the source
/// does nothing to it.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
struct Goes {
    up: bool,
    down: bool,
}

const UP: Goes = Goes {
    up: true,
    down: false,
};
const EITHER: Goes = Goes {
    up: true,
    down: true,
};

impl Goes {
    fn is_nothing(self) -> bool {
        self == Goes::default()
    }

    fn is_settled(self) -> bool {
        self.up != self.down
    }

    fn or(self, other: Goes) -> Goes {
        Goes {
            up: self.up || other.up,
            down: self.down || other.down,
        }
    }

    fn turned(self) -> Goes {
        Goes {
            up: self.down,
            down: self.up,
        }
    }

    fn either(self) -> Goes {
        if self.is_nothing() { self } else { EITHER }
    }

    /// The way it goes times something.
    fn times(self, by: Range) -> Goes {
        if by.is_zero() {
            Goes::default()
        } else if by.0 >= 0.0 {
            self
        } else if by.1 <= 0.0 {
            self.turned()
        } else {
            self.either()
        }
    }
}

/// Where along an equation's axes a walk is: [`NONE`] for anywhere.
type At = [u32; AXES];
const ANYWHERE: At = [NONE; AXES];

/// What moves: a variable, and which of its elements, or [`NONE`] for any.
type Source = (VarId, u32);

struct Walk<'a> {
    flat: &'a Flat,
    ready: &'a Ready,
    /// The least and the most that each place has held, and from which place on
    /// that is all there is to it: of what the equations settle, the constants, by
    /// every value that they were given; of a run everything.
    least: Vec<f64>,
    most: Vec<f64>,
    known: u32,
    /// The variable that is thought to move, and of each part of the equation that
    /// is walked through which ways it goes then and what it can be.
    moves: VarId,
    parts: Map<VarId, (Goes, Range)>,
    /// The clock's time over a run.
    time: Range,
    /// What each variable can be, all its elements together.
    of: Vec<Range>,
    /// The axes of the equation that is walked through.
    axes: &'a [Axis],
    work: u64,
}

impl<'a> Walk<'a> {
    fn new(ready: &'a Ready, least: Vec<f64>, most: Vec<f64>, known: u32, time: Range) -> Walk<'a> {
        let flat = ready.compiled.flat();
        let mut walk = Walk {
            flat,
            ready,
            least,
            most,
            known,
            moves: VarId(NONE),
            parts: Map::default(),
            time,
            of: vec![ANY; flat.vars.len()],
            axes: &[],
            work: 0,
        };
        walk.learn();
        walk
    }

    /// Which ways each link goes.
    fn links(&mut self) -> Vec<Goes> {
        let links = &self.ready.links;
        let mut out = Vec::with_capacity(links.links.len());
        for m in &links.moves {
            let these = &links.links[m.links.0 as usize..m.links.1 as usize];
            let by_weight = |l: &Link, goes: Goes| goes.times(Range::one(l.weight));
            let (How::Run(e) | How::Terms(e)) = m.how else {
                out.extend(these.iter().map(|l| by_weight(l, UP)));
                continue;
            };
            let equations = links.equations[e as usize].iter();
            let all: Vec<_> = equations
                .map(|&e| &self.flat.equations[e as usize])
                .collect();
            let Some((equation, parts)) = all.split_last() else {
                unreachable!("an equation comes after its parts")
            };
            // Of all elements together, which nearly always settles it for each.
            let mut all = EITHER;
            self.moves = VarId(NONE);
            for l in these {
                let v = self.ready.owner[l.from as usize];
                if self.moves != v {
                    self.moves = v;
                    self.parts.clear();
                    for part in parts {
                        let goes = self.anywhere(part, v);
                        let range = self.range(part.x, &ANYWHERE);
                        self.parts.insert(part.var, (goes, range));
                    }
                    all = self.anywhere(equation, v);
                }
                let mut goes = all;
                if !goes.is_settled() && parts.is_empty() && self.work < WORK {
                    let slot = self.ready.compiled.program().slots[v.0 as usize];
                    let points = &links.points[l.points.0 as usize..l.points.1 as usize];
                    goes = Goes::default();
                    for &point in points {
                        let mut at = ANYWHERE;
                        let mut left = point;
                        let outer = &equation.axes[..equation.outer as usize];
                        for (at, axis) in at.iter_mut().zip(outer).rev() {
                            (*at, left) = (left % axis.len, left / axis.len);
                        }
                        goes = goes.or(self.goes(equation.x, &at, (v, l.from - slot.at)));
                    }
                }
                out.push(by_weight(l, goes));
            }
        }
        out
    }

    /// Which ways an equation goes at any of its elements, as any of a variable's
    /// goes up.
    fn anywhere(&mut self, equation: &'a Equation, v: VarId) -> Goes {
        self.axes = &equation.axes;
        if self.work < WORK {
            self.goes(equation.x, &ANYWHERE, (v, NONE))
        } else {
            EITHER
        }
    }

    /// What each variable's equations let it be.
    fn learn(&mut self) {
        for v in 0..self.flat.vars.len() {
            let slot = self.ready.compiled.program().slots[v];
            if slot.len > 0 && slot.at >= self.known {
                let places = slot.at as usize..(slot.at + slot.len) as usize;
                let least = self.least[places.clone()].iter();
                self.of[v] = Range::of(least.chain(&self.most[places]).copied());
            }
        }
        // How many elements are still to come, and what the others can be.
        let mut open: Vec<(u32, Option<Range>)> =
            self.flat.vars.iter().map(|v| (v.len, None)).collect();
        for &e in &self.ready.order {
            let equation = &self.flat.equations[e as usize];
            let v = equation.var.0 as usize;
            if self.flat.vars[v].class != Class::Value || self.is_known(equation.var) {
                continue;
            }
            self.axes = &equation.axes;
            let range = self.range(equation.x, &ANYWHERE);
            let (left, all) = &mut open[v];
            *left = left.saturating_sub(equation.points());
            *all = Some(all.map_or(range, |all| all.or(range)));
            if *left == 0 {
                self.of[v] = range.or(all.unwrap_or(range));
            }
        }
    }

    fn is_known(&self, v: VarId) -> bool {
        self.ready.compiled.program().slots[v.0 as usize].at >= self.known
    }

    /// Calls `f` with each element that an access can be of.
    fn elements(&self, v: VarId, access: Access, at: &At, f: &mut dyn FnMut(u32)) {
        let dims = &self.flat.var(v).dims;
        let mut all = vec![0u32];
        for (index, d) in self.flat.exprs.indexes(access).iter().zip(dims) {
            let one = self.position(*index, at);
            if one == Some(NONE) {
                return;
            }
            let numbers = all.iter().flat_map(|&n| {
                let some = one.map_or(0..d.len, |p| p..p + 1);
                some.map(move |p| n * d.len + p)
            });
            all = numbers.collect();
        }
        all.into_iter().for_each(f);
    }

    /// The position an index is at, if there is only one that it can be.
    fn position(&self, index: Index, at: &At) -> Option<u32> {
        let of = |a: u8| Some(at[a as usize]).filter(|&p| p != NONE);
        match index {
            Index::At(e) => Some(e),
            Index::Axis(a) => of(a),
            Index::Map(a, m) => Some(self.flat.dims.map(m)[of(a)? as usize]),
            Index::Computed(_) => None,
        }
    }

    /// What an operation can give.
    fn range(&mut self, x: ExprId, at: &At) -> Range {
        self.work += 1;
        let exprs = &self.flat.exprs;
        match exprs.op(x) {
            Op::Const(v) => Range::one(v),
            Op::Clock(Clock::Time) => self.time,
            Op::Clock(c) => Range::one(self.least[c as usize]),
            Op::Position(a) => match at[a as usize] {
                NONE => Range(1.0, f64::from(self.axes[a as usize].len), false),
                p => Range::one(f64::from(p) + 1.0),
            },
            Op::PositionIn(..) => Range(1.0, ANY.1, false),
            Op::Load(v, access) => self.load(v, access, at),
            Op::Nowhere(..) | Op::Array(..) => ANY_OR_NONE,
            Op::Select(..) | Op::Belt(..) => ANY,
            Op::Unary(op, a) => {
                let a = self.range(a, at);
                unary(op, a)
            }
            Op::Binary(op, a, b) => {
                let (a, b) = (self.range(a, at), self.range(b, at));
                binary(op, a, b)
            }
            Op::Ternary(op, a, b, c) => self.ternary(op, [a, b, c], at),
            Op::Lookup(mode, v, access, x) => {
                let mut all = Vec::new();
                for table in self.tables(v, access, at) {
                    let table = &self.flat.tables[table as usize];
                    if mode.unwrap_or(table.mode) == Mode::Extrapolate {
                        return ANY;
                    }
                    self.work += table.y.len() as u64;
                    all.extend_from_slice(&table.y);
                }
                Range::of(all).unless(self.range(x, at).2)
            }
            Op::Reduce(reducer, along, of) => {
                let one = self.range(of, at);
                let n = points(self.axes, along) as f64;
                match reducer {
                    Reducer::Sum => one.times(Range::one(n)),
                    Reducer::Mean | Reducer::Max | Reducer::Min => one,
                    Reducer::Product => one.of_many(points(self.axes, along)),
                    Reducer::Stddev => Range(0.0, ANY.1, one.2),
                }
            }
        }
    }

    fn load(&mut self, v: VarId, access: Access, at: &At) -> Range {
        let is_none = self.is_past_an_end(v, access, at);
        self.element(v, access, at).unless(is_none)
    }

    /// Whether an access can be of an element that there is none of.
    fn is_past_an_end(&mut self, v: VarId, access: Access, at: &At) -> bool {
        let dims = &self.flat.var(v).dims;
        let indexes = self.flat.exprs.indexes(access).iter().zip(dims);
        let indexes: Vec<(Index, u32)> = indexes.map(|(&i, d)| (i, d.len)).collect();
        indexes.into_iter().any(|(index, len)| match index {
            Index::Computed(x) => {
                let Range(least, most, is_none) = self.range(x, at);
                is_none || least < 1.0 || most.floor() > f64::from(len)
            }
            Index::Map(a, m) if at[a as usize] == NONE => self.flat.dims.map(m).contains(&NONE),
            _ => self.position(index, at) == Some(NONE),
        })
    }

    /// What an element that there is can be.
    fn element(&mut self, v: VarId, access: Access, at: &At) -> Range {
        if v == self.moves && self.is_known(v) {
            return self.of[v.0 as usize].side();
        }
        if let Some((_, range)) = self.parts.get(&v) {
            return *range;
        }
        let indexes = self.flat.exprs.indexes(access);
        let is_anywhere = indexes.iter().all(|&i| self.position(i, at).is_none());
        if is_anywhere || !self.is_known(v) {
            return self.of[v.0 as usize];
        }
        let own = self.ready.compiled.program().slots[v.0 as usize].at;
        let mut all: Vec<f64> = Vec::new();
        self.elements(v, access, at, &mut |e| {
            let place = (own + e) as usize;
            all.extend([self.least[place], self.most[place]]);
        });
        self.work += all.len() as u64;
        Range::of(all)
    }

    fn ternary(&mut self, op: Ternary, [a, b, c]: [ExprId; 3], at: &At) -> Range {
        let (a, b, c) = (self.range(a, at), self.range(b, at), self.range(c, at));
        match op {
            Ternary::If | Ternary::Pick => match a.holds() {
                Some(true) => b,
                Some(false) => c,
                None => b.or(c),
            },
            Ternary::SafeDiv => a.times(b.over()).or(c),
            Ternary::Sshape => b.or(c),
            Ternary::Pulse => a.times(Range(0.0, ANY.1, false)),
            Ternary::Ramp => a.times(lasting(binary(Binary::Sub, c, b))),
            Ternary::Step => a.or(Range::one(0.0)),
        }
    }

    /// The tables that an access can be of, as indexes into `Flat::tables`.
    fn tables(&self, v: VarId, access: Access, at: &At) -> Vec<u32> {
        let (first, many) = self.flat.var(v).tables;
        if many == 1 {
            return vec![first];
        }
        let mut all = Vec::new();
        self.elements(v, access, at, &mut |e| {
            all.extend((e < many).then_some(first + e))
        });
        all
    }

    /// Which ways an operation goes as a source goes up.
    fn goes(&mut self, x: ExprId, at: &At, source: Source) -> Goes {
        self.work += 1;
        let exprs = &self.flat.exprs;
        match exprs.op(x) {
            Op::Const(_)
            | Op::Clock(_)
            | Op::Position(_)
            | Op::PositionIn(..)
            | Op::Nowhere(..) => Goes::default(),
            Op::Load(v, access) => {
                if self.is_picked_by(access, at, source) {
                    return EITHER;
                }
                if v != source.0 {
                    return self.parts.get(&v).map_or(Goes::default(), |p| p.0);
                }
                let mut is_it = source.1 == NONE;
                if !is_it {
                    self.elements(v, access, at, &mut |e| is_it |= e == source.1);
                }
                if is_it { UP } else { Goes::default() }
            }
            Op::Unary(op, a) => {
                let goes = self.goes(a, at, source);
                if goes.is_nothing() {
                    return goes;
                }
                match op {
                    Unary::Abs | Unary::Cosh => {
                        let of = self.range(a, at);
                        goes.times(of)
                    }
                    Unary::Not => {
                        let of = self.range(a, at);
                        goes.times(of.negative())
                    }
                    Unary::Arccos => goes.turned(),
                    Unary::Cos | Unary::Sin | Unary::Tan => EITHER,
                    Unary::Arcsin
                    | Unary::Arctan
                    | Unary::Exp
                    | Unary::Int
                    | Unary::Ln
                    | Unary::Log10
                    | Unary::Round
                    | Unary::Sign
                    | Unary::Sinh
                    | Unary::Sqrt
                    | Unary::Tanh
                    | Unary::Trunc => goes,
                }
            }
            Op::Binary(op, a, b) => {
                let goes = (self.goes(a, at, source), self.goes(b, at, source));
                if goes.0.is_nothing() && goes.1.is_nothing() {
                    return Goes::default();
                }
                self.binary(op, (a, goes.0), (b, goes.1), at)
            }
            Op::Ternary(op, a, b, c) => {
                let goes = [a, b, c].map(|x| self.goes(x, at, source));
                if goes.iter().all(|g| g.is_nothing()) {
                    return Goes::default();
                }
                self.choice(op, [a, b, c], goes, at)
            }
            Op::Lookup(_, v, access, x) => {
                if self.is_picked_by(access, at, source) {
                    return EITHER;
                }
                let goes = self.goes(x, at, source);
                if goes.is_nothing() {
                    return goes;
                }
                let mut slope = Goes::default();
                for table in self.tables(v, access, at) {
                    let table = &self.flat.tables[table as usize];
                    self.work += table.y.len() as u64;
                    for pair in table.y.windows(2) {
                        slope = slope.or(Goes {
                            up: pair[1] > pair[0],
                            down: pair[1] < pair[0],
                        });
                    }
                }
                match (slope.up, slope.down) {
                    (false, false) => slope,
                    (true, false) => goes,
                    (false, true) => goes.turned(),
                    (true, true) => EITHER,
                }
            }
            Op::Reduce(reducer, along, of) => {
                let goes = self.goes(of, at, source);
                match reducer {
                    Reducer::Sum | Reducer::Mean | Reducer::Max | Reducer::Min => goes,
                    Reducer::Product if goes.is_nothing() => goes,
                    // Each factor goes by what the others come to.
                    Reducer::Product => {
                        let others = points(self.axes, along).saturating_sub(1);
                        goes.times(self.range(of, at).of_many(others))
                    }
                    Reducer::Stddev => goes.either(),
                }
            }
            Op::Select(_, args) | Op::Array(_, _, args) | Op::Belt(_, _, _, args) => {
                let mut all = Goes::default();
                for &x in exprs.args(args) {
                    all = all.or(self.goes(x, at, source));
                }
                all.either()
            }
        }
    }

    /// Whether an access reads the source to know which element it is of.
    fn is_picked_by(&mut self, access: Access, at: &At, source: Source) -> bool {
        let indexes = self.flat.exprs.indexes(access);
        let picks = |i: &Index| {
            if let Index::Computed(x) = *i {
                Some(x)
            } else {
                None
            }
        };
        let picks: Vec<ExprId> = indexes.iter().filter_map(picks).collect();
        picks
            .into_iter()
            .any(|x| !self.goes(x, at, source).is_nothing())
    }

    fn binary(&mut self, op: Binary, a: (ExprId, Goes), b: (ExprId, Goes), at: &At) -> Goes {
        let ((a, by_a), (b, by_b)) = (a, b);
        let both = by_a.or(by_b);
        match op {
            Binary::Add | Binary::Max | Binary::Min => both,
            Binary::Sub | Binary::Gt | Binary::Ge => by_a.or(by_b.turned()),
            Binary::Lt | Binary::Le => by_a.turned().or(by_b),
            Binary::Mul => {
                let mut all = Goes::default();
                for (goes, other) in [(by_a, b), (by_b, a)] {
                    if !goes.is_nothing() {
                        all = all.or(goes.times(self.range(other, at)));
                    }
                }
                all
            }
            Binary::Div => {
                let under = self.range(b, at);
                let mut all = by_a.times(under);
                if !by_b.is_nothing() {
                    // It does not cross zero, where what is over it turns round.
                    let is_one_side = under.0 >= 0.0 || under.1 <= 0.0;
                    let over = self.range(a, at);
                    all = all.or(if is_one_side {
                        by_b.turned().times(over)
                    } else {
                        EITHER
                    });
                }
                all
            }
            Binary::And | Binary::Or => {
                let (l, r) = (self.range(a, at), self.range(b, at));
                if l.0 >= 0.0 && r.0 >= 0.0 {
                    both
                } else {
                    both.either()
                }
            }
            Binary::Pow => {
                let (base, power) = (self.range(a, at), self.range(b, at));
                let is_odd = |v: f64| v > 0.0 && v % 2.0 == 1.0;
                let is_whole = |v: f64| v.trunc() == v;
                let of_base = match power.known() {
                    _ if by_a.is_nothing() => by_a,
                    // Of what is below zero only a whole power is a number.
                    Some(v) if base.0 >= 0.0 || is_odd(v) || !is_whole(v) => {
                        by_a.times(Range::one(v))
                    }
                    None if base.0 >= 0.0 => by_a.times(power),
                    _ => EITHER,
                };
                let of_power = if by_b.is_nothing() || base.0 >= 1.0 {
                    by_b
                } else if base.0 >= 0.0 && base.1 <= 1.0 {
                    by_b.turned()
                } else {
                    EITHER
                };
                of_base.or(of_power)
            }
            Binary::Quantum if by_b.is_nothing() => by_a,
            Binary::Quantum | Binary::Eq | Binary::Ne | Binary::Mod | Binary::Rem => both.either(),
        }
    }

    fn choice(&mut self, op: Ternary, [a, b, c]: [ExprId; 3], by: [Goes; 3], at: &At) -> Goes {
        let rest = by[1].or(by[2]);
        match op {
            Ternary::If | Ternary::Pick => {
                let condition = self.range(a, at);
                match condition.holds() {
                    Some(true) => return by[1],
                    Some(false) => return by[2],
                    None if by[0].is_nothing() => return rest,
                    None => {}
                }
                // As the condition comes to hold it goes from one to the other,
                // wherever in its range each of them is.
                let (then, otherwise) = (self.range(b, at), self.range(c, at));
                let step = if condition.0 < 0.0 {
                    EITHER
                } else if then.0 >= otherwise.1 {
                    by[0]
                } else if then.1 <= otherwise.0 {
                    by[0].turned()
                } else {
                    EITHER
                };
                rest.or(step)
            }
            Ternary::SafeDiv => {
                let (over, under) = (self.range(a, at), self.range(b, at));
                let of_under = if by[1].is_nothing() {
                    by[1]
                } else if under.0 > 0.0 || under.1 < 0.0 {
                    by[1].turned().times(over)
                } else {
                    EITHER
                };
                by[0].times(under).or(of_under).or(by[2])
            }
            // The height of a step, a pulse or a ramp, which it is a part of from
            // some time on; what says when can move it either way.
            Ternary::Step | Ternary::Pulse => by[0].or(rest.either()),
            Ternary::Ramp => {
                let long = binary(Binary::Sub, self.range(c, at), self.range(b, at));
                by[0].times(lasting(long)).or(rest.either())
            }
            Ternary::Sshape => {
                // Between the two of them it is a part of each.
                let height = binary(Binary::Sub, self.range(c, at), self.range(b, at));
                by[0].times(height).or(rest)
            }
        }
    }
}

/// What a ramp's slope is multiplied by, given how long the ramp is: one that ends
/// before it starts goes the other way.
fn lasting(long: Range) -> Range {
    Range(long.0.min(0.0), ANY.1, long.2)
}

fn unary(op: Unary, a: Range) -> Range {
    let f = |v| arithmetic::unary(op, v);
    if let Some(v) = a.known() {
        return Range::one(f(v));
    }
    match op {
        Unary::Not => match a.holds() {
            Some(holds) => Range::one(f64::from(u8::from(!holds))),
            None => TRUTH,
        },
        Unary::Abs if a.0 >= 0.0 => a,
        Unary::Abs if a.1 <= 0.0 => a.negative(),
        Unary::Abs => Range(0.0, a.1.max(-a.0), a.2),
        Unary::Cosh => Range(1.0, ANY.1, a.2),
        Unary::Cos | Unary::Sin => Range(-1.0, 1.0, a.2),
        Unary::Tan => ANY,
        Unary::Arccos => Range(0.0, PI, a.2 || a.0 < -1.0 || a.1 > 1.0),
        Unary::Arcsin => Range(-PI, PI, a.2 || a.0 < -1.0 || a.1 > 1.0),
        // Below zero these are no numbers.
        Unary::Sqrt | Unary::Ln | Unary::Log10 => {
            Range(a.0.max(0.0), a.1.max(0.0), a.2 || a.0 < 0.0).up(f)
        }
        Unary::Arctan
        | Unary::Exp
        | Unary::Int
        | Unary::Round
        | Unary::Sign
        | Unary::Sinh
        | Unary::Tanh
        | Unary::Trunc => a.up(f),
    }
}

/// What a condition gives, if it is known to hold or known not to.
fn truth(holds: bool, fails: bool) -> Range {
    Range(
        f64::from(u8::from(holds)),
        f64::from(u8::from(!fails)),
        false,
    )
}

fn binary(op: Binary, a: Range, b: Range) -> Range {
    if let (Some(a), Some(b)) = (a.known(), b.known()) {
        return Range::one(arithmetic::binary(op, a, b));
    }
    let is_none = a.2 || b.2;
    match op {
        Binary::Add => Range(a.0 + b.0, a.1 + b.1, is_none).tidy(),
        Binary::Sub => Range(a.0 - b.1, a.1 - b.0, is_none).tidy(),
        Binary::Mul => a.times(b),
        Binary::Div => a.times(b.over()).unless(a.has(0.0) && b.has(0.0)),
        Binary::Max | Binary::Min => {
            let one = match op {
                Binary::Max => Range(a.0.max(b.0), a.1.max(b.1), b.2),
                _ => Range(a.0.min(b.0), a.1.min(b.1), b.2),
            };
            // The second where the first is no number.
            if a.2 { one.or(b) } else { one }
        }
        Binary::Pow if a.0 >= 0.0 => Range(0.0, ANY.1, is_none),
        Binary::Pow | Binary::Mod => ANY_OR_NONE,
        Binary::Quantum | Binary::Rem => ANY.unless(is_none),
        Binary::Lt => truth(!is_none && a.1 < b.0, a.0 >= b.1),
        Binary::Le => truth(!is_none && a.1 <= b.0, a.0 > b.1),
        Binary::Gt => truth(!is_none && a.0 > b.1, a.1 <= b.0),
        Binary::Ge => truth(!is_none && a.0 >= b.1, a.1 < b.0),
        Binary::Eq | Binary::Ne => TRUTH,
        Binary::And | Binary::Or => {
            let (a, b, is_and) = (a.holds(), b.holds(), op == Binary::And);
            let either = |v| a == Some(v) || b == Some(v);
            let both = |v| a == Some(v) && b == Some(v);
            if is_and {
                truth(both(true), either(false))
            } else {
                truth(either(true), both(false))
            }
        }
    }
}

/// The least and the most of some numbers, one more put in: of what is no number
/// once nothing is known.
fn add((least, most): (&mut f64, &mut f64), v: f64) {
    (*least, *most) = if v.is_nan() || least.is_nan() {
        (f64::NAN, f64::NAN)
    } else {
        (least.min(v), most.max(v))
    };
}

/// A run that has gone on from its start, and what each link did in it if that is
/// to say anything: not where it stood still but for rounding.
pub type Seen<'a> = (&'a Run, Option<&'a Scores>);

/// Every link's sign by its equation, as scores by which the loops of the
/// structure can be searched for ([`Edges::signs`](super::edges::Edges)). Of what
/// the equations do not settle it is the one that the link had all through a `run`,
/// if there is one, and if it did nothing there by what every value was in it.
///
/// Every link has a score of one half at each row, so that a longer loop scores
/// less and nothing else tells two apart. A function is one link, however many it
/// has inside, and what does nothing is the last of its ways. A link that no sign
/// is settled of is both: plus at some rows and minus at others, no two such links
/// alike, so that no product of them seems to have one.
pub fn settled(
    ready: &Ready,
    nodes: &[Node],
    history: &History,
    run: Option<Seen>,
) -> Result<Scores, Box<Finding>> {
    let mut goes = by_equations(ready, history)?;
    if let Some((run, scores)) = run {
        let by_values = by_values(ready, run).into_iter().enumerate();
        for (goes, (link, by_values)) in goes.iter_mut().zip(by_values) {
            if !goes.is_settled() {
                let went = scores.map_or(Goes::default(), |s| Goes {
                    up: s.series(link).iter().any(|s| *s > 0.0),
                    down: s.series(link).iter().any(|s| *s < 0.0),
                });
                *goes = if went.is_nothing() { by_values } else { went };
            }
        }
    }
    let mut of = Vec::with_capacity(goes.len() * TRIES);
    for (l, goes) in ready.links.links.iter().zip(goes) {
        let [from, to] = [l.from, l.to].map(|p| nodes[p as usize].hidden);
        let mut size = if to { 1.0 } else { 0.5 };
        if (from || to) && goes.is_nothing() {
            size *= 1e-3;
        }
        if goes.is_settled() {
            let one = if goes.up { size } else { -size };
            of.push(0.0);
            of.extend([one; TRIES - 1]);
        } else {
            of.extend(unsettled(of.len() as u64, size));
        }
    }
    Ok(Scores {
        of,
        rows: TRIES,
        signs: true,
        ..Scores::default()
    })
}

/// What the equations settle of each link.
fn by_equations(ready: &Ready, history: &History) -> Result<Vec<Goes>, Box<Finding>> {
    let mut run = ready.run(history)?;
    run.start()?;
    let (mut least, mut most) = (run.memory().to_vec(), run.memory().to_vec());
    for changes in history.later.chunk_by(|a, b| a.0 == b.0) {
        for &(_, place, value) in changes {
            run.set(ready.number(history, place), value);
        }
        run.to_step(0.0)?;
        let ends = least.iter_mut().zip(&mut most).zip(run.memory());
        ends.for_each(|(ends, &v)| add(ends, v));
    }
    let time = Range(history.specs.start, history.specs.stop, false);
    let constants = ready.compiled.program().row;
    Ok(Walk::new(ready, least, most, constants, time).links())
}

/// What is settled of each link by the values that a run had.
fn by_values(ready: &Ready, run: &Run) -> Vec<Goes> {
    let ends = (0..ready.compiled.program().next).map(|p| {
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        run.series(p).for_each(|v| add((&mut least, &mut most), v));
        (least, most)
    });
    let (least, most): (Vec<f64>, Vec<f64>) = ends.unzip();
    let time = Range(least[0], most[0], false);
    Walk::new(ready, least, most, 0, time).links()
}
