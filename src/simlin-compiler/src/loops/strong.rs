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
use simlin_base::dimensions::NONE;

/// About how much work it may be to look at one row from one node, some
/// milliseconds: past it ways are made no longer. In a small model they are as long
/// as they can be before that.
const UNIT: u64 = 2_000_000;

/// How many words are copied in the time that one number is read.
const COPIED: usize = 4;

/// How much stronger a way has to be than the one that was found first. Elements that
/// do the same are as strong as each other but for rounding, which is not what picks
/// the loops that are told.
const STRONGER: f64 = 1.0 + 1e-9;

pub struct Strong {
    /// Edges by the node they leave.
    out: Vec<Vec<u32>>,
    /// The nodes to begin at, the one with the most ways through it first, and
    /// where each node is among them.
    nodes: Vec<u32>,
    place: Vec<u32>,
    /// The rows to look at, far apart first, so that wherever it stops it has
    /// looked at all of the run.
    rows: Vec<u32>,
    /// Which node and row are next: those by whose places in the lists the
    /// product is least, so that a few nodes are looked at in many rows and many
    /// nodes in a few.
    next: BinaryHeap<Reverse<(usize, usize, usize)>>,
    /// The loops found, as [`Edges::turned`] gives them.
    pub found: HashSet<Vec<u32>>,
}

impl Strong {
    /// Begins to look at the first `rows` rows of some edges, `ways` being how
    /// many ways there are through each node.
    pub fn new(out: Vec<Vec<u32>>, ways: &dyn Fn(u32) -> u64, rows: usize) -> Strong {
        let mut nodes: Vec<u32> = (0..out.len() as u32).filter(|&v| ways(v) > 0).collect();
        nodes.sort_by_key(|&v| Reverse(ways(v)));
        let mut place = vec![NONE; out.len()];
        for (i, &v) in nodes.iter().enumerate() {
            place[v as usize] = i as u32;
        }
        // The first row is before any change.
        let mut rows: Vec<u32> = (1..rows as u32).collect();
        rows.sort_by_key(|t| t.reverse_bits());
        let first = (0..nodes.len()).filter(|_| !rows.is_empty());
        Strong {
            next: first.map(|n| Reverse((n + 1, n, 0))).collect(),
            out,
            nodes,
            place,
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
        // Everything here goes by where nodes are among `nodes`.
        let t = self.rows[row] as usize;
        let n = self.nodes.len();
        let words = n.div_ceil(64);
        // Of the ways of so many steps, which nodes they end at, how strong each is
        // and which nodes it passes; and for each number of steps the edge that
        // each comes by.
        let (mut ends, mut next_ends) = (vec![node], Vec::new());
        let (mut size, mut on) = (vec![0.0; n], vec![0u64; n * words]);
        let (mut next_size, mut next_on) = (size.clone(), on.clone());
        let mut by: Vec<u32> = Vec::new();
        size[node] = 1.0;
        budget.spend(2 * (n + n * words) / COPIED);
        // For each edge back to where it began, how strong the strongest loop is
        // that ends with it, and how many steps there are before.
        let mut back: Vec<(u32, f64, usize)> = Vec::new();
        let end = budget.spent + UNIT;
        for steps in 0..n {
            if budget.spent > end {
                break;
            }
            by.resize((steps + 1) * n, NONE);
            budget.spend(n / COPIED);
            let by = &mut by[steps * n..];
            for &v in &ends {
                let passed = v * words..(v + 1) * words;
                let out = &self.out[self.nodes[v] as usize];
                budget.spend(2 * out.len());
                for &e in out {
                    let to = self.place[edges.to[e as usize] as usize] as usize;
                    let all = size[v] * edges.series(e)[t].abs();
                    if !(all > 0.0 && all.is_finite()) {
                        continue;
                    }
                    if to == node {
                        match back.iter_mut().find(|b| b.0 == e) {
                            Some(b) if all <= b.1 * STRONGER => {}
                            Some(b) => *b = (e, all, steps),
                            None => back.push((e, all, steps)),
                        }
                        continue;
                    }
                    let (word, bit) = (to / 64, 1u64 << (to % 64));
                    if all <= next_size[to] * STRONGER || on[passed.start + word] & bit != 0 {
                        continue;
                    }
                    if next_size[to] == 0.0 {
                        next_ends.push(to);
                    }
                    (next_size[to], by[to]) = (all, e);
                    next_on[to * words..][..words].copy_from_slice(&on[passed.clone()]);
                    next_on[to * words + word] |= bit;
                    budget.spend(words / COPIED);
                }
            }
            if next_ends.is_empty() {
                break;
            }
            ends.drain(..).for_each(|v| size[v] = 0.0);
            // The order that ways are made longer in settles which of two that are
            // as strong as each other is kept.
            next_ends.sort_unstable();
            std::mem::swap(&mut ends, &mut next_ends);
            std::mem::swap(&mut size, &mut next_size);
            std::mem::swap(&mut on, &mut next_on);
        }
        for (e, _, steps) in back {
            let mut path = vec![e];
            for k in (0..steps).rev() {
                let at = edges.from[path[path.len() - 1] as usize];
                path.push(by[k * n + self.place[at as usize] as usize]);
            }
            path.reverse();
            budget.spend(path.len());
            self.found.insert(edges.turned(&path));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::edges::Of;
    use super::*;

    /// Of two ways that are as strong but for rounding the first is found, whichever
    /// of them the rounding makes the larger.
    #[test]
    fn rounding_picks_no_way() {
        let found = |second: f64| {
            // From 0 to 3 by 1 and by 2, and straight back.
            let mut edges = Edges::new(2, false);
            let mut out = vec![Vec::new(); 4];
            let ends = [
                (0, 1, 0.3),
                (0, 2, 0.3),
                (1, 3, 0.7),
                (2, 3, second),
                (3, 0, 1.0),
            ];
            for (from, to, score) in ends {
                let e = edges.push(from, to, Of::Link(0), [0.0, score].into_iter());
                out[from as usize].extend(e);
            }
            let mut strong = Strong::new(out, &|v| if v == 0 { 2 } else { 1 }, 2);
            assert!(strong.look(&edges, &mut Budget::new(u64::MAX)));
            strong.found
        };
        let first = found(0.7);
        assert_eq!(first.len(), 1);
        for nearly in [0.7f64.next_up(), 0.7f64.next_down()] {
            assert_eq!(found(nearly), first);
        }
        assert_ne!(found(0.7001), first);
    }

    /// To look at one row is about as much work whatever the size of the model, all
    /// that is copied counted: that is what a search is stopped by.
    #[test]
    fn a_look_is_no_more_work_in_a_large_model() {
        for n in [50u32, 1000, 6000] {
            let mut edges = Edges::new(2, false);
            let mut out = vec![Vec::new(); n as usize];
            for v in 0..n {
                for to in [(v + 1) % n, (v + 7) % n] {
                    let e = edges.push(v, to, Of::Link(0), [0.0, 0.9].into_iter());
                    out[v as usize].extend(e);
                }
            }
            let mut strong = Strong::new(out, &|_| 4, 2);
            let mut budget = Budget::new(u64::MAX);
            assert!(strong.look(&edges, &mut budget));
            let whole = u64::from(n * n / 2);
            assert!(budget.spent > whole.min(UNIT), "{n}: {}", budget.spent);
            assert!(budget.spent < 2 * UNIT, "{n}: {}", budget.spent);
        }
    }
}
