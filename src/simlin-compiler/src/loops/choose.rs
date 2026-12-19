// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which of the loops that a search saw are worth telling, and what each and
//! each family of them is a part of.

use std::cmp::Ordering;
use std::collections::HashSet;

use super::edges::{Budget, Edges, Node};
use super::links::By;
use super::search::Ask;
use super::tally::{Kin, Products, Tally};
use crate::names::Map;

/// A loop that is told.
pub struct Cycle {
    /// Its edges, in order.
    pub path: Vec<u32>,
    pub group: u32,
    pub score: Vec<f64>,
    /// The score over the total of its group: signed, and with those of every
    /// loop of the group at most one.
    pub share: Vec<f64>,
    /// The mean of its share's size over the rows its group acts at.
    pub mean: f64,
    /// Whether any other loop is in its group; alone, its share is one whatever
    /// it does.
    pub competes: bool,
}

/// Loops through the same variables by the same ways, whatever the elements.
pub struct Family {
    /// What tells it from every other ([`Edges::mark_of`]).
    pub mark: u64,
    /// The first of them.
    pub path: Vec<u32>,
    /// The groups they are in: one, where the elements feed each other, or as
    /// many as go their own way.
    pub groups: Vec<u32>,
    /// How many there are, and which of those told are.
    pub loops: usize,
    pub told: Vec<usize>,
    /// The part of its group's activity they are together at each row, with the
    /// sign of the larger part of them. In several groups it is the mean over
    /// those that act, so elements that go their own way in one manner say what
    /// one of them says.
    pub share: Vec<f64>,
    pub mean: f64,
    /// Their scores together, in the same way.
    pub score: Vec<f64>,
    /// How much of their shares over all rows had a plus, and how much a minus.
    pub sides: (f64, f64),
}

pub struct Found {
    pub edges: Edges,
    /// The loops told, the most important first.
    pub cycles: Vec<Cycle>,
    /// The families worth telling, the most important first; a loop that touches
    /// no array is one by itself.
    pub families: Vec<Family>,
    /// By group.
    pub tallies: Vec<Tally>,
    /// How many loops ever acted, and how many of them were worth telling; and
    /// how many families were, if they could be counted.
    pub found: usize,
    pub worth: usize,
    pub lines: Option<usize>,
    /// Whether the search saw every loop. If not, shares are of what it saw.
    pub complete: bool,
}

/// How a loop ranks: those with company first, then by mean share, then by plain
/// size.
#[derive(Clone, Copy)]
struct Rank {
    path: u32,
    competes: bool,
    mean: f64,
    size: f64,
}

impl Rank {
    fn order(&self, other: &Rank) -> Ordering {
        let by = |a: f64, b: f64| b.partial_cmp(&a).unwrap_or(Ordering::Equal);
        let company = other.competes.cmp(&self.competes);
        company
            .then(by(self.mean, other.mean))
            .then(by(self.size, other.size))
            .then(self.path.cmp(&other.path))
    }
}

/// The three largest shares at a row, and whose they are.
type Top = [Option<(f64, Rank)>; 3];

/// Of the loops found, how many are worth telling, how many of those touch no
/// array, and the ones that say most.
///
/// Where there is no room for all, the strongest of each group is told first, so
/// that a stock is never shown with nothing that drives it; one for each family,
/// since the groups of an array's elements are the same over again. Then come the
/// loops that lead their group at any row, with the runners up while they are at
/// most half, and the rest by rank.
pub fn choose(
    edges: &Edges,
    nodes: &[Node],
    paths: &[&[u32]],
    tallies: &[Tally],
    ask: &Ask,
) -> (usize, usize, Vec<Cycle>) {
    let most = ask.most;
    let mut products = Products::default();
    let mut ranks: Vec<Rank> = Vec::new();
    let mut leaders: Vec<Vec<Top>> = vec![Vec::new(); tallies.len()];
    let acting = |t: &Tally| t.total.iter().filter(|&&t| t > 0.0).count();
    let acting: Vec<usize> = tallies.iter().map(acting).collect();
    for (i, path) in paths.iter().enumerate() {
        let (first, series, _) = products.of(edges, path);
        let group = nodes[edges.from[path[0] as usize] as usize].group as usize;
        let tally = &tallies[group];
        let shares = || {
            let of = series.iter().zip(&tally.total[first..]);
            of.map(|(s, &t)| if t > 0.0 { s.abs() / t } else { 0.0 })
        };
        if !tally.worth(first, series, ask.worth) {
            continue;
        }
        let undefined = shares().filter(|s| s.is_nan()).count();
        let sum: f64 = shares().filter(|s| !s.is_nan()).sum();
        let sizes = series.iter().filter(|s| !s.is_nan());
        let rank = Rank {
            path: i as u32,
            competes: tally.loops > 1,
            mean: sum / (acting[group] - undefined) as f64,
            size: sizes.map(|s| s.abs() / edges.rows as f64).sum(),
        };
        ranks.push(rank);
        if !rank.competes {
            continue;
        }
        let rows = &mut leaders[group];
        rows.resize(edges.rows, [None; 3]);
        for (top, share) in rows[first..].iter_mut().zip(shares()) {
            let before = |held: &Option<(f64, Rank)>| {
                held.is_none_or(|(s, r)| share > s || share == s && rank.order(&r).is_lt())
            };
            if share > 0.0
                && let Some(place) = top.iter().position(before)
            {
                top[place..].rotate_right(1);
                top[place] = Some((share, rank));
            }
        }
    }
    let worth = ranks.len();
    let path = |r: &Rank| paths[r.path as usize];
    let single = ranks.iter().filter(|r| !edges.mark_of(path(r)).1).count();
    ranks.sort_by(Rank::order);
    if worth > most {
        let (mut groups, mut families) = (HashSet::new(), HashSet::new());
        let mut first = HashSet::new();
        for r in &ranks {
            let group = nodes[edges.from[path(r)[0] as usize] as usize].group;
            let (mark, is_of_array) = edges.mark_of(path(r));
            if groups.insert(group) && (!is_of_array || families.insert(mark)) {
                first.insert(r.path);
            }
        }
        keep(&mut ranks, &first, &leaders, paths.len(), most);
    }
    let told = ranks.iter().map(|r| {
        let path = paths[r.path as usize];
        tell(edges, nodes, path, tallies)
    });
    (worth, single, told.collect())
}

