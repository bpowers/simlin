// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Lookup tables as generated code reads them.
//!
//! The tables of one data set have their points at the same x's. Those are one
//! grid, and at each of its points the values and slopes of all its tables are
//! side by side, so that one search serves them all.

use crate::program::{Code, Instruction, Program};
use crate::table::{Mode, Table};
use simlin_base::names::Map;

/// Where a table is among the numbers that generated code reads.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Curve {
    /// Where its grid's x's start, and how many there are.
    pub grid: u32,
    pub len: u32,
    /// Where its value at the first of them is, its slope after it.
    pub at: u32,
    /// How far it is from one point to the next.
    pub stride: u32,
}

#[derive(Default)]
pub struct Curves {
    by_table: Map<u32, Curve>,
    pub numbers: Vec<f64>,
}

impl Curves {
    /// The tables that some instructions read between their points.
    pub fn new(program: &Program, code: &[&[Instruction]]) -> Curves {
        let mut wanted: Vec<u32> = Vec::new();
        for i in code.iter().copied().flatten() {
            if let Code::Lookup(None | Some(Mode::Interpolate)) = i.code {
                let many = if i.lanes & crate::program::B != 0 {
                    i.n
                } else {
                    1
                };
                wanted.extend(&program.places[i.b as usize..][..many as usize]);
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        let table = |t: u32| &program.tables[t as usize];
        // Grids are told apart mostly by how many points they have and the last.
        let mut grids: Vec<Vec<u32>> = Vec::new();
        let mut index: Map<(usize, u64), Vec<usize>> = Map::default();
        for t in wanted {
            let Some(last) = table(t).x.last() else {
                continue;
            };
            let like = index.entry((table(t).x.len(), last.to_bits())).or_default();
            let is_it = |g: &&usize| table(grids[**g][0]).x == table(t).x;
            match like.iter().find(is_it) {
                Some(&g) => grids[g].push(t),
                None => {
                    like.push(grids.len());
                    grids.push(vec![t]);
                }
            }
        }
        let mut curves = Curves::default();
        for tables in grids {
            let grid = curves.numbers.len() as u32;
            let x = &table(tables[0]).x;
            curves.numbers.extend(x);
            let len = x.len() as u32;
            for (&t, k) in tables.iter().zip(0..) {
                let curve = Curve {
                    grid,
                    len,
                    at: grid + len + 2 * k,
                    stride: 2 * tables.len() as u32,
                };
                curves.by_table.insert(t, curve);
            }
            for i in 0..x.len() {
                let row = tables.iter().map(|&t| table(t));
                let row = row.flat_map(|t| [t.y[i], slope(t, i)]);
                curves.numbers.extend(row);
            }
        }
        curves
    }

    pub fn of(&self, table: u32) -> Option<Curve> {
        self.by_table.get(&table).copied()
    }
}

/// How fast a table rises from a point to the next, 0 where no value is between
/// them.
fn slope(t: &Table, i: usize) -> f64 {
    if i + 1 < t.x.len() && t.x[i + 1] > t.x[i] {
        t.slope(i)
    } else {
        0.0
    }
}
