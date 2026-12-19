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

use std::collections::BTreeMap;

use super::reader::{Scored, mark, scores};
use super::written_out::{given, scored_as_written};
use super::*;
use crate::loops::LoopSearch;

/// A way from one variable to another: a link, or the strongest through what is
/// between them at each step.
struct Way {
    from: usize,
    to: usize,
    score: Vec<f64>,
}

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

/// The ways between variables, those through nodes that nobody wrote being one
/// for each lot of them that touch.
fn ways(s: &Scored) -> Vec<Way> {
    let (n, all) = (s.names.len(), s.stocks.len());
    let active: Vec<_> = s
        .links
        .iter()
        .filter(|l| l.score.iter().any(|&v| acts(v)))
        .collect();
    let hidden = |v: usize| v >= n;
    let between = active.iter().filter(|l| hidden(l.from) && hidden(l.to));
    let both: Vec<(usize, usize)> = between
        .flat_map(|l| [(l.from, l.to), (l.to, l.from)])
        .collect();
    let touch = reached(all, &both);
    // The first of those that a node touches stands for all of them.
    let part = |v: usize| (n..all).find(|&w| w == v || touch[v][w]).unwrap_or(v);
    let mut out: Vec<Way> = Vec::new();
    let mut through: BTreeMap<(usize, usize, usize), Vec<f64>> = BTreeMap::new();
    for l in active.iter().filter(|l| !hidden(l.from)) {
        if !hidden(l.to) {
            out.push(Way {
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
                for (best, score) in best.iter_mut().zip(score) {
                    if score.abs() > best.abs() {
                        *best = score;
                    }
                }
            }
        }
    }
    for ((from, to, p), score) in through {
        // A variable that reads what it was, or a stock it is smoothed into.
        let holds = s.stocks[from] || (n..all).any(|v| s.stocks[v] && part(v) == p);
        if (from != to || holds) && score.iter().any(|&v| acts(v)) {
            out.push(Way { from, to, score });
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
fn by_definition(s: &Scored) -> Option<Vec<Told>> {
    let ways = ways(s);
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

fn turned(mut names: Vec<String>) -> Vec<String> {
    let at = |i: usize| names[i..].iter().chain(&names[..i]).collect::<Vec<_>>();
    let least = (0..names.len()).min_by(|&a, &b| at(a).cmp(&at(b)));
    names.rotate_left(least.unwrap_or(0));
    names
}

/// Holds the loops of a model to the definition. Says how many there are, if it
/// is one that can be held to it.
fn check(seed: u64) -> Option<usize> {
    let (arrays, written_out) = scored_as_written(seed)?;
    let (compiled, specs) = compile(&arrays, Limits::default()).ok()?;
    let mut run = Run::new(compiled, specs).unwrap();
    let (at, given) = given(seed);
    run.to_step(at as f64).unwrap();
    for (name, value) in given {
        let name = if *name == "c_b" { "c[b]" } else { *name };
        run.set(place(&run, name), *value);
    }
    run.to_end().unwrap();
    let mut search = LoopSearch::of_run_untrimmed(&run.history()).unwrap();
    assert!(search.advance(u64::MAX));
    let ours = search.finish(&[]);
    let mut scored = scores(&written_out, (at, given));
    // One that does not move is told by its structure.
    let theirs = by_definition(&scored).filter(|_| !ours.structure)?;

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
    let some = |of: &[f64]| at_clear(of).iter().any(|s| s.abs() > 1e-12);
    let name = |s: &crate::loops::Step| s.name.replace(['[', ','], "_").replace(']', "");
    let mut left: Vec<usize> = (0..ours.loops.len()).collect();
    left.retain(|&i| some(&ours.loops[i].score));
    let fail = |what: String| -> ! { panic!("seed {seed}: {what}\n{arrays}\n{written_out}") };
    // Each loop by the definition with the one here that it is.
    let mut same: Vec<(&Told, usize)> = Vec::new();
    for told in theirs.iter().filter(|t| some(&t.score)) {
        let score = at_clear(&told.score);
        let far = |i: usize| {
            let of = at_clear(&ours.loops[i].score);
            let apart = |(a, b): (&f64, &f64)| {
                let near = a == b || (a - b).abs() <= 1e-5 * b.abs().max(1e-3);
                if near { 0.0 } else { (a - b).abs() }
            };
            of.iter().zip(&score).map(apart).fold(0.0, f64::max)
        };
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

    // Loops that act together are of one group, and those of one group are of
    // variables that feed each other. Between the two it can go either way: an
    // equation that is taken apart does not read what an element of it never
    // takes.
    let nodes = scored.stocks.len();
    let links = |all: bool| -> Vec<(usize, usize)> {
        let of = scored.links.iter();
        let some = of.filter(|l| all || l.score.iter().any(|&v| acts(v)));
        some.map(|l| (l.from, l.to)).collect()
    };
    let (most, least) = (reached(nodes, &links(true)), reached(nodes, &links(false)));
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