/// Leaves the `most` that say most: those of `first`, then the leaders, then by
/// rank.
fn keep(
    ranks: &mut Vec<Rank>,
    first: &HashSet<u32>,
    leaders: &[Vec<Top>],
    paths: usize,
    most: usize,
) {
    // The best place each loop ever takes, from 1; 0 for none.
    let mut best = vec![0u8; paths];
    for top in leaders.iter().flatten() {
        for (place, held) in (1..).zip(top) {
            if let Some((_, r)) = held {
                let b = &mut best[r.path as usize];
                *b = if *b == 0 { place } else { place.min(*b) };
            }
        }
    }
    // Which of the three it is told for, by how many runners up there is room for.
    let turn = |r: &Rank, deep: u8| {
        if first.contains(&r.path) {
            0
        } else if (1..=deep).contains(&best[r.path as usize]) {
            1
        } else {
            2
        }
    };
    let count = |deep: u8, turns: usize| ranks.iter().filter(|r| turn(r, deep) <= turns).count();
    let deep = [3, 2].into_iter().find(|&k| count(k, 1) * 2 <= most);
    let deep = deep.unwrap_or(1);
    // How many of each there is room for, once those before it have theirs.
    let before = [0, count(deep, 0), count(deep, 1)];
    let mut room = before.map(|before| most.saturating_sub(before));
    ranks.retain(|r| {
        let left = &mut room[turn(r, deep)];
        let stays = *left > 0;
        *left -= usize::from(stays);
        stays
    });
}

pub fn tell(edges: &Edges, nodes: &[Node], path: &[u32], tallies: &[Tally]) -> Cycle {
    let mut products = Products::default();
    let (first, series, _) = products.of(edges, path);
    let mut score = vec![0.0; edges.rows];
    score[first..first + series.len()].copy_from_slice(series);
    let group = nodes[edges.from[path[0] as usize] as usize].group;
    let tally = &tallies[group as usize];
    let of = score.iter().zip(&tally.total);
    let share = of.map(|(s, t)| if *t == 0.0 { 0.0 } else { s / t });
    let share: Vec<f64> = share.collect();
    let defined = share.iter().zip(&tally.total).filter(|(s, _)| !s.is_nan());
    let acting = defined.clone().filter(|(_, t)| **t > 0.0).count();
    let sum: f64 = defined.map(|(s, _)| s.abs()).sum();
    Cycle {
        path: path.to_vec(),
        group,
        score,
        mean: sum / acting.max(1) as f64,
        share,
        competes: tally.loops > 1,
    }
}

/// The cycles among the `first` edges that pass each of some variables once, in
/// whatever order, and no other that is shown. Where they are arrays there is
/// one for each way through their elements.
///
/// A file names a loop by its variables, and says nothing of their order.
pub fn around(
    edges: &Edges,
    first: u32,
    nodes: &[Node],
    variables: &[u32],
    budget: &mut Budget,
) -> Vec<Vec<u32>> {
    let out = By::new(nodes.len(), edges.ends().take(first as usize));
    let mut found = Vec::new();
    let is_first = |v: &u32| {
        let node = &nodes[*v as usize];
        node.shown && Some(&node.variable) == variables.first()
    };
    for start in (0..nodes.len() as u32).filter(is_first) {
        // Paths to go on with: the node each is at, the variables it has passed
        // and its edges.
        let mut todo = vec![(start, vec![variables[0]], Vec::new())];
        while let Some((at, passed, path)) = todo.pop() {
            for &e in out.of(at) {
                let to = edges.to[e as usize];
                let node = &nodes[to as usize];
                budget.spend(1 + path.len());
                let met = path.iter().any(|&p: &u32| edges.to[p as usize] == to);
                if met || !budget.more() {
                    continue;
                }
                let mut path = path.clone();
                path.push(e);
                if to == start {
                    if passed.len() == variables.len() {
                        found.push(path);
                    }
                    continue;
                }
                let mut passed = passed.clone();
                if node.shown {
                    if !variables.contains(&node.variable) || passed.contains(&node.variable) {
                        continue;
                    }
                    passed.push(node.variable);
                }
                todo.push((to, passed, path));
            }
        }
    }
    found
}

