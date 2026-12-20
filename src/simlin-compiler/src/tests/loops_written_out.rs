// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The loops of random models with arrays, held to the definition: every score
//! is worked out by brute force over the model written out, by a reader that
//! shares nothing with the crate, and every cycle is found by trying each path.
//!
//! Reductions are variables of their own as it is written out, which is what a
//! loop counts them as. What the definition is of functions with a state is in
//! `reader`: what a `PREVIOUS` takes is a node, and a smooth is a step.

use std::collections::{BTreeMap, BTreeSet};

use super::many_conveyors::Maker;
use super::reader::{Link, Scored, mark, scores};
use super::written_out::{given, scored_as_written};
use super::*;
use crate::loops::{Family, Loop, LoopSearch, Loops, Sign, links};
use crate::run::History;

fn acts(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

fn times(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a * b).collect()
}

/// Which others each node is linked to, both ways or one, and back.
fn reached(n: usize, links: &[(usize, usize)]) -> Vec<Vec<bool>> {
    let mut reach = vec![vec![false; n]; n];
    links.iter().for_each(|&(a, b)| reach[a][b] = true);
    for k in 0..n {
        for a in (0..n).filter(|&a| a != k) {
            if reach[a][k] {
                for b in 0..n {
                    reach[a][b] |= reach[k][b];
                }
            }
        }
    }
    reach
}

/// The links between nodes that are not `hidden`, with the strongest way at each
/// step through the hidden ones as one for each lot of them that touch. Of two that are
/// as strong and go opposite ways either is the strongest, and the step is not `clear`.
fn ways(s: &mut Scored, hidden: &dyn Fn(usize) -> bool) -> Vec<Link> {
    let (links, stocks) = (&s.links, &s.stocks);
    let all = stocks.len();
    let active: Vec<_> = links
        .iter()
        .filter(|l| l.score.iter().any(|&v| acts(v)))
        .collect();
    let between = active.iter().filter(|l| hidden(l.from) && hidden(l.to));
    let both: Vec<(usize, usize)> = between
        .flat_map(|l| [(l.from, l.to), (l.to, l.from)])
        .collect();
    let touch = reached(all, &both);
    // The first of those that a node touches stands for all of them.
    let part = |v: usize| (0..all).find(|&w| w == v || touch[v][w]).unwrap_or(v);
    let mut out: Vec<Link> = Vec::new();
    let mut through: BTreeMap<(usize, usize, usize), Vec<f64>> = BTreeMap::new();
    for l in active.iter().filter(|l| !hidden(l.from)) {
        if !hidden(l.to) {
            out.push(Link {
                from: l.from,
                to: l.to,
                score: l.score.clone(),
            });
            continue;
        }
        let mut todo = vec![(l.to, vec![l.to], l.score.clone())];
        while let Some((at, passed, so_far)) = todo.pop() {
            for next in active
                .iter()
                .filter(|m| m.from == at && !passed.contains(&m.to))
            {
                let score = times(&so_far, &next.score);
                if hidden(next.to) {
                    todo.push((next.to, [&passed[..], &[next.to]].concat(), score));
                    continue;
                }
                let key = (l.from, next.to, part(l.to));
                let best = through.entry(key).or_insert_with(|| vec![0.0; score.len()]);
                for ((best, score), clear) in best.iter_mut().zip(score).zip(&mut s.clear) {
                    if acts(score) && (score + *best).abs() <= 1e-9 * score.abs() {
                        *clear = false;
                    }
                    if score.abs() > best.abs() {
                        *best = score;
                    }
                }
            }
        }
    }
    for ((from, to, p), score) in through {
        // A variable that reads what it was, or a stock it is smoothed into.
        let is_of_lot = |v: usize| hidden(v) && part(v) == p;
        let holds = stocks[from] || (0..all).any(|v| stocks[v] && is_of_lot(v));
        if (from != to || holds) && score.iter().any(|&v| acts(v)) {
            out.push(Link { from, to, score });
        }
    }
    out
}

