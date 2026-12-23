// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The order a variable's elements are kept in.
//!
//! An array is kept with its last dimension side by side, as it is written.
//! Where a loop had to be taken apart along one dimension, its equations each
//! work along the others, so that dimension goes first: what they read and
//! write is then side by side, and needs no gathering.

use crate::ir::{ArrayFunction, Axis, AxisId, Index, Op, Renumber, VarId};
use crate::lower::{Flat, Target, point};
use simlin_base::dimensions::NONE;
use simlin_base::names::Map;

/// How one variable is to be kept: its dimensions as they are, and which of
/// them each new one is.
struct Kept {
    old: Vec<Axis>,
    from: Vec<usize>,
}

impl Kept {
    /// The number that element `e` has then.
    fn number(&self, e: u32) -> u32 {
        let at = point(e, &self.old);
        self.from
            .iter()
            .fold(0, |n, &i| n * self.old[i].len + at[i])
    }
}

/// Puts the dimensions given for each variable before its others, wherever it
/// is read or written.
pub fn arrange(flat: &mut Flat, first: Vec<(VarId, Vec<usize>)>) {
    let mut changed: Map<VarId, Kept> = Map::default();
    for (v, dims) in first {
        let var = flat.var(v);
        let from: Vec<usize> = dims
            .iter()
            .copied()
            .chain((0..var.dims.len()).filter(|i| !dims.contains(i)))
            .collect();
        // Tables for each element are in the elements' order too.
        if !from.is_sorted() && var.tables.1 == 0 {
            changed.insert(
                v,
                Kept {
                    old: var.dims.clone(),
                    from,
                },
            );
        }
    }
    // A map by offsets counts along the elements as they are declared.
    for x in 0..flat.exprs.len() as u32 {
        if let Op::Array(ArrayFunction::ElmMap, _, args) = flat.exprs.op(x)
            && let Op::Load(v, _) = flat.exprs.op(flat.exprs.args(args)[0])
        {
            changed.remove(&v);
        }
    }
    // A function of a line has the line last in what it makes.
    for e in &flat.equations {
        if let Op::Array(_, line, _) = flat.exprs.op(e.x)
            && line != 0
        {
            changed.remove(&e.var);
        }
    }
    if changed.is_empty() {
        return;
    }
    for x in 0..flat.exprs.len() as u32 {
        if let Op::Load(v, access) = flat.exprs.op(x)
            && let Some(kept) = changed.get(&v)
        {
            let old = flat.exprs.indexes(access);
            let new: Vec<Index> = kept.from.iter().map(|&i| old[i]).collect();
            flat.exprs.load_from(x, &new);
        }
    }
    for e in 0..flat.equations.len() {
        let Some(kept) = changed.get(&flat.equations[e].var) else {
            continue;
        };
        let number = |e: u32| if e == NONE { NONE } else { kept.number(e) };
        match flat.equations[e].target {
            Target::One(element) => flat.equations[e].target = Target::One(kept.number(element)),
            Target::Part(p) => {
                let part = flat.parts[p as usize].iter().map(|&e| number(e)).collect();
                flat.parts.push(part);
                flat.equations[e].target = Target::Part(flat.parts.len() as u32 - 1);
            }
            Target::All => {
                let mut renumber = Renumber(std::array::from_fn(|a| a as AxisId));
                for (new, &i) in kept.from.iter().enumerate() {
                    renumber.0[i] = new as AxisId;
                    flat.equations[e].axes[new] = kept.old[i];
                }
                flat.equations[e].x = flat.exprs.copy(flat.equations[e].x, &mut renumber);
            }
        }
    }
    for (v, kept) in changed {
        let var = &mut flat.vars[v.0 as usize];
        var.dims = kept.from.iter().map(|&i| kept.old[i]).collect();
        var.declared = kept.from.iter().map(|&i| i as u8).collect();
    }
}
