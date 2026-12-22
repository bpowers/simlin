// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a search sees of loops: the sum of their scores, against which each is
//! measured, and the few of them that may be worth telling.

use std::collections::HashSet;

use super::edges::{Budget, Edges, Node};
use super::search::Ask;
use simlin_base::dimensions::NONE;
use simlin_base::names::Map;

/// Products of the scores along paths. Paths come in the order of a walk, so
/// most of one is most of the last.
#[derive(Default)]
pub struct Products {
    path: Vec<u32>,
    /// For each edge of the path, the product up to it, the rows it acts at, and
    /// the first and the end of them.
    series: Vec<f64>,
    bits: Vec<u64>,
    window: Vec<(usize, usize)>,
}

impl Products {
    /// The product along a path: the first row it acts at and its values from
    /// there to the last, and how many multiplications it took. Outside of those
    /// rows it is zero or no number.
    pub fn of(&mut self, edges: &Edges, path: &[u32]) -> (usize, &[f64], usize) {
        let (rows, words) = (edges.rows, edges.words);
        let same = self.path.iter().zip(path).take_while(|(a, b)| a == b);
        let same = same.count();
        self.path.truncate(same);
        self.path.extend_from_slice(&path[same..]);
        self.window.truncate(same);
        if self.series.len() < path.len() * rows {
            self.series.resize(path.len() * rows, 0.0);
            self.bits.resize(path.len() * words, 0);
        }
        let mut work = 0;
        for (k, &e) in path.iter().enumerate().skip(same) {
            let (before, bits) = self.bits.split_at_mut(k * words);
            let bits = &mut bits[..words];
            bits.copy_from_slice(edges.bits(e));
            if k > 0 {
                let before = &before[(k - 1) * words..];
                bits.iter_mut().zip(before).for_each(|(b, a)| *b &= a);
            }
            let any = |w: &u64| *w != 0;
            let first = bits.iter().position(any);
            let first = first.map_or(0, |i| i * 64 + bits[i].trailing_zeros() as usize);
            let end = bits.iter().rposition(any);
            let end = end.map_or(first, |i| i * 64 + 64 - bits[i].leading_zeros() as usize);
            self.window.push((first, end));
            work += end - first;
            let (before, series) = self.series.split_at_mut(k * rows);
            let (series, scores) = (&mut series[first..end], &edges.series(e)[first..end]);
            if k == 0 {
                series.copy_from_slice(scores);
            } else {
                let before = &before[(k - 1) * rows + first..][..end - first];
                for ((s, a), b) in series.iter_mut().zip(before).zip(scores) {
                    *s = a * b;
                }
            }
        }
        let k = path.len() - 1;
        let (first, end) = self.window[k];
        (first, &self.series[k * rows + first..k * rows + end], work)
    }
}

/// The loops of one group of places that feed each other, which are all that a
/// loop is measured against.
#[derive(Default, Clone)]
pub struct Tally {
    /// The sum of the sizes of every loop's score at each row, and the largest
    /// of them.
    pub total: Vec<f64>,
    lead: Vec<f64>,
    pub loops: usize,
}

impl Tally {
    /// Adds a loop, given its score from the row `first` on. Says whether it
    /// acts at all, and whether at some row it is worth telling of the total so
    /// far or is the largest so far: a total only grows, so what is neither now
    /// will not be in the end. What is no number adds nothing.
    fn add(&mut self, rows: usize, first: usize, score: &[f64], least: f64) -> (bool, bool) {
        if self.total.is_empty() {
            (self.total, self.lead) = (vec![0.0; rows], vec![0.0; rows]);
        }
        let end = first + score.len();
        let (total, lead) = (&mut self.total[first..end], &mut self.lead[first..end]);
        // Without a branch, so that several rows go at once.
        let (mut any, mut worth) = (0u64, 0u64);
        for ((t, lead), s) in total.iter_mut().zip(lead).zip(score) {
            let s = if s.is_nan() { 0.0 } else { s.abs() };
            let sum = *t + s;
            any |= u64::from(s > 0.0);
            worth |= u64::from((s >= least * sum) & (s > 0.0)) | u64::from(s > *lead);
            *lead = if s > *lead { s } else { *lead };
            *t = sum;
        }
        let (any, worth) = (any != 0, worth != 0);
        self.loops += usize::from(any);
        (any, worth)
    }

    /// A sum of numbers that is too large to hold is taken as the largest one:
    /// were it infinite, every share of it would be zero.
    pub fn settle(&mut self) {
        for (total, lead) in self.total.iter_mut().zip(&self.lead) {
            if *total == f64::INFINITY && *lead != f64::INFINITY {
                *total = f64::MAX;
            }
        }
    }

