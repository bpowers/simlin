// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The reads of no element that a model makes whatever its run is: `c[Age - 1]`
//! in the equation of the first `Age`. Such a read is not a number, and so is
//! all that comes of it.

use super::{Equation, Flat, Target, point, set_of};
use crate::arithmetic::truthy;
use crate::dims::NONE;
use crate::finding::{Finding, FindingKind};
use crate::ir::{AXES, Access, AxisId, Binary, ExprId, Index, Op, Ternary, Unary, VarId, bits};
use crate::project::Project;

/// A finding for each reference that reads no element, of the first element of
/// its variable whose equation makes it.
pub fn reads_of_none(flat: &Flat, project: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (v, var) in flat.vars.iter().enumerate() {
        for range in [var.equations, var.initial] {
            for e in flat.equations(range) {
                let mut look = Look {
                    flat,
                    at: [None; AXES],
                    found: Vec::new(),
                };
                look.through(e, &mut |element, read, axis| {
                    let whose = VarId(v as u32);
                    let message = message(flat, whose, element, read, axis);
                    out.push(flat.finding(project, whose, FindingKind::PastEnd, None, message));
                });
            }
        }
    }
    out
}

/// That the equation for an element of `v` reads none of `read` along one of
/// its dimensions.
fn message(flat: &Flat, v: VarId, element: u32, read: VarId, axis: usize) -> String {
    let dims = &flat.var(v).dims;
    let names = point(element, dims).into_iter().zip(dims);
    let names: Vec<String> = names
        .map(|(p, d)| flat.dims.element_name(d.dim, p, &flat.names))
        .collect();
    let whose = if names.is_empty() {
        String::new()
    } else {
        format!(" for '{}'", names.join(","))
    };
    let dim = flat.dims.name(flat.var(read).dims[axis].dim);
    // As the equation has it, which is in the same words in each use of its
    // model.
    let read = flat.name(read);
    let inside = &flat.scopes[flat.var(v).scope as usize].prefix;
    format!(
        "the equation{whose} reads '{}' where '{}' has no element, which is not a number",
        read.strip_prefix(&inside[..]).unwrap_or(&read),
        flat.names.str(dim)
    )
}

struct Look<'a> {
    flat: &'a Flat,
    /// Where it is along each axis that something in the equation depends on by
    /// its place.
    at: [Option<u32>; AXES],
    /// The references found, by which of their indexes.
    found: Vec<(ExprId, usize)>,
}

impl Look<'_> {
    /// Calls `tell` for each reference in an equation, once, with the element
    /// whose equation makes it, the variable it reads and along which of that
    /// one's dimensions.
    fn through(&mut self, e: &Equation, tell: &mut dyn FnMut(u32, VarId, usize)) {
        let exprs = &self.flat.exprs;
        let (mut places, mut misses) = (0, false);
        exprs.each(e.x, &mut |x| match exprs.op(x) {
            Op::Position(a) | Op::PositionIn(a, _) => places |= 1 << a,
            Op::Nowhere(..) => misses = true,
            Op::Load(_, access) | Op::Lookup(_, _, access, _) => {
                for index in exprs.indexes(access) {
                    match *index {
                        Index::At(NONE) => misses = true,
                        Index::Map(a, m) if self.flat.dims.map(m).contains(&NONE) => {
                            misses = true;
                            places |= 1 << a;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        });
        if !misses {
            return;
        }
        // Which elements a part is of is by every one of its places.
        if matches!(e.target, Target::Part(_)) {
            places |= set_of(e.outer as usize);
        }
        let along: Vec<AxisId> = bits(places).collect();
        let axes: Vec<_> = along.iter().map(|&a| e.axes[a as usize]).collect();
        let points = axes.iter().map(|a| a.len).product();
        for p in 0..points {
            for (&a, place) in along.iter().zip(point(p, &axes)) {
                self.at[a as usize] = Some(place);
            }
            let outer = e.axes[..e.outer as usize].iter().zip(&self.at);
            let place = outer.fold(0, |n, (d, at)| n * d.len + at.unwrap_or(0));
            let element = self.flat.element(e, place);
            if element != NONE {
                self.walk(e.x, &mut |v, axis| tell(element, v, axis));
            }
        }
    }

    fn walk(&mut self, x: ExprId, tell: &mut dyn FnMut(VarId, usize)) {
        let exprs = &self.flat.exprs;
        match exprs.op(x) {
            Op::Ternary(Ternary::If, condition, then, otherwise) => {
                self.walk(condition, tell);
                let holds = self.holds(condition);
                if holds != Some(false) {
                    self.walk(then, tell);
                }
                if holds != Some(true) {
                    self.walk(otherwise, tell);
                }
                return;
            }
            Op::Nowhere(v, dimension) => self.tell(x, v, dimension as usize, tell),
            Op::Load(v, access) | Op::Lookup(_, v, access, _) => {
                for i in self.misses(access) {
                    self.tell(x, v, i, tell);
                }
            }
            _ => {}
        }
        exprs.parts(x, &mut |x| self.walk(x, tell));
    }

    fn tell(&mut self, x: ExprId, v: VarId, i: usize, tell: &mut dyn FnMut(VarId, usize)) {
        if !self.found.contains(&(x, i)) {
            self.found.push((x, i));
            tell(v, i);
        }
    }

    /// Which indexes are of no element where it is.
    fn misses(&self, access: Access) -> Vec<usize> {
        let is_none = |index: &Index| match *index {
            Index::At(at) => at == NONE,
            Index::Map(a, m) => {
                let at = self.at[a as usize];
                at.is_some_and(|at| self.flat.dims.map(m)[at as usize] == NONE)
            }
            Index::Axis(_) | Index::Computed(_) => false,
        };
        let indexes = self.flat.exprs.indexes(access).iter().enumerate();
        indexes.filter(|i| is_none(i.1)).map(|i| i.0).collect()
    }

    /// Whether a condition holds where it is, if that is so whatever the model
    /// comes to: `A > 1 AND x` does not hold at the first `A`.
    fn holds(&self, x: ExprId) -> Option<bool> {
        match self.flat.exprs.op(x) {
            Op::Unary(Unary::Not, a) => self.holds(a).map(|a| !a),
            Op::Binary(op @ (Binary::And | Binary::Or), a, b) => {
                // The one that decides it by itself.
                let decides = Some(op == Binary::Or);
                let (a, b) = (self.holds(a), self.holds(b));
                if a == decides || b == decides {
                    decides
                } else {
                    a.and(b)
                }
            }
            _ => {
                let at = |a: AxisId| self.at[a as usize];
                let value = self.flat.exprs.value_at(x, &self.flat.dims, &at);
                value.map(truthy)
            }
        }
    }
}