/// A loop: the names of its variables from the least, a node on it, and its
/// score at each step.
struct Told {
    names: Vec<String>,
    node: usize,
    score: Vec<f64>,
}

/// Every loop by the definition, or nothing where there are too many to try.
fn by_definition(s: &mut Scored) -> Option<Vec<Told>> {
    let n = s.names.len();
    let ways = ways(s, &|v| v >= n);
    let mut found: Vec<Told> = Vec::new();
    for root in 0..s.names.len() {
        let mut todo = vec![(root, vec![root], vec![1.0; s.clear.len()])];
        while let Some((at, passed, so_far)) = todo.pop() {
            for w in ways.iter().filter(|w| w.from == at && w.to >= root) {
                let score = times(&so_far, &w.score);
                if !score.iter().any(|&v| acts(v)) {
                    continue;
                }
                if w.to == root {
                    let names = passed.iter().map(|&v| s.names[v].clone());
                    let shown = names.filter(|name| !name.starts_with("node_"));
                    found.push(Told {
                        names: turned(shown.collect()),
                        node: root,
                        score,
                    });
                } else if !passed.contains(&w.to) {
                    todo.push((w.to, [&passed[..], &[w.to]].concat(), score));
                }
                if found.len() + todo.len() > 3000 {
                    return None;
                }
            }
        }
    }
    Some(found)
}

/// The links between variables with all their elements: what those of the one
/// make of an element of the other together, by every way through the reductions
/// of its equation, on average over the elements that any variable makes something
/// of.
fn between_variables(s: &mut Scored, run: &Run) -> BTreeMap<(String, String), Vec<f64>> {
    let (n, steps) = (s.names.len(), s.clear.len());
    let links = ways(s, &|v| v >= n);
    // What an element is written out as, and what it is an element of.
    let written = |name: &str| name.replace(['[', ','], "_").replace(']', "");
    let of: BTreeMap<String, String> = run
        .compiled()
        .values()
        .into_iter()
        .map(|(name, _)| {
            let variable = name.split('[').next().unwrap_or(&name).to_string();
            (written(&name), variable)
        })
        .collect();
    let is_node = |v: usize| s.names[v].starts_with("node_");
    // By the source, and the element: the sum of what there is and of its size.
    let mut made: BTreeMap<(&String, usize), Vec<(f64, f64)>> = BTreeMap::new();
    let mut todo: Vec<(usize, usize, Vec<f64>)> = links
        .iter()
        .filter(|l| !is_node(l.from))
        .map(|l| (l.from, l.to, l.score.clone()))
        .collect();
    while let Some((from, at, score)) = todo.pop() {
        if is_node(at) {
            let on = links.iter().filter(|l| l.from == at);
            todo.extend(on.map(|l| (from, l.to, times(&score, &l.score))));
        } else if from != at {
            let sums = made.entry((&of[&s.names[from]], at));
            let sums = sums.or_insert_with(|| vec![(0.0, 0.0); steps]);
            for ((sum, size), s) in sums.iter_mut().zip(&score).filter(|(_, s)| acts(**s)) {
                (*sum, *size) = (*sum + s, *size + s.abs());
            }
        }
    }
    let net = |(sum, size): &(f64, f64)| {
        if sum.abs() > 1e-9 * size.min(f64::MAX) {
            *sum
        } else {
            0.0
        }
    };
    let mut acting: BTreeMap<&String, Vec<BTreeSet<usize>>> = BTreeMap::new();
    for ((_, to), sums) in &made {
        let of = acting.entry(&of[&s.names[*to]]);
        let of = of.or_insert_with(|| vec![BTreeSet::new(); steps]);
        for (of, _) in of.iter_mut().zip(sums).filter(|(_, s)| net(s) != 0.0) {
            of.insert(*to);
        }
    }
    let mut out: BTreeMap<(String, String), Vec<f64>> = BTreeMap::new();
    for ((from, to), sums) in &made {
        let to = &of[&s.names[*to]];
        let link = out.entry((from.to_string(), to.clone()));
        let link = link.or_insert_with(|| vec![0.0; steps]);
        for (t, s) in sums.iter().enumerate().filter(|(_, s)| net(s) != 0.0) {
            link[t] += net(s) / acting[to][t].len() as f64;
        }
    }
    out
}

