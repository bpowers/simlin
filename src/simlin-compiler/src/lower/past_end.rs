// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The reads of no element that a model makes whatever its run is: `c[Age - 1]`
//! in the equation of the first `Age`. Such a read is not a number, and so is
//! all that comes of it. So is a lookup in a table that has no points, where each
//! element has its own.

use super::notes::element_names;
use super::{Equation, Flat, Var, point, set_of};
use crate::arithmetic::truthy;
use crate::finding::{Finding, FindingKind, Misread, Place};
use crate::ir::{
    AXES, Access, Axis, AxisId, Binary, ExprId, Index, Op, Ternary, Unary, VarId, bits,
};
use crate::project::Project;
use simlin_base::dimensions::{MapId, NONE};
use simlin_base::names::Map;

/// The most positions a reference is looked at in: a hundredth of a second of
/// them. Of one that has to be looked at in more there is no word.
const MOST: usize = 1 << 18;

/// A condition around a reference, and whether it must hold for that to be read.
type Guard = (ExprId, bool);

/// A finding for each reference that reads nothing and each element of its
/// variable whose equation makes it.
pub fn reads_of_none(flat: &Flat, project: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (v, var) in flat.vars.iter().enumerate() {
        let whose = VarId(v as u32);
        for range in [var.equations, var.initial] {
            for e in flat.equations(range) {
                let of = flat.var(e.text.map_or(whose, |text| text.var));
                let more = &var.dims[both(var, of).len()..];
                let each_is: u32 = more.iter().map(|d| d.len).product();
                let mut told: Vec<(ExprId, Missing)> = Vec::new();
                let mut look = |miss: Miss, guards: &[Guard]| {
                    let which = (miss.x, miss.missing);
                    // Of a table that is picked as the model runs nobody knows that
                    // it will be.
                    let is_picked = matches!(miss.missing, Missing::Points(_)) && miss.x == e.x;
                    if told.contains(&which) || is_picked && !more.is_empty() {
                        return;
                    }
                    let mut elements: Map<u32, ()> = Map::default();
                    each(flat, e, &miss, guards, &mut |element, before| {
                        let element = element / each_is;
                        if elements.insert(element, ()).is_none() {
                            out.push(said(flat, project, (whose, e), element, &miss, before));
                        }
                    });
                    if !elements.is_empty() {
                        told.push(which);
                    }
                };
                misses(flat, e.x, &mut Vec::new(), &mut look);
            }
        }
    }
    out
}

/// The dimensions of a variable that are those of the one whose text it is of. What
/// was made on the way can be over more, which nobody has names for.
fn both<'a>(var: &Var, of: &'a Var) -> &'a [Axis] {
    let same = var.dims.iter().zip(&of.dims).take_while(|(a, b)| a == b);
    &of.dims[..same.count()]
}

/// What is said of the equation for an element of a variable that reads
/// nothing, `before` being whether what it reads is before the first element or
/// past the last, if that is known.
fn said(
    flat: &Flat,
    project: &Project,
    (v, e): (VarId, &Equation),
    element: u32,
    miss: &Miss,
    before: Option<bool>,
) -> Finding {
    // Of the variable whose text it is in, which may not be the one that takes
    // the value.
    let whose = e.text.map_or(v, |text| text.var);
    let (var, of) = (flat.var(v), flat.var(whose));
    let outer = flat.scopes[var.scope as usize].outer.len();
    let dims = both(var, of);
    let names = element_names(&flat.dims, &flat.names, element, dims);
    let element = names.join(",");
    let (own, is_own) = if v == whose {
        let own = names.get(outer..).unwrap_or_default();
        (own.join(","), var.dims.len() > outer)
    } else {
        (
            element.clone(),
            !of.dims.is_empty() && dims.len() == of.dims.len(),
        )
    };
    let the_equation = if element.is_empty() {
        "the equation".to_string()
    } else {
        format!("the equation for '{element}'")
    };
    // As the equation has it, which is in the same words in each use of its
    // model.
    let read = flat.name(flat.of_belt(miss.read));
    let inside = &flat.scopes[of.scope as usize].prefix;
    let read = read.strip_prefix(&inside[..]).unwrap_or(&read);
    let (kind, message, misread) = match miss.missing {
        Missing::Points(_) => {
            let message = format!(
                "{the_equation} looks something up in '{read}', which has no points there: that is not a number"
            );
            (FindingKind::NoPoints, message, None)
        }
        Missing::Element(along, _) => {
            let dim = flat.dims.name(flat.var(miss.read).dims[along].dim);
            let dimension = flat.names.str(dim).to_string();
            let place = match before {
                Some(true) => format!("before the first element of '{dimension}'"),
                Some(false) => format!("past the last element of '{dimension}'"),
                None => format!("where '{dimension}' has no element"),
            };
            let misread = before.map(|before_first| Misread::PastEnd {
                dimension,
                before_first,
            });
            let message = format!("{the_equation} reads '{read}' {place}, which is not a number");
            (FindingKind::PastEnd, message, misread)
        }
    };
    let place = e.text.map(|text| Place {
        clause: text.clause as usize,
        initial: text.initial,
        span: flat.exprs.span(miss.x),
    });
    Finding {
        element: is_own.then_some(own),
        misread,
        ..flat.finding(project, whose, kind, place, message)
    }
}

/// A reference that reads nothing, at some elements or at all.
struct Miss {
    x: ExprId,
    read: VarId,
    missing: Missing,
    /// Whether it is before the first element or past the last, where that is
    /// the same wherever it is and is known.
    before: Option<bool>,
}