/// How much of a series has a plus, and how much a minus.
pub fn sides(series: &[f64]) -> (f64, f64) {
    let defined = series.iter().filter(|v| v.is_finite());
    defined.fold((0.0, 0.0), |(plus, minus), &v| {
        (plus + v.max(0.0), minus + (-v).max(0.0))
    })
}

/// The families worth telling, those of every loop told among them: of loops that
/// touch an array, by what they add up to, and each other loop told. A thousand
/// elements that share one loop's work evenly are each less than a thousandth of
/// it. And how many of those that touch an array were worth it, told or not.
pub fn related(
    edges: &Edges,
    families: Map<(u32, u64), Kin>,
    cycles: &[Cycle],
    tallies: &[Tally],
    ask: &Ask,
) -> (usize, Vec<Family>) {
    let mut told: Map<u64, Vec<usize>> = Map::default();
    let mut out: Vec<Family> = Vec::new();
    for (i, c) in cycles.iter().enumerate() {
        match edges.mark_of(&c.path) {
            (mark, true) => told.entry(mark).or_default().push(i),
            (mark, false) => out.push(Family {
                mark,
                path: c.path.clone(),
                groups: vec![c.group],
                loops: 1,
                told: vec![i],
                share: c.share.clone(),
                mean: c.mean,
                score: c.score.clone(),
                sides: sides(&c.share),
            }),
        }
    }
    let single = out.len();
    let mut parts: Vec<((u32, u64), Kin)> = families.into_iter().collect();
    parts.sort_by_key(|p| (p.0.1, p.0.0));
    for family in parts.chunk_by(|a, b| a.0.1 == b.0.1) {
        let told = told.remove(&family[0].0.1).unwrap_or_default();
        // What it adds up to in each group that acts at a row, all of it and what
        // has a plus, and all there is there.
        let at = |t: usize| {
            let of = family.iter().map(move |((g, _), kin)| {
                let total = &tallies[*g as usize].total;
                (kin.total[t], kin.plus[t], total[t])
            });
            of.filter(|(_, _, total)| *total > 0.0)
        };
        let is_worth = |t| at(t).any(|(own, _, total)| own >= ask.worth * total);
        if told.is_empty() && !(0..edges.rows).any(is_worth) {
            continue;
        }
        let (mut share, mut score) = (vec![0.0; edges.rows], vec![0.0; edges.rows]);
        let (mut sides, mut mean, mut acting) = ((0.0, 0.0), 0.0, 0);
        for t in 0..edges.rows {
            let defined = at(t).filter(|(own, _, total)| !(own / total).is_nan());
            let (mut n, mut up, mut all) = (0, 0.0, 0.0);
            for (own, plus, total) in defined {
                (n, up, all) = (n + 1, up + plus / total, all + own / total);
                score[t] += own;
            }
            if n == 0 {
                continue;
            }
            let (up, all) = (up / f64::from(n), all / f64::from(n));
            sides = (sides.0 + up, sides.1 + (all - up));
            (mean, acting) = (mean + all, acting + 1);
            let sign = if up >= all - up { 1.0 } else { -1.0 };
            (share[t], score[t]) = (sign * all, sign * score[t] / f64::from(n));
        }
        let mean = mean / f64::from(acting.max(1));
        out.push(Family {
            mark: family[0].0.1,
            path: family[0].1.path.clone(),
            groups: family.iter().map(|p| p.0.0).collect(),
            loops: family.iter().map(|p| p.1.loops).sum(),
            told,
            share,
            mean,
            score,
            sides,
        });
    }
    let of_arrays = out.len() - single;
    // Families that have their groups to themselves say nothing by their shares,
    // and go last.
    let alone = |f: &Family| {
        let all = f.groups.iter().map(|&g| tallies[g as usize].loops);
        all.sum::<usize>() == f.loops
    };
    out.sort_by(|a, b| {
        let company = alone(a).cmp(&alone(b));
        // Of two as strong as each other the one whose loop is told first.
        let first = |f: &Family| f.told.first().copied().unwrap_or(usize::MAX);
        company
            .then(b.mean.total_cmp(&a.mean))
            .then(first(a).cmp(&first(b)))
            .then(a.path.cmp(&b.path))
    });
    // Those of the loops told, and of the others as many as there is room for.
    let told = out.iter().filter(|f| !f.told.is_empty()).count();
    let mut room = ask.most.saturating_sub(told);
    out.retain(|f| {
        let stays = !f.told.is_empty() || room > 0;
        room -= usize::from(f.told.is_empty() && stays);
        stays
    });
    (of_arrays, out)
}
