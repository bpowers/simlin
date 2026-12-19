// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The strongest loops at each row, for where there are too many to see all.
//!
//! What a search meets first is no fair part of what there is, and the loop that
//! leads can be the last. So the links are followed at one row at a time, from
//! one node, by how strong they are there: for each number of steps, the
//! strongest way found to each node that passes none twice, and from there back.
//! A way is made longer from the strongest one alone, so a loop that is stronger
//! still can be missed, which nothing short of seeing all would find.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use super::edges::{Budget, Edges};
use crate::dims::NONE;

/// About how much work it may be to look at one row from one node.
const UNIT: usize = 4_000_000;

pub struct Strong {
    /// Edges by the node they leave.
    out: Vec<Vec<u32>>,
    /// The nodes to begin at, the one with the most ways through it first.
    nodes: Vec<u32>,
    /// The rows to look at, far apart first, so that wherever it stops it has
    /// looked at all of the run.
    rows: Vec<u32>,
    /// Which node and row are next: those by whose places in the lists the
    /// product is least, so that a few nodes are looked at in many rows and many
    /// nodes in a few.
    next: BinaryHeap<Reverse<(usize, usize, usize)>>,
    /// How many steps are followed at most.
    longest: usize,
    /// The loops found, as [`Edges::turned`] gives them.
    pub found: HashSet<Vec<u32>>,
}

impl Strong {
    /// Begins to look at the first `rows` rows of some edges, `ways` being how
    /// many ways there are through each node.
    pub fn new(out: Vec<Vec<u32>>, ways: &dyn Fn(u32) -> u64, rows: usize) -> Strong {
        let mut nodes: Vec<u32> = (0..out.len() as u32).filter(|&v| ways(v) > 0).collect();
        nodes.sort_by_key(|&v| Reverse(ways(v)));
        let edges: usize = out.iter().map(Vec::len).sum();
        // The first row is before any change.
        let mut rows: Vec<u32> = (1..rows as u32).collect();
        rows.sort_by_key(|t| t.reverse_bits());
        let first = (0..nodes.len()).filter(|_| !rows.is_empty());
        Strong {
            next: first.map(|n| Reverse((n + 1, n, 0))).collect(),
            longest: nodes.len().min((UNIT / edges.max(1)).max(3)),
            out,
            nodes,
            rows,
            found: HashSet::new(),
        }
    }

    /// Looks at one row from one node, and says whether there was one to look
    /// at.
    pub fn look(&mut self, edges: &Edges, budget: &mut Budget) -> bool {
        let Some(Reverse((_, node, row))) = self.next.pop() else {
            return false;
        };
        if row + 1 < self.rows.len() {
            let next = ((node + 1) * (row + 2), node, row + 1);
            self.next.push(Reverse(next));
        }
        let (root, t) = (self.nodes[node], self.rows[row] as usize);
        let n = self.out.len();
        let words = n.div_ceil(64);
        // Of the ways of so many steps, how strong each is and which nodes it
        // passes; and for each number of steps the edge that each comes by.
        let (mut size, mut on) = (vec![0.0; n], vec![0u64; n * words]);
        let (mut next_size, mut next_on) = (size.clone(), on.clone());
        let mut by: Vec<u32> = Vec::new();
        size[root as usize] = 1.0;
        // For each edge back to where it began, how strong the strongest loop is
        // that ends with it, and how many steps there are before.
        let mut back: Vec<(u32, f64, usize)> = Vec::new();
        for steps in 0..self.longest {
            by.resize((steps + 1) * n, NONE);
            let by = &mut by[steps * n..];
            next_size.fill(0.0);
            for &v in self.nodes.iter().filter(|&&v| size[v as usize] > 0.0) {
                let passed = v as usize * words..(v as usize + 1) * words;
                budget.spend(2 * self.out[v as usize].len());
                for &e in &self.out[v as usize] {
                    let to = edges.to[e as usize];
                    let all = size[v as usize] * edges.series(e)[t].abs();
                    if !(all > 0.0 && all.is_finite()) {
                        continue;
                    }
                    if to == root {
                        match back.iter_mut().find(|b| b.0 == e) {
                            Some(b) if b.1 >= all => {}
                            Some(b) => *b = (e, all, steps),
                            None => back.push((e, all, steps)),
                        }
                        continue;
                    }
                    let (word, bit) = (to as usize / 64, 1u64 << (to % 64));
                    let to = to as usize;
                    if all <= next_size[to] || on[passed.start + word] & bit != 0 {
                        continue;
                    }
                    (next_size[to], by[to]) = (all, e);
                    next_on[to * words..][..words].copy_from_slice(&on[passed.clone()]);
                    next_on[to * words + word] |= bit;
                }
            }
            if next_size.iter().all(|&s| s == 0.0) {
                break;
            }
            std::mem::swap(&mut size, &mut next_size);
            std::mem::swap(&mut on, &mut next_on);
        }
        for (e, _, steps) in back {
            let mut path = vec![e];
            for k in (0..steps).rev() {
                let at = edges.from[path[path.len() - 1] as usize];
                path.push(by[k * n + at as usize]);
            }
            path.reverse();
            budget.spend(path.len());
            self.found.insert(edges.turned(&path));
        }
        true
    }
}