/// What there is none of.
#[derive(Clone, Copy, PartialEq)]
enum Missing {
    /// An element along one of the variable's dimensions: at some positions
    /// along an axis, or wherever it is.
    Element(usize, Option<(AxisId, MapId)>),
    /// Points in the tables of some of its elements.
    Points(Access),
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
        Op::Nowhere(read, dimension, before) => {
            let miss = Miss {
                x,
                read,
                missing: Missing::Element(dimension as usize, None),
                before,
            };
            look(miss, guards);
        }
        op @ (Op::Load(read, access)
        | Op::Lookup(_, read, access, _)
        | Op::Belt(_, read, access, _)) => {
            for (dimension, index) in exprs.indexes(access).iter().enumerate() {
                let at = match *index {
                    Index::At(NONE) => None,
                    Index::Map(a, m) if flat.dims.map(m).contains(&NONE) => Some((a, m)),
                    _ => continue,
                };
                let miss = Miss {
                    x,
                    read,
                    missing: Missing::Element(dimension, at),
                    before: exprs.is_before(access, dimension),
                };
                look(miss, guards);
            }
            // One table for all has points, or this is refused.
            let (from, many) = flat.var(read).tables;
            let mut own = flat.tables.iter().skip(from as usize).take(many as usize);
            if matches!(op, Op::Lookup(..)) && many > 1 && own.any(|t| t.x.is_empty()) {
                let miss = Miss {
                    x,
                    read,
                    missing: Missing::Points(access),
                    before: None,
                };
                look(miss, guards);
            }
        }
        _ => {}
    }
    exprs.parts(x, &mut |x| misses(flat, x, guards, look));
}

/// Calls `f` for each element whose equation makes a read of none, and whether it
/// is before the first element there: at the positions where it misses, among
/// those of the axes that the conditions around it go by.
fn each(
    flat: &Flat,
    e: &Equation,
    miss: &Miss,
    guards: &[Guard],
    f: &mut dyn FnMut(u32, Option<bool>),
) {
    let (at, tables) = match miss.missing {
        Missing::Element(_, at) => (at, None),
        Missing::Points(access) => (None, Some(access)),
    };
    let mut axes = at.map_or(0, |(a, _)| 1 << a);
    axes |= tables.map_or(0, |access| flat.exprs.access_axes(access));
    for (condition, _) in guards {
        flat.exprs.each(*condition, &mut |x| {
            if let Op::Position(a) | Op::PositionIn(a, _) = flat.exprs.op(x) {
                axes |= 1 << a;
            }
        });
    }
    let positions = |a: AxisId| -> Vec<u32> {
        let all = 0..e.axes[a as usize].len;
        match at {
            Some((b, m)) if a == b => {
                let map = flat.dims.map(m);
                all.filter(|&p| map[p as usize] == NONE).collect()
            }
            _ => all.take(MOST).collect(),
        }
    };
    let along: Vec<(AxisId, Vec<u32>)> = bits(axes).map(|a| (a, positions(a))).collect();
    // The equation's own axes that it does not depend on: it is so at each.
    let outer = &e.axes[..e.outer as usize];
    let rest: Vec<AxisId> = bits(set_of(outer.len()) & !axes).collect();
    let others: Vec<Axis> = rest.iter().map(|&a| outer[a as usize]).collect();
    let points = others.iter().map(|d| d.len as usize).product::<usize>();
    let mut at = [None; AXES];
    let mut nth = vec![0; along.len()];
    for _ in 0..MOST {
        for ((a, positions), &n) in along.iter().zip(&nth) {
            at[*a as usize] = Some(positions[n]);
        }
        let is_ruled_out = |&(x, must): &Guard| holds(flat, &at, x) == Some(!must);
        let has_points = tables.is_some_and(|access| has_points(flat, miss.read, access, &at));
        if !has_points && !guards.iter().any(is_ruled_out) {
            let before = match miss.missing {
                Missing::Element(_, Some((a, m))) => {
                    at[a as usize].and_then(|p| flat.dims.is_before(m, p))
                }
                _ => miss.before,
            };
            for k in 0..points.min(MOST) {
                for (&a, p) in rest.iter().zip(point(k as u32, &others)) {
                    at[a as usize] = Some(p);
                }
                let on = outer.iter().zip(&at);
                let point = on.fold(0, |n, (d, at)| n * d.len + at.unwrap_or(0));
                // An equation is for one element or for all until they are put
                // in order, so every point of it is an element's.
                f(flat.element(e, point), before);
            }
        }
        // On along the last that has more, and those after it from the start.
        let Some(more) = (0..along.len()).rfind(|&k| nth[k] + 1 < along[k].1.len()) else {
            return;
        };
        nth[more] += 1;
        nth[more + 1..].fill(0);
    }
}

/// Whether the table that an access picks at some positions has points. One of
/// no element is said to be that.
fn has_points(flat: &Flat, v: VarId, access: Access, at: &[Option<u32>; AXES]) -> bool {
    let var = flat.var(v);
    let mut indexes = flat.exprs.indexes(access).iter().zip(&var.dims);
    let element = indexes.try_fold(0, |n, (index, d)| {
        let position = match *index {
            Index::At(p) => p,
            Index::Axis(a) => at[a as usize]?,
            Index::Map(a, m) => flat.dims.map(m)[at[a as usize]? as usize],
            Index::Computed(_) => return None,
        };
        (position != NONE).then(|| n * d.len + position)
    });
    element.is_none_or(|e| !flat.tables[(var.tables.0 + e) as usize].x.is_empty())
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
