// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which of the loops that a search saw are worth telling, and what each and
//! each family of them is a part of.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::edges::{Budget, Edges, Node};
use super::links::By;
use super::search::Ask;
use super::tally::{Kin, Products, Tally};
use simlin_base::names::Map;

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
    /// Their families, the most important first; a loop that touches no array is
    /// one by itself.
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
/// size, and then by the first place it goes through, so that elements that do the
/// same come in their order.
#[derive(Clone, Copy)]
struct Rank {
    path: u32,
    competes: bool,
    mean: f64,
    size: f64,
    first: u32,
}

impl Rank {
    fn order(&self, other: &Rank) -> Ordering {
        let by = |a: f64, b: f64| b.partial_cmp(&a).unwrap_or(Ordering::Equal);
        let company = other.competes.cmp(&self.competes);
        company
            .then(by(self.mean, other.mean))
            .then(by(self.size, other.size))
            .then(self.first.cmp(&other.first))
            .then(self.path.cmp(&other.path))
    }
}

/// The three largest shares at a row, and whose they are.
type Top = [Option<(f64, Rank)>; 3];

/// Every loop that is worth telling, by rank, and the best place each ever takes
/// among those of its group at a row, from 1; 0 where it is never one of the first
/// three.
fn ranked(
    edges: &Edges,
    nodes: &[Node],
    paths: &[&[u32]],
    tallies: &[Tally],
    least: f64,
) -> Vec<(Rank, u8)> {
    let mut products = Products::default();
    let mut ranks: Vec<Rank> = Vec::new();
    let mut leaders: Vec<Vec<Top>> = vec![Vec::new(); tallies.len()];
    let acting = |t: &Tally| t.total.iter().filter(|&&t| t > 0.0).count();
    let acting: Vec<usize> = tallies.iter().map(acting).collect();
    for (i, path) in paths.iter().enumerate() {
        let (first, series, _) = products.of(edges, path);
        let group = group_of(edges, nodes, path) as usize;
        let tally = &tallies[group];
        let shares = || {
            let of = series.iter().zip(&tally.total[first..]);
            of.map(|(s, &t)| if t > 0.0 { s.abs() / t } else { 0.0 })
        };
        if !tally.worth(first, series, least) {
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
            first: path
                .iter()
                .map(|&e| edges.from[e as usize])
                .min()
                .unwrap_or(0),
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
    let mut best = vec![0u8; paths.len()];
    for top in leaders.iter().flatten() {
        for (place, held) in (1..).zip(top) {
            if let Some((_, r)) = held {
                let b = &mut best[r.path as usize];
                *b = if *b == 0 { place } else { place.min(*b) };
            }
        }
    }
    ranks.sort_by(Rank::order);
    let place = |r: Rank| (r, best[r.path as usize]);
    ranks.into_iter().map(place).collect()
}

fn group_of(edges: &Edges, nodes: &[Node], path: &[u32]) -> u32 {
    nodes[edges.from[path[0] as usize] as usize].group
}

/// A family that may be told.
struct Line {
    mark: u64,
    groups: Vec<u32>,
    /// Its loops that are worth telling, by where they are among all of those: the
    /// most important first.
    loops: Vec<usize>,
    /// Whether any loop that is not of it is measured against it, and the mean of
    /// its share: what lines are ordered by.
    competes: bool,
    mean: f64,
    /// The best place a loop of it takes in its group at a row ([`ranked`]).
    best: u8,
    is_worth: bool,
    is_kept: bool,
}

/// What is told of what a search saw.
pub struct Picked {
    pub cycles: Vec<Cycle>,
    pub families: Vec<Family>,
    /// How many loops were worth telling, and how many families, if they could
    /// all be added up.
    pub worth: usize,
    pub lines: Option<usize>,
}

/// Picks the families that say most, and their loops as far as there is room.
///
/// `added` is what loops that touch an array add up to, unless there were too many
/// families to hold, and `kept` are the loops that are told whatever they are
/// worth. A family is worth telling by what it adds up to or by a loop of it: a
/// thousand elements that share one loop's work evenly are each less than a
/// thousandth of it.
pub fn pick(
    edges: &Edges,
    nodes: &[Node],
    paths: &[&[u32]],
    tallies: &[Tally],
    added: Option<Map<(u32, u64), Kin>>,
    kept: &[Vec<u32>],
    ask: &Ask,
) -> Picked {
    let ranks = ranked(edges, nodes, paths, tallies, ask.worth);
    let is_counted = added.is_some();
    let mut parts: Vec<((u32, u64), Kin)> = added.into_iter().flatten().collect();
    parts.sort_by_key(|p| (p.0.1, p.0.0));

    let mut lines: Vec<Line> = Vec::new();
    let mut at: Map<u64, usize> = Map::default();
    for family in parts.chunk_by(|a, b| a.0.1 == b.0.1) {
        let all = family.iter().map(|p| tallies[p.0.0 as usize].loops);
        let own = family.iter().map(|p| p.1.loops);
        let sum = Sum::new(edges.rows, family, tallies);
        at.insert(family[0].0.1, lines.len());
        lines.push(Line {
            mark: family[0].0.1,
            groups: family.iter().map(|p| p.0.0).collect(),
            loops: Vec::new(),
            competes: all.sum::<usize>() > own.sum(),
            mean: sum.mean,
            best: 0,
            is_worth: sum.most >= ask.worth,
            is_kept: false,
        });
    }
    // Every loop there is something to say of: those worth it, then those kept.
    let mut loops: Vec<&[u32]> = Vec::new();
    let worth = ranks
        .iter()
        .map(|(r, best)| (paths[r.path as usize], Some((r, *best))));
    let mut known: HashMap<Vec<u32>, usize> = HashMap::new();
    for (path, rank) in worth.chain(kept.iter().map(|path| (&path[..], None))) {
        let (mark, of_array) = edges.mark_of(path);
        let group = group_of(edges, nodes, path);
        let l = *at.entry(mark).or_insert_with(|| {
            lines.push(Line {
                mark,
                groups: vec![group],
                loops: Vec::new(),
                competes: tallies[group as usize].loops > 1,
                mean: 0.0,
                best: 0,
                is_worth: false,
                is_kept: false,
            });
            lines.len() - 1
        });
        let line = &mut lines[l];
        if let Some((rank, best)) = rank {
            line.is_worth = true;
            line.best = [line.best, best]
                .into_iter()
                .filter(|b| *b > 0)
                .min()
                .unwrap_or(0);
            if !of_array || !is_counted {
                line.mean += rank.mean;
            }
        } else {
            line.is_kept = true;
        }
        known.entry(edges.turned(path)).or_insert_with(|| {
            line.loops.push(loops.len());
            loops.push(path);
            loops.len() - 1
        });
    }
    lines.retain(|l| l.is_worth || l.is_kept);
    // One that has its groups to itself says nothing by its share, and goes last.
    lines.sort_by(|a, b| {
        let company = b.competes.cmp(&a.competes);
        let first = |l: &Line| l.loops.first().copied().unwrap_or(usize::MAX);
        company
            .then(b.mean.total_cmp(&a.mean))
            .then(first(a).cmp(&first(b)))
            .then(a.mark.cmp(&b.mark))
    });
    let all = lines.len();
    if all > ask.most {
        keep(&mut lines, ask.most);
    }

    // One loop of each, then as many more as there is room for, by rank.
    let first = lines.iter().filter_map(|l| l.loops.first().copied());
    let mut told: Vec<usize> = first.collect();
    let mut more: Vec<usize> = lines
        .iter()
        .flat_map(|l| l.loops.iter().skip(1).copied())
        .collect();
    more.sort_unstable();
    let room = (ask.told / edges.rows.max(1)).saturating_sub(told.len());
    told.extend(more.into_iter().take(room));
    told.sort_unstable();
    let cycles: Vec<Cycle> = told
        .iter()
        .map(|&l| tell(edges, nodes, loops[l], tallies))
        .collect();
    let families = lines.into_iter().map(|line| {
        let own = line.loops.iter().filter_map(|l| told.binary_search(l).ok());
        let own: Vec<usize> = own.collect();
        let from = parts.partition_point(|p| p.0.1 < line.mark);
        let known = parts[from..]
            .iter()
            .take_while(|p| p.0.1 == line.mark)
            .count();
        let sum = if known > 0 {
            Sum::new(edges.rows, &parts[from..from + known], tallies)
        } else {
            // It touches no array, or there were too many families to add them up:
            // it is then of the loops of it that are told.
            Sum::of_told(edges, own.iter().map(|&c| &cycles[c]), tallies)
        };
        Family {
            mark: line.mark,
            groups: line.groups,
            told: own,
            path: sum.path,
            loops: sum.loops,
            share: sum.share,
            mean: sum.mean,
            score: sum.score,
            sides: sum.sides,
        }
    });
    let families = families.collect();
    Picked {
        families,
        worth: ranks.len(),
        lines: is_counted.then_some(all),
        cycles,
    }
}

/// Leaves the `most` families that say most: those that are kept and the strongest
/// of each group, so that a stock is never shown with nothing that drives it; then
/// those of the loops that lead their group at any row, with the runners up while
/// they are at most half; and the rest by their mean share.
fn keep(lines: &mut Vec<Line>, most: usize) {
    let mut seen: HashSet<u32> = HashSet::new();
    let is_first: Vec<bool> = lines
        .iter()
        .map(|l| l.groups.iter().filter(|g| seen.insert(**g)).count() > 0 || l.is_kept)
        .collect();
    let turn = |i: usize, l: &Line, deep: u8| match l.best {
        _ if is_first[i] => 0,
        best if (1..=deep).contains(&best) => 1,
        _ => 2,
    };
    let count = |deep: u8, turns: usize| {
        let of = lines.iter().enumerate();
        of.filter(|(i, l)| turn(*i, l, deep) <= turns).count()
    };
    let deep = [3, 2].into_iter().find(|&k| count(k, 1) * 2 <= most);
    let deep = deep.unwrap_or(1);
    // How many of each turn there is room for, once those before it have theirs.
    let before = [0, count(deep, 0), count(deep, 1)];
    let mut room = before.map(|before| most.saturating_sub(before));
    let mut i = 0;
    lines.retain(|l| {
        let left = &mut room[turn(i, l, deep)];
        i += 1;
        let stays = *left > 0;
        *left -= usize::from(stays);
        stays
    });
}

/// What the loops of a family are together ([`Family`]).
#[derive(Default)]
struct Sum {
    path: Vec<u32>,
    loops: usize,
    share: Vec<f64>,
    score: Vec<f64>,
    mean: f64,
    sides: (f64, f64),
    /// The largest part it is of any of its groups at a row.
    most: f64,
}

impl Sum {
    fn new(rows: usize, family: &[((u32, u64), Kin)], tallies: &[Tally]) -> Sum {
        // What it adds up to in each group that acts at a row, all of it and what
        // has a plus, and all there is there.
        let at = |t: usize| {
            let of = family.iter().map(move |((g, _), kin)| {
                let total = &tallies[*g as usize].total;
                (kin.total[t], kin.plus[t], total[t])
            });
            of.filter(|(_, _, total)| *total > 0.0)
        };
        let mut sum = Sum {
            path: family[0].1.path.clone(),
            loops: family.iter().map(|p| p.1.loops).sum(),
            share: vec![0.0; rows],
            score: vec![0.0; rows],
            ..Sum::default()
        };
        let mut acting = 0;
        for t in 0..rows {
            let defined = at(t).filter(|(own, _, total)| !(own / total).is_nan());
            let (mut n, mut up, mut all) = (0, 0.0, 0.0);
            for (own, plus, total) in defined {
                (n, up, all) = (n + 1, up + plus / total, all + own / total);
                sum.score[t] += own;
                sum.most = sum.most.max(own / total);
            }
            if n == 0 {
                continue;
            }
            let (up, all) = (up / f64::from(n), all / f64::from(n));
            sum.sides = (sum.sides.0 + up, sum.sides.1 + (all - up));
            (sum.mean, acting) = (sum.mean + all, acting + 1);
            let sign = if up >= all - up { 1.0 } else { -1.0 };
            (sum.share[t], sum.score[t]) = (sign * all, sign * sum.score[t] / f64::from(n));
        }
        sum.mean /= f64::from(acting.max(1));
        sum
    }

    /// Of loops that were not added up as they were seen.
    fn of_told<'a>(
        edges: &Edges,
        cycles: impl Iterator<Item = &'a Cycle>,
        tallies: &[Tally],
    ) -> Sum {
        let mut all: Vec<&Cycle> = cycles.collect();
        if let [one] = all[..]
            && !edges.mark_of(&one.path).1
        {
            return Sum {
                path: one.path.clone(),
                loops: 1,
                share: one.share.clone(),
                score: one.score.clone(),
                mean: one.mean,
                sides: sides(&one.share),
                most: 0.0,
            };
        }
        all.sort_by_key(|c| c.group);
        let kin = all.chunk_by(|a, b| a.group == b.group).map(|of| {
            let mut kin = Kin::default();
            for c in of {
                kin.add(edges.rows, &c.path, 0, &c.score);
            }
            ((of[0].group, 0), kin)
        });
        Sum::new(edges.rows, &kin.collect::<Vec<_>>(), tallies)
    }
}

fn tell(edges: &Edges, nodes: &[Node], path: &[u32], tallies: &[Tally]) -> Cycle {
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
