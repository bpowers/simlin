// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Equations for elements of one variable that are alike, as one: an array
//! operation over the elements for each operation in them.

use super::Emit;
use crate::ir::{Access, Binary, ExprId, Index, Op, Ternary, Unary};
use crate::lower::Target;
use crate::program::{A, B, C, Code};

impl Emit<'_> {
    /// How many equations from the first can be worked out together: each is
    /// for one element of its variable, they are in one form, and none reads
    /// what another gives.
    ///
    /// All of a list are looked at, and none stands for the rest.
    /// `price[2026] = price[2025] * growth` is in the form of
    /// `price[2025] = start * growth`, and waits for it.
    pub(super) fn alike(&self, list: &[u32]) -> usize {
        let first = &self.flat.equations[list[0] as usize];
        let fits = |i: &&u32| {
            let e = &self.flat.equations[**i as usize];
            e.var == first.var
                && matches!(e.target, Target::One(_))
                && self.is_plain(e.x)
                && self.has_form_of(first.x, e.x)
                && !self.reads_slot(e.x, first.var.0)
        };
        list.iter().take_while(fits).count().max(1)
    }

    /// Whether an expression reads anything in a variable's place, be it by the
    /// name of another that is an alias of it.
    fn reads_slot(&self, x: ExprId, v: u32) -> bool {
        let slot = self.program.slots[v as usize];
        self.flat.exprs.any(x, &mut |x| {
            // A plain one reads a belt by no other operation.
            let Op::Load(w, _) = self.flat.exprs.op(x) else {
                return false;
            };
            let other = self.program.slots[w.0 as usize];
            other.at < slot.at + slot.len && slot.at < other.at + other.len
        })
    }

    /// Whether an expression is only arithmetic and reads of single elements.
    fn is_plain(&self, x: ExprId) -> bool {
        let exprs = &self.flat.exprs;
        let fixed = |a: Access| exprs.indexes(a).iter().all(|i| matches!(i, Index::At(_)));
        !exprs.any(x, &mut |x| match exprs.op(x) {
            Op::Const(_)
            | Op::Nowhere(..)
            | Op::Clock(_)
            | Op::Unary(..)
            | Op::Binary(..)
            | Op::Ternary(..) => false,
            Op::Load(_, a) | Op::Lookup(_, _, a, _) => !fixed(a),
            Op::Position(_)
            | Op::PositionIn(..)
            | Op::Reduce(..)
            | Op::Select(..)
            | Op::Array(..)
            | Op::Belt(..) => true,
        })
    }

    /// Whether two plain expressions are the same but for the elements they
    /// read and the numbers in them.
    fn has_form_of(&self, x: ExprId, y: ExprId) -> bool {
        let same = |x, y| self.has_form_of(x, y);
        match (self.flat.exprs.op(x), self.flat.exprs.op(y)) {
            (Op::Const(_), Op::Const(_))
            | (Op::Nowhere(..), Op::Nowhere(..))
            | (Op::Load(..), Op::Load(..)) => true,
            (Op::Clock(a), Op::Clock(b)) => a == b,
            (Op::Unary(p, a), Op::Unary(q, b)) => p == q && same(a, b),
            (Op::Binary(p, a, b), Op::Binary(q, c, d)) => p == q && same(a, c) && same(b, d),
            (Op::Ternary(p, a, b, c), Op::Ternary(q, d, e, f)) => {
                p == q && same(a, d) && same(b, e) && same(c, f)
            }
            (Op::Lookup(m, _, _, a), Op::Lookup(n, _, _, b)) => m == n && same(a, b),
            _ => false,
        }
    }

    /// Works out equations that are alike.
    pub(super) fn together(&mut self, list: &[u32]) {
        let xs: Vec<ExprId> = list
            .iter()
            .map(|&i| self.flat.equations[i as usize].x)
            .collect();
        for &x in &xs {
            self.keep(x, false);
        }
        self.top = self.temporaries;
        let base = self.program.slots[self.equation.var.0 as usize].at;
        let elements: Vec<u32> = list
            .iter()
            .map(|&i| self.flat.element(&self.flat.equations[i as usize], 0))
            .collect();
        let straight = elements.windows(2).all(|w| w[1] == w[0] + 1);
        let d = if straight {
            base + elements[0]
        } else {
            self.temporary(xs.len() as u32)
        };
        self.lanes_to(&xs, d);
        if !straight {
            self.scatter(d, base, &elements);
        }
    }

    fn lanes_to(&mut self, xs: &[ExprId], d: u32) {
        let (v, lane) = self.lanes(xs, Some(d));
        if v != d {
            self.push(
                if lane == 1 { Code::Copy } else { Code::Fill },
                A,
                xs.len() as u32,
                d,
                v,
                0,
                0,
            );
        }
    }

    /// The same operation of several expressions of one form, to `want` if
    /// given and it has to go anywhere: its place, and 1 if it differs among
    /// them or 0 if one value is that of all.
    fn lanes(&mut self, xs: &[ExprId], want: Option<u32>) -> (u32, u8) {
        let n = xs.len() as u32;
        let exprs = &self.flat.exprs;
        let one = self.values.of[xs[0] as usize];
        let one_value = one != 0 && xs.iter().all(|&x| self.values.of[x as usize] == one);
        if one_value || matches!(exprs.op(xs[0]), Op::Clock(_)) {
            return (self.value(xs[0], None).at, 0);
        }
        let own = |e: &mut Self| want.unwrap_or_else(|| e.temporary(n));
        let part = |i: usize| -> Vec<ExprId> {
            let of = |x: &ExprId| match exprs.op(*x) {
                Op::Unary(_, a) | Op::Lookup(_, _, _, a) => a,
                Op::Binary(_, a, b) => [a, b][i],
                Op::Ternary(_, a, b, c) => [a, b, c][i],
                _ => unreachable!("only what is made of parts is asked for them"),
            };
            xs.iter().map(of).collect()
        };
        match exprs.op(xs[0]) {
            Op::Const(_) | Op::Nowhere(..) | Op::Load(..) => {
                let places: Vec<u32> = xs.iter().map(|&x| self.value(x, None).at).collect();
                (self.gather(places, want), 1)
            }
            Op::Unary(op, _) => {
                let (a, lane) = self.lanes(&part(0), None);
                // What is one value for all of them stays one.
                let (n, d) = if lane == 1 {
                    (n, own(self))
                } else {
                    (1, self.temporary(1))
                };
                self.push(Code::Unary(op), A, n, d, a, 0, 0);
                (d, lane)
            }
            Op::Binary(op, ..) => {
                let ((a, la), (b, lb)) = (self.lanes(&part(0), None), self.lanes(&part(1), None));
                let (n, d) = if la | lb == 1 {
                    (n, own(self))
                } else {
                    (1, self.temporary(1))
                };
                self.push(binary_code(op, la, lb), 0, n, d, a, b, 0);
                (d, la | lb)
            }
            Op::Ternary(op, ..) => {
                let conditions = part(0);
                let exact = conditions.iter().all(|&x| self.is_truth(x));
                let (a, la) = self.lanes(&conditions, None);
                if op == Ternary::If && la == 0 && self.cost(xs[0]) > 2 {
                    let d = own(self);
                    self.branch(
                        (a, exact),
                        |e| e.lanes_to(&part(1), d),
                        |e| e.lanes_to(&part(2), d),
                    );
                    return (d, 1);
                }
                let ((b, lb), (c, lc)) = (self.lanes(&part(1), None), self.lanes(&part(2), None));
                let d = own(self);
                let op = if op == Ternary::If && exact {
                    Ternary::Pick
                } else {
                    op
                };
                self.push(
                    Code::Ternary(op),
                    (la * A) | (lb * B) | (lc * C),
                    n,
                    d,
                    a,
                    b,
                    c,
                );
                (d, 1)
            }
            Op::Lookup(mode, ..) => {
                let (a, lane) = self.lanes(&part(0), None);
                let tables = xs.iter().map(|&x| {
                    let Op::Lookup(_, v, access, _) = exprs.op(x) else {
                        unreachable!("they are of one form")
                    };
                    self.tables(v, access, 0)[0]
                });
                let tables: Vec<u32> = tables.collect();
                let d = own(self);
                self.look_up(mode, n, d, (a, lane), tables);
                (d, 1)
            }
            _ => unreachable!("a plain expression has no other"),
        }
    }

    /// One arm or the other, as a condition is true: its place, and whether it
    /// is known to be 0 or 1.
    pub(super) fn branch(
        &mut self,
        (condition, exact): (u32, bool),
        then: impl FnOnce(&mut Self),
        otherwise: impl FnOnce(&mut Self),
    ) {
        let skip = self.out.len();
        self.push(
            if exact { Code::SkipZero } else { Code::Skip },
            0,
            1,
            0,
            condition,
            0,
            0,
        );
        then(self);
        let jump = self.out.len();
        self.push(Code::Jump, 0, 1, 0, 0, 0, 0);
        self.out[skip].d = self.out.len() as u32;
        otherwise(self);
        self.out[jump].d = self.out.len() as u32;
    }

    /// Whether an expression is always 0 or 1, so that no other number has to
    /// be told from them.
    pub(super) fn is_truth(&self, x: ExprId) -> bool {
        match self.flat.exprs.op(x) {
            Op::Const(v) => v == 0.0 || v == 1.0,
            Op::Binary(op, ..) => {
                use Binary::{And, Eq, Ge, Gt, Le, Lt, Ne, Or};
                matches!(op, Lt | Le | Gt | Ge | Eq | Ne | And | Or)
            }
            Op::Unary(op, _) => op == Unary::Not,
            _ => false,
        }
    }
}

/// The instruction for two operands, by which of them are arrays.
pub(super) fn binary_code(op: Binary, a: u8, b: u8) -> Code {
    match (a, b) {
        (1, 0) => Code::ArrayValue(op),
        (0, 1) => Code::ValueArray(op),
        _ => Code::ArrayArray(op),
    }
}
