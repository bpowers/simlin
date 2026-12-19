// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The reads of no element that a model makes whatever its run is: `c[Age - 1]`
//! in the equation of the first `Age`. Such a read is not a number, and so is
//! all that comes of it.

use super::{Equation, Flat, point};
use crate::arithmetic::truthy;
use crate::dims::{MapId, NONE};
use crate::finding::{Finding, FindingKind};
use crate::ir::{AXES, AxisId, Binary, ExprId, Index, Op, Ternary, Unary, VarId, bits};
use crate::project::Project;

/// The most positions a reference is looked at in: a hundredth of a second of
/// them. Of one that has to be looked at in more there is no word.
const MOST: usize = 1 << 18;

/// A condition around a reference, and whether it must hold for that to be read.
type Guard = (ExprId, bool);

/// A finding for each reference that reads no element, of the first element of
/// its variable whose equation makes it.
pub fn reads_of_none(flat: &Flat, project: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (v, var) in flat.vars.iter().enumerate() {
        let whose = VarId(v as u32);
        for range in [var.equations, var.initial] {
            for e in flat.equations(range) {
                let mut told: Vec<(ExprId, usize)> = Vec::new();
                let mut look = |miss: Miss, guards: &[Guard]| {
                    let which = (miss.x, miss.dimension);
                    if told.contains(&which) {
                        return;
                    }
                    if let Some(element) = first(flat, e, &miss, guards) {
                        told.push(which);
                        let message = message(flat, whose, element, miss.read, miss.dimension);
                        out.push(flat.finding(project, whose, FindingKind::PastEnd, None, message));
                    }
                };
                misses(flat, e.x, &mut Vec::new(), &mut look);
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

/// A reference that reads no element along one of its variable's dimensions: at
/// some positions along an axis, or wherever it is.
struct Miss {
    x: ExprId,
    read: VarId,
    dimension: usize,
    at: Option<(AxisId, MapId)>,
}

/// Calls `look` for each reference in an expression that can miss, with the
/// conditions around it.
fn misses(flat: &Flat, x: ExprId, guards: &mut Vec<Guard>, look: &mut dyn FnMut(Miss, &[Guard])) {
    let exprs = &flat.exprs;
    match exprs.op(x) {
        Op::Ternary(Ternary::If, condition, then, otherwise) => {
            misses(flat, condition, guards, look);
            for (arm, must) in [(then, true), (otherwise, false)] {
                guards.push((condition, must));
                misses(flat, arm, guards, look);
                guards.pop();
            }
            return;
        }
        Op::Nowhere(read, dimension) => {
            let dimension = dimension as usize;
            let miss = Miss {
                x,
                read,
                dimension,
                at: None,
            };
            look(miss, guards);
        }
        Op::Load(read, access) | Op::Lookup(_, read, access, _) => {
            for (dimension, index) in exprs.indexes(access).iter().enumerate() {
                let at = match *index {
                    Index::At(NONE) => None,
                    Index::Map(a, m) if flat.dims.map(m).contains(&NONE) => Some((a, m)),
                    _ => continue,
                };
                let miss = Miss {
                    x,
                    read,
                    dimension,
                    at,
                };
                look(miss, guards);
            }
        }
        _ => {}
    }
    exprs.parts(x, &mut |x| misses(flat, x, guards, look));
}

/// The first element whose equation makes a read of none: at a position where
/// it misses, among those of the axes that the conditions around it go by.
fn first(flat: &Flat, e: &Equation, miss: &Miss, guards: &[Guard]) -> Option<u32> {
    let mut axes = miss.at.map_or(0, |(a, _)| 1 << a);
    for (condition, _) in guards {
        flat.exprs.each(*condition, &mut |x| {
            if let Op::Position(a) | Op::PositionIn(a, _) = flat.exprs.op(x) {
                axes |= 1 << a;
            }
        });
    }
    let positions = |a: AxisId| -> Vec<u32> {
        let all = 0..e.axes[a as usize].len;
        match miss.at {
            Some((b, m)) if a == b => {
                let map = flat.dims.map(m);
                all.filter(|&p| map[p as usize] == NONE).collect()
            }
            _ => all.take(MOST).collect(),
        }
    };
    let along: Vec<(AxisId, Vec<u32>)> = bits(axes).map(|a| (a, positions(a))).collect();
    let mut at = [None; AXES];
    let mut nth = vec![0; along.len()];
    for _ in 0..MOST {
        for ((a, positions), &n) in along.iter().zip(&nth) {
            at[*a as usize] = Some(positions[n]);
        }
        let is_ruled_out = |&(x, must): &Guard| holds(flat, &at, x) == Some(!must);
        if !guards.iter().any(is_ruled_out) {
            let outer = e.axes[..e.outer as usize].iter().zip(&at);
            let point = outer.fold(0, |n, (d, at)| n * d.len + at.unwrap_or(0));
            // An equation is for one element or for all until they are put in
            // order, so every point of it is an element's.
            return Some(flat.element(e, point));
        }
        // On along the last that has more, and those after it from the start.
        let more = (0..along.len()).rfind(|&k| nth[k] + 1 < along[k].1.len())?;
        nth[more] += 1;
        nth[more + 1..].fill(0);
    }
    None
}

/// Whether a condition holds at some positions, if that is so whatever the model
/// comes to: `A > 1 AND x` does not hold at the first `A`.
fn holds(flat: &Flat, at: &[Option<u32>; AXES], x: ExprId) -> Option<bool> {
    match flat.exprs.op(x) {
        Op::Unary(Unary::Not, a) => holds(flat, at, a).map(|a| !a),
        Op::Binary(op @ (Binary::And | Binary::Or), a, b) => {
            // The one that decides it by itself.
            let decides = Some(op == Binary::Or);
            let (a, b) = (holds(flat, at, a), holds(flat, at, b));
            if a == decides || b == decides {
                decides
            } else {
                a.and(b)
            }
        }
        _ => {
            let at = |a: AxisId| at[a as usize];
            flat.exprs.value_at(x, &flat.dims, &at).map(truthy)
        }
    }
}
