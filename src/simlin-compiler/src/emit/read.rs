// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Reads of variables: which places in memory a load names, over the axes it is
//! wanted at.

use super::{Emit, strides};
use crate::ir::{AXES, Access, Axis, AxisSet, ExprId, Index, Op, VarId, bits};
use crate::program::{A, Code, NAN_AT, NOWHERE, Slot};
use simlin_base::dimensions::NONE;

/// A base for places that keeps each apart from `NAN_AT`, to be taken off
/// again.
const FAR: u32 = 1 << 30;

impl Emit<'_> {
    /// A read of a variable over some axes, in place if its elements are side
    /// by side in the order they are wanted.
    pub(super) fn load(
        &mut self,
        v: VarId,
        access: Access,
        axes: AxisSet,
        want: Option<u32>,
    ) -> u32 {
        let exprs = &self.flat.exprs;
        if exprs.is_computed(access) {
            return self.fetch(v, access, axes, want);
        }
        let at = self.program.slots[v.0 as usize].at;
        let moves = self
            .moving
            .is_some_and(|(a, _)| exprs.access_axes(access) >> a & 1 == 1);
        if moves {
            return self.load_moving(v, access, axes, want);
        }
        let indexes = exprs.indexes(access);
        if let Some(at) = self.in_place(v, indexes, axes) {
            return at;
        }
        let places = self.places(v, indexes, axes, at);
        self.gather(places, want)
    }

    /// Where a read starts whose elements are side by side in the order they
    /// are wanted, found without going through them.
    fn in_place(&self, v: VarId, indexes: &[Index], axes: AxisSet) -> Option<u32> {
        let dims = &self.flat.var(v).dims;
        let mut at = self.program.slots[v.0 as usize].at;
        let mut stride = 1;
        let mut by = [0; AXES];
        for (i, d) in indexes.iter().zip(dims).rev() {
            match *i {
                Index::At(e) => at += e * stride,
                Index::Axis(a) => by[a as usize] += stride,
                Index::Map(..) | Index::Computed(_) => return None,
            }
            stride *= d.len;
        }
        let wanted = strides(axes, |a| self.axis_len(a));
        bits(axes)
            .all(|a| by[a as usize] == wanted[a as usize] || self.axis_len(a) == 1)
            .then_some(at)
    }

    /// Reads from some places: in place where they are side by side, else to
    /// `want` or a temporary.
    pub(super) fn gather(&mut self, places: Vec<u32>, want: Option<u32>) -> u32 {
        // No place is next to `NAN_AT` that is read for what is there.
        let straight = places[0] != NAN_AT && places.windows(2).all(|w| w[1] == w[0] + 1);
        if straight {
            return places[0];
        }
        let n = places.len() as u32;
        let at = self.program.places.len() as u32;
        self.program.places.extend(places);
        let d = want.unwrap_or_else(|| self.temporary(n));
        self.push(Code::Gather, 0, n, d, 0, at, 0);
        d
    }

    /// Where a variable's elements are as some indexes read them at each point
    /// of `axes`, `base` being its first. A computed index is taken for the
    /// first element's: `fetch` adds the rest.
    fn places(&self, v: VarId, indexes: &[Index], axes: AxisSet, base: u32) -> Vec<u32> {
        let dims = &self.flat.var(v).dims;
        let mut out = Vec::with_capacity(self.size(axes) as usize);
        self.each_point(axes, |point| {
            let add = |at, (i, d): (&Index, &Axis)| {
                let e = match *i {
                    Index::At(e) => e,
                    Index::Axis(a) => point[a as usize],
                    Index::Map(a, m) => self.flat.dims.map(m)[point[a as usize] as usize],
                    Index::Computed(_) => 0,
                };
                (e != NONE).then(|| at * d.len + e)
            };
            out.push(
                indexes
                    .iter()
                    .zip(dims)
                    .try_fold(0, add)
                    .map_or(NAN_AT, |at| base + at),
            );
        });
        out
    }

    /// A read in a loop, by the position it is at along its axis: that says
    /// how far on to read, and the other indexes where from.
    fn load_moving(&mut self, v: VarId, access: Access, axes: AxisSet, want: Option<u32>) -> u32 {
        let (a, _) = self.moving.expect("only in a loop does anything move");
        let indexes = self.flat.exprs.indexes(access);
        let is_along = |i: &Index| matches!(i, Index::Axis(b) | Index::Map(b, _) if *b == a);
        // How far on it is at each, or that there is none.
        let far = |k: u32| {
            let dims = &self.flat.var(v).dims;
            let mut indexes = indexes.iter().zip(dims);
            indexes.try_fold(0, |far, (i, d)| {
                let e = match *i {
                    Index::Map(b, m) if b == a => self.flat.dims.map(m)[k as usize],
                    Index::Axis(b) if b == a => k,
                    _ => 0,
                };
                (e != NONE).then(|| far * d.len + e)
            })
        };
        let by = (0..self.axis_len(a)).map(|k| far(k).unwrap_or(NOWHERE));
        let by = by.collect();
        let rest: Vec<Index> = indexes
            .iter()
            .map(|i| if is_along(i) { Index::At(0) } else { *i })
            .collect();
        let places = self.places(v, &rest, axes, self.program.slots[v.0 as usize].at);
        self.read_moving(places, by, want)
    }

    /// Reads from `places`, each as much further on as `by` has for the position
    /// a loop is at.
    pub(super) fn read_moving(&mut self, places: Vec<u32>, by: Vec<u32>, want: Option<u32>) -> u32 {
        let (_, at) = self.moving.expect("only in a loop does anything move");
        let n = places.len() as u32;
        let straight = places[0] != NAN_AT && places.windows(2).all(|w| w[1] == w[0] + 1);
        let from = self.program.places.len() as u32;
        self.program
            .places
            .extend(&places[..if straight { 1 } else { places.len() }]);
        let c = self.program.places.len() as u32;
        self.program.places.extend(by);
        let d = want.unwrap_or_else(|| self.temporary(n));
        self.push(
            Code::Window,
            if straight { 1 } else { 0 },
            n,
            d,
            at,
            from,
            c,
        );
        d
    }

    /// A read with an index that is worked out as the model runs: first the
    /// place of each element, then what is there.
    fn fetch(&mut self, v: VarId, access: Access, axes: AxisSet, want: Option<u32>) -> u32 {
        let dims = &self.flat.var(v).dims;
        let indexes = self.flat.exprs.indexes(access);
        let n = self.size(axes);
        let at = self.program.slots[v.0 as usize].at;
        // The part of the place that is known, element by element, is a
        // constant to start from.
        let known: Vec<u32> = self.places(v, indexes, axes, FAR);
        let known: Vec<u32> = known
            .into_iter()
            .map(|p| {
                self.constant(if p == NAN_AT {
                    f64::NAN
                } else {
                    f64::from(p - FAR)
                })
            })
            .collect();
        let d = self.temporary(n);
        if known.iter().all(|&p| p == known[0]) {
            self.push(Code::Fill, 0, n, d, known[0], 0, 0);
        } else {
            let places = self.program.places.len() as u32;
            self.program.places.extend(known);
            self.push(Code::Gather, 0, n, d, 0, places, 0);
        }
        let mut stride = 1;
        for (i, dim) in indexes.iter().zip(dims).rev() {
            if let Index::Computed(x) = *i {
                let v = self.value(x, None);
                let (a, lane) = self.operand(v, axes);
                self.push(Code::Place, lane * A, n, d, a, stride, dim.len);
            }
            stride *= dim.len;
        }
        let to = want.unwrap_or(d);
        self.push(Code::Fetch, 0, n, to, d, at, 0);
        to
    }

    /// The table that an access picks at each point of `axes`, or the one there
    /// is.
    pub(super) fn tables(&self, v: VarId, access: Access, axes: AxisSet) -> Vec<u32> {
        let (first, many) = self.flat.var(v).tables;
        let indexes = self.flat.exprs.indexes(access);
        if indexes.is_empty() {
            return vec![first];
        }
        let none = self.program.tables.len() as u32 - 1;
        let table = |p| match p {
            NAN_AT => none,
            _ if many == 1 => first,
            p => p - FAR + first,
        };
        let places = self.places(v, indexes, axes, FAR);
        places.into_iter().map(table).collect()
    }

    /// Where in `places` the numbers of the belts are that an access picks at each
    /// point of `axes`, and their shape.
    pub(super) fn belts(&mut self, v: VarId, access: Access, axes: AxisSet) -> (u32, u32) {
        let first = self.program.slots[v.0 as usize].at - self.program.belts.at;
        let places = self.places(v, self.flat.exprs.indexes(access), axes, FAR);
        let belt = |p| {
            if p == NAN_AT {
                NOWHERE
            } else {
                p - FAR + first
            }
        };
        let at = self.program.places.len() as u32;
        self.program.places.extend(places.into_iter().map(belt));
        (at, self.flat.var(v).tables.0)
    }

    /// What a map by offsets counts from: a list of places, and the variable
    /// they are in. A source that is no element at all is a number that is not
    /// one, and so is what is counted from it.
    pub(super) fn map_bases(&mut self, source: ExprId, axes: AxisSet) -> (u32, Slot) {
        let (bases, slot) = match self.flat.exprs.op(source) {
            Op::Load(v, access) => {
                let slot = self.program.slots[v.0 as usize];
                (
                    self.places(v, self.flat.exprs.indexes(access), axes, slot.at),
                    slot,
                )
            }
            _ => (vec![NAN_AT; self.size(axes) as usize], Slot::default()),
        };
        let at = self.program.places.len() as u32;
        self.program.places.extend(bases);
        (at, slot)
    }
}