/// How far two series are from each other, or 0 where that may be rounding.
fn apart(a: &[f64], b: &[f64]) -> f64 {
    let apart = |(a, b): (&f64, &f64)| {
        let near = a == b || (a - b).abs() <= 1e-5 * b.abs().max(1e-3);
        if near { 0.0 } else { (a - b).abs() }
    };
    a.iter().zip(b).map(apart).fold(0.0, f64::max)
}

fn turned(mut names: Vec<String>) -> Vec<String> {
    let at = |i: usize| names[i..].iter().chain(&names[..i]).collect::<Vec<_>>();
    let least = (0..names.len()).min_by(|&a, &b| at(a).cmp(&at(b)));
    names.rotate_left(least.unwrap_or(0));
    names
}

/// Whether what is said of a family is what its loops say, and the most important
/// come first: with every loop told, and each share a number.
fn adds_up(told: &Loops) -> Result<(), String> {
    type Of = fn(&Loop) -> &Vec<f64>;
    fn share(l: &Loop) -> &Vec<f64> {
        &l.share
    }
    fn score(l: &Loop) -> &Vec<f64> {
        &l.score
    }
    let all = told
        .loops
        .iter()
        .flat_map(|l| l.score.iter().chain(&l.share));
    if !all.clone().all(|v| v.is_finite()) {
        return Ok(());
    }
    let rows = told.times.len();
    let of_group = |g: usize| told.loops.iter().filter(move |l| l.group == g);
    let acts: Vec<Vec<bool>> = (0..told.groups.len())
        .map(|g| {
            (0..rows)
                .map(|t| of_group(g).any(|l| l.share[t] != 0.0))
                .collect()
        })
        .collect();
    let mean = |of: &dyn Fn(usize) -> Option<f64>| {
        let some: Vec<f64> = (0..rows).filter_map(of).collect();
        some.iter().sum::<f64>() / some.len().max(1) as f64
    };
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (1.0 + b.abs());
    for l in &told.loops {
        let own = mean(&|t| acts[l.group][t].then(|| l.share[t].abs()));
        let company = of_group(l.group).count() > 1;
        if !near(l.mean, own) || l.competes != company {
            return Err(format!("{own} is the mean of {l:?}"));
        }
    }
    for (i, f) in told.families.iter().enumerate() {
        let own: Vec<&Loop> = f.told.iter().map(|&l| &told.loops[l]).collect();
        if own.len() != f.loops || own.iter().any(|l| l.family != i) || !f.told.is_sorted() {
            return Err(format!("{f:?} has {own:?}"));
        }
        // Of those of its groups that act, each measured by itself.
        let at = |t: usize, of: Of| {
            let acting = f.groups.iter().filter(|&&g| acts[g][t]).count();
            let sum: f64 = own.iter().map(|l| of(l)[t].abs()).sum();
            (acting > 0).then(|| sum / acting as f64)
        };
        for t in 0..rows {
            let up: f64 = own.iter().map(|l| l.share[t]).sum();
            for (told, of) in [(&f.share, share as Of), (&f.score, score as Of)] {
                let own = at(t, of).unwrap_or(0.0);
                let is_side = up.abs() < 1e-9 || told[t] * up >= 0.0;
                if !near(told[t].abs(), own) || !is_side {
                    return Err(format!("{own} is at {t} what {f:?} is"));
                }
            }
        }
        let own = mean(&|t| at(t, share));
        if !near(f.mean, own) {
            return Err(format!("{own} is the mean of {f:?}"));
        }
    }
    let competes = |f: &Family| {
        let all: usize = f.groups.iter().map(|&g| told.groups[g].loops).sum();
        all > f.loops
    };
    let families = told.families.iter().map(|f| (competes(f), f.mean));
    let loops = told.loops.iter().map(|l| (l.competes, l.mean));
    let is_ordered = |of: Vec<(bool, f64)>| {
        let has_company = of.partition_point(|(competes, _)| *competes);
        let (with, alone) = of.split_at(has_company);
        let falls = |of: &[(bool, f64)]| of.is_sorted_by(|a, b| a.1 >= b.1);
        falls(with) && falls(alone) && alone.iter().all(|(competes, _)| !competes)
    };
    if !is_ordered(families.collect()) || !is_ordered(loops.collect()) {
        return Err("they are in another order".to_string());
    }
    Ok(())
}