    /// Whether a loop is worth telling now that every loop is in: at some row it
    /// is at least that part of all there is, or, where so many share it that
    /// none is, the one that leads.
    pub fn worth(&self, first: usize, score: &[f64], least: f64) -> bool {
        let at = self.total[first..].iter().zip(&self.lead[first..]);
        let mut each = score.iter().map(|s| s.abs()).zip(at);
        each.any(|(s, (&total, &lead))| total > 0.0 && (s >= least * total || s >= lead))
    }
}

/// Loops of one group through the same variables by the same ways, whatever the
/// elements.
#[derive(Default)]
pub struct Kin {
    /// The sum of the sizes of their scores at each row, and of those with a plus
    /// alone.
    pub total: Vec<f64>,
    pub plus: Vec<f64>,
    pub loops: usize,
    /// The first of them.
    pub path: Vec<u32>,
}

impl Kin {
    /// Adds a loop, given its score from the row `first` on.
    pub fn add(&mut self, rows: usize, path: &[u32], first: usize, score: &[f64]) {
        if self.loops == 0 {
            (self.total, self.plus) = (vec![0.0; rows], vec![0.0; rows]);
            self.path = path.to_vec();
        }
        self.loops += 1;
        let sums = self.total[first..].iter_mut().zip(&mut self.plus[first..]);
        for ((total, plus), &s) in sums.zip(score) {
            *total += if s.is_nan() { 0.0 } else { s.abs() };
            *plus += if s > 0.0 { s } else { 0.0 };
        }
    }
}

/// What a search saw.
#[derive(Default)]
pub struct Seen {
    pub tallies: Vec<Tally>,
    pub found: usize,
    /// Paths of the cycles that may be worth telling, and where each begins.
    pub maybe: Vec<u32>,
    pub starts: Vec<usize>,
    /// The families of loops that touch an array, by their groups and marks,
    /// unless there were too many to hold. Scores of different groups have
    /// nothing to do with each other, so they are not added up.
    pub families: Option<Map<(u32, u64), Kin>>,
    /// How many there are, with each loop that touches no array as one, and the
    /// marks of the others.
    lines: usize,
    marks: HashSet<u64>,
    products: Products,
}

impl Seen {
    pub fn new(nodes: &[Node]) -> Seen {
        let groups = nodes.iter().map(|n| n.group).filter(|&g| g != NONE).max();
        Seen {
            tallies: vec![Tally::default(); groups.map_or(0, |g| g as usize + 1)],
            starts: vec![0],
            families: Some(Map::default()),
            ..Seen::default()
        }
    }

    pub fn show(
        &mut self,
        edges: &Edges,
        nodes: &[Node],
        path: &[u32],
        ask: &Ask,
        budget: &mut Budget,
    ) {
        let (from, series, work) = self.products.of(edges, path);
        let group = nodes[edges.from[path[0] as usize] as usize].group;
        let tally = &mut self.tallies[group as usize];
        let (any, worth) = tally.add(edges.rows, from, series, ask.worth);
        // Numbers go several at once, where a link is tried by itself.
        budget.spend((work + 2 * series.len() + path.len()) / 4);
        if !any {
            return;
        }
        self.found += 1;
        if worth {
            self.maybe.extend_from_slice(path);
            self.starts.push(self.maybe.len());
            if self.maybe.len() >= ask.kept {
                (budget.until, budget.limit) = (budget.spent, budget.spent);
            }
        }
        let (mark, array) = edges.mark_of(path);
        self.lines += usize::from(!array || self.marks.insert(mark));
        if self.lines > ask.lines {
            (budget.until, budget.limit) = (budget.spent, budget.spent);
        }
        let Some(families) = self.families.as_mut().filter(|_| array) else {
            return;
        };
        let kin = families.entry((group, mark)).or_default();
        kin.add(edges.rows, path, from, series);
        budget.spend(series.len());
        if families.len() * edges.rows > ask.families {
            self.families = None;
        }
    }

    /// Puts the paths in terms of the `first` edges and drops the rest, which
    /// only this search knew.
    pub fn unfold(&mut self, edges: &mut Edges, first: u32) {
        let (mut maybe, mut starts) = (Vec::new(), vec![0]);
        for w in self.starts.windows(2) {
            edges.unfold(&self.maybe[w[0]..w[1]], &mut maybe);
            starts.push(maybe.len());
        }
        (self.maybe, self.starts) = (maybe, starts);
        for kin in self.families.iter_mut().flat_map(|f| f.values_mut()) {
            let mut path = Vec::new();
            edges.unfold(&kin.path, &mut path);
            kin.path = path;
        }
        edges.truncate(first as usize);
        self.products = Products::default();
    }
}
