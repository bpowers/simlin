// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Large reductions: a loop along one of the axes they combine, so that what is
//! combined is never there all at once ([`crate::ir::Exprs::along`]).

use super::{Emit, Value, strides};
use crate::ir::{AxisId, AxisSet, Binary, ExprId, Op, Reducer, bits, points};
use crate::machine::nothing;
use crate::program::Code;

/// The most numbers worked out before a loop that could be in it.
const BEFORE: u64 = 1 << 16;

impl Emit<'_> {
    /// A reduction of `x` in a loop along `a`, one of the axes `along` that it
    /// combines.
    pub(super) fn reduce_in_a_loop(
        &mut self,
        reducer: Reducer,
        along: AxisSet,
        x: ExprId,
        a: AxisId,
        axes: AxisSet,
        want: Option<u32>,
    ) -> u32 {
        let all = points(&self.equation.axes, axes | along);
        self.hold(x, a, BEFORE.min(all / 8));
        let n = self.size(axes);
        let d = want.unwrap_or_else(|| self.temporary(n));
        let (first, zero, at) = (
            self.constant(nothing(reducer)),
            self.constant(0.0),
            self.temporary(1),
        );
        self.push(Code::Fill, 0, n, d, first, 0, 0);
        self.push(Code::Fill, 0, 1, at, zero, 0, 0);
        let start = self.out.len();
        self.moving = Some((a, at));
        let rest = along & !(1 << a);
        let v = self.value(x, None);
        let v = self.over_rows(v, axes, rest);
        self.push(Code::Fold(reducer), 0, n, d, v, 0, self.size(rest));
        self.moving = None;
        // Back over all of the loop, this instruction too.
        let back = (self.out.len() - start + 1) as u32;
        self.push(Code::Again, 0, 1, at, 0, back, self.axis_len(a));
        if reducer == Reducer::Mean {
            let count = self.constant(points(&self.equation.axes, along) as f64);
            self.push(Code::ArrayValue(Binary::Div), 0, n, d, d, count, 0);
        }
        d
    }

    /// Works out what a loop along `a` need not: what stays as it is in the
    /// loop, and what is no more than `small`.
    fn hold(&mut self, x: ExprId, a: AxisId, small: u64) {
        if self.found(x).is_some() {
            return;
        }
        let exprs = &self.flat.exprs;
        let axes = exprs.axes(x);
        match exprs.op(x) {
            Op::Const(_) | Op::Clock(_) | Op::Nowhere(..) => {}
            Op::Load(_, access) if !exprs.is_computed(access) => {}
            op if axes >> a & 1 == 0
                || points(&self.equation.axes, axes) <= small
                || matches!(op, Op::Position(_) | Op::PositionIn(..)) =>
            {
                let v = self.value(x, None);
                self.held.insert(x, v);
            }
            _ => exprs.parts(x, &mut |x| self.hold(x, a, small)),
        }
    }

    /// The part over `axes` of an array that has the axis a loop is going along
    /// too.
    pub(super) fn window(&mut self, v: Value, axes: AxisSet) -> u32 {
        let (a, _) = self
            .moving
            .expect("only in a loop is there less of a value than all");
        let by = strides(v.axes, |a| self.axis_len(a));
        let mut places = Vec::with_capacity(self.size(axes) as usize);
        self.each_point(axes, |point| {
            places.push(
                v.at + bits(axes)
                    .map(|a| point[a as usize] * by[a as usize])
                    .sum::<u32>(),
            );
        });
        self.read_moving(
            places,
            (0..self.axis_len(a)).map(|k| k * by[a as usize]).collect(),
            None,
        )
    }
}