/// Holds the loops of a random model to the definition. Says how many there are, if
/// it is one that can be held to it.
fn check(seed: u64) -> Option<usize> {
    let (arrays, written_out) = scored_as_written(seed)?;
    // Whether an equation is one or taken apart is nothing that shows.
    let limits = if seed.is_multiple_of(2) {
        in_parts()
    } else {
        Limits::default()
    };
    let (compiled, specs) = compile(&arrays, limits).ok()?;
    let mut run = Run::new(compiled, specs).unwrap();
    let (at, given) = given(seed);
    run.to_step(at as f64).unwrap();
    for (name, value) in given {
        let name = if *name == "c_b" { "c[b]" } else { *name };
        run.set(place(&run, name), *value);
    }
    run.to_end().unwrap();
    held(seed, (&arrays, &written_out), &run, (at, given), 1e-12)
}

/// Holds the loops of a run to those of its model by the definition, given it with
/// its arrays and without. A score below `least` may come of rounding.
fn held(
    seed: u64,
    (arrays, written_out): (&str, &str),
    run: &Run,
    given: (usize, &[(&str, f64)]),
    least: f64,
) -> Option<usize> {
    let mut search = LoopSearch::of_run_untrimmed(&run.history()).unwrap();
    assert!(search.advance(u64::MAX));
    let ours = search.finish(&[]);
    let mut scored = scores(written_out, given);
    // One that does not move is told by its structure.
    let theirs = by_definition(&mut scored).filter(|_| !ours.structure)?;

    // Where a change may be no more than rounding, whether it is nothing depends
    // on the order that numbers are added in.
    for (_, at) in run.compiled().values() {
        mark(&run.series(at).collect::<Vec<f64>>(), &mut scored.clear);
    }
    let clear: Vec<usize> = (0..scored.clear.len())
        .filter(|&t| scored.clear[t])
        .collect();
    // What is no number says nothing, as what does not act.
    let number = |v: f64| if v.is_nan() { 0.0 } else { v };
    let at_clear = |of: &[f64]| -> Vec<f64> { clear.iter().map(|&t| number(of[t])).collect() };
    let some = |of: &[f64]| at_clear(of).iter().any(|s| s.abs() > least);
    let name = |s: &crate::loops::Step| s.name.replace(['[', ','], "_").replace(']', "");
    let mut left: Vec<usize> = (0..ours.loops.len()).collect();
    left.retain(|&i| some(&ours.loops[i].score));
    let fail = |what: String| -> ! { panic!("seed {seed}: {what}\n{arrays}\n{written_out}") };
    adds_up(&ours).unwrap_or_else(|what| fail(what));
    // Each loop by the definition with the one here that it is.
    let mut same: Vec<(&Told, usize)> = Vec::new();
    for told in theirs.iter().filter(|t| some(&t.score)) {
        let score = at_clear(&told.score);
        let far = |i: usize| apart(&at_clear(&ours.loops[i].score), &score);
        let like = |i: &usize| {
            let names = ours.loops[*i].chain.iter().map(name).collect();
            turned(names) == told.names
        };
        let nearest = left
            .iter()
            .copied()
            .filter(like)
            .min_by(|&a, &b| far(a).total_cmp(&far(b)));
        match nearest {
            Some(i) if far(i) == 0.0 => {
                left.retain(|&j| j != i);
                same.push((told, i));
            }
            other => {
                let other = other.map(|i| at_clear(&ours.loops[i].score));
                fail(format!("{:?} is {score:?}, and here {other:?}", told.names))
            }
        }
    }
    if let Some(&i) = left.first() {
        fail(format!("there is no {:?}", ours.loops[i]));
    }

    // A sign that the equations settle is the one that every step shows.
    let before = History {
        step: 0,
        ..run.history()
    };
    let shown = links(&run.history()).unwrap().links;
    for (settled, shown) in links(&before).unwrap().links.iter().zip(&shown) {
        let ends = |l: &crate::loops::Link| (l.from.clone(), l.to.clone());
        assert_eq!(ends(settled), ends(shown));
        let is_other = settled.sign != Sign::Mixed && shown.sign != settled.sign;
        if is_other && shown.score.iter().any(|&s| s != 0.0) {
            fail(format!("{settled:?} is settled, and here {shown:?}"));
        }
    }
    // Nor does a run show another sign of a loop than all of its links had there.
    for search in [LoopSearch::of_structure, LoopSearch::of_structure_in_run] {
        let mut structure = search(&run.history()).unwrap();
        assert!(structure.advance(u64::MAX));
        let settled: BTreeMap<u64, Sign> = structure
            .finish(&[])
            .families
            .iter()
            .map(|f| (f.id, f.sign))
            .collect();
        for shown in &ours.families {
            let settled = settled.get(&shown.id).filter(|s| **s != Sign::Mixed);
            if settled.is_some_and(|s| *s != shown.sign) {
                fail(format!("{settled:?} is settled, and here {shown:?}"));
            }
        }
    }

    // The links between variables, whatever the elements.
    let ours_of: BTreeMap<(String, String), Vec<f64>> = shown
        .into_iter()
        .map(|l| ((l.from, l.to), at_clear(&l.score)))
        .collect();
    let mut theirs_of = between_variables(&mut scored, run);
    theirs_of.retain(|_, score| some(score));
    let either: BTreeSet<_> = ours_of.keys().chain(theirs_of.keys()).collect();
    for name in either {
        let nothing = || vec![0.0; clear.len()];
        let ours = ours_of.get(name).cloned().unwrap_or_else(nothing);
        let theirs = theirs_of.get(name).map_or_else(nothing, |s| at_clear(s));
        if apart(&ours, &theirs) != 0.0 {
            fail(format!(
                "the link {name:?} is {theirs:?}, and here {ours:?}"
            ));
        }
    }

    // Loops that act together are of one group, and those of one group are of
    // variables that feed each other. Between the two it can go either way: an
    // equation that is taken apart does not read what an element of it never
    // takes.
    let nodes = scored.stocks.len();
    let ends = |all: bool| -> Vec<(usize, usize)> {
        let of = scored.links.iter();
        let some = of.filter(|l| all || l.score.iter().any(|&v| acts(v)));
        some.map(|l| (l.from, l.to)).collect()
    };
    let (most, least) = (reached(nodes, &ends(true)), reached(nodes, &ends(false)));
    let peers = |r: &Vec<Vec<bool>>, a: usize, b: usize| a == b || r[a][b] && r[b][a];
    let group = |i: usize| ours.loops[i].group;
    for (a, i) in &same {
        for (b, j) in &same {
            let is_one = group(*i) == group(*j);
            if peers(&least, a.node, b.node) && !is_one || is_one && !peers(&most, a.node, b.node) {
                fail(format!(
                    "{:?} and {:?} are of one group, or not",
                    a.names, b.names
                ));
            }
        }
        // A share is of all the loops of the group.
        let size = |v: f64| number(v).abs();
        let of_group: Vec<&Told> = same
            .iter()
            .filter(|(_, j)| group(*j) == group(*i))
            .map(|s| s.0)
            .collect();
        for &t in &clear {
            let total: f64 = of_group.iter().map(|b| size(b.score[t])).sum();
            let (share, want) = (ours.loops[*i].share[t], a.score[t] / total);
            if total > 1e-6 && want.is_finite() && (share - want).abs() > 1e-5 {
                fail(format!(
                    "{:?} is {want} of its group at {t}, and here {share}",
                    a.names
                ));
            }
        }
    }
    Some(same.len())
}

/// The same of a model with conveyors.
fn check_conveyors(seed: u64) -> Option<usize> {
    let (text, run) = conveyors(seed, false);
    held(seed, (&text, &text), &run, (0, &[]), 1e-9)
}

/// A random model with conveyors, and its run.
fn conveyors(seed: u64, has_units: bool) -> (String, Run) {
    let text = Maker::model(seed, true, has_units);
    let (compiled, specs) =
        compile(&text, Limits::default()).unwrap_or_else(|f| panic!("seed {seed}: {f:?}\n{text}"));
    let mut run = Run::new(compiled, specs).unwrap();
    run.to_end().unwrap();
    (text, run)
}

/// Whatever a conveyor keeps, whole units too, no two loops are told by one text, and
/// each has the scores of its links, one after the other.
#[test]
fn no_two_loops_of_conveyors_are_told_alike() {
    let mut count = 0;
    for seed in 1..=100 {
        let (text, run) = conveyors(seed, true);
        let mut search = LoopSearch::of_run_untrimmed(&run.history()).unwrap();
        assert!(search.advance(u64::MAX));
        let told = search.finish(&[]);
        let links = links(&run.history()).unwrap().links;
        let links: BTreeMap<_, _> = links
            .iter()
            .map(|l| ((&l.from[..], &l.to[..]), &l.score))
            .collect();
        let mut seen = BTreeSet::new();
        for l in told.loops.iter().filter(|_| !told.structure) {
            let names: Vec<&str> = l.chain.iter().map(|s| &s.name[..]).collect();
            let next = names.iter().cycle().skip(1);
            let one = vec![1.0; l.score.len()];
            let score = names.iter().zip(next).fold(one, |so_far, (from, to)| {
                let link = links.get(&(*from, *to));
                times(
                    &so_far,
                    link.unwrap_or_else(|| panic!("seed {seed}: {from} {to}\n{text}")),
                )
            });
            let is_one = apart(&l.score, &score) == 0.0;
            assert!(is_one, "seed {seed}: {l:?} is {score:?}\n{text}");
            assert!(seen.insert(names), "seed {seed}: {l:?} twice\n{text}");
            count += 1;
        }
    }
    assert!(count > 200, "{count} loops");
}

#[test]
fn loops_of_conveyors_are_what_the_definition_says() {
    let found: Vec<usize> = (1..=100).filter_map(check_conveyors).collect();
    let loops: usize = found.iter().sum();
    assert!(
        found.len() >= 60 && loops > 200,
        "{} models with {loops} loops were held to the definition",
        found.len()
    );
}

#[test]
#[ignore = "thousands of models; run under the gates profile"]
fn the_loops_of_many_conveyors_are_what_the_definition_says() {
    let found: Vec<usize> = (1..=20_000).filter_map(check_conveyors).collect();
    println!(
        "{} models with {} loops",
        found.len(),
        found.iter().sum::<usize>()
    );
}

#[test]
fn loops_are_what_the_definition_says() {
    let found: Vec<usize> = (1..=400).filter_map(check).collect();
    let loops: usize = found.iter().sum();
    assert!(
        found.len() >= 60 && loops > 200,
        "{} models with {loops} loops were held to the definition",
        found.len()
    );
}

#[test]
#[ignore = "thousands of models; run under the gates profile"]
fn the_loops_of_many_models_are_what_the_definition_says() {
    let found: Vec<usize> = (1..=40_000).filter_map(check).collect();
    println!(
        "{} models with {} loops",
        found.len(),
        found.iter().sum::<usize>()
    );
}
