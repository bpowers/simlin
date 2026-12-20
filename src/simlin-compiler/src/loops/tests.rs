// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The search by itself, on links that no model stands behind.

use super::choose::{Cycle, Found};
use super::edges::{Edges, Node, Of};
use super::report::LoopSearch;
use super::search::{Ask, Search};
use crate::tests::ready;
use crate::tests::written_out::Random;

/// Every simple cycle, by trying every path, as the numbers of its links from
/// one that leaves the least of its nodes.
fn every(n: usize, ends: &[(u32, u32)]) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    for root in 0..n as u32 {
        let mut todo: Vec<(u32, Vec<usize>)> = vec![(root, Vec::new())];
        while let Some((at, path)) = todo.pop() {
            for (e, &(_, to)) in ends.iter().enumerate().filter(|(_, x)| x.0 == at) {
                let passed = path.iter().any(|&p| ends[p].0 == to);
                let path = [&path[..], &[e]].concat();
                if to == root {
                    out.push(path);
                } else if to > root && !passed {
                    todo.push((to, path));
                }
            }
        }
    }
    out
}

fn nodes(n: usize) -> Vec<Node> {
    let node = |variable| Node {
        variable,
        shown: true,
        hidden: false,
        named: false,
        stock: true,
        element: false,
        group: 0,
    };
    (0..n as u32).map(node).collect()
}

fn find(edges: Edges, nodes: &[Node], kept: &[Vec<u32>], ask: Ask) -> Found {
    let mut search = Search::new(edges, nodes, ask);
    assert!(search.advance(u64::MAX));
    search.finish(kept)
}

/// Links among `n` nodes, some of them side by side, each acting at some of
/// `rows` rows: with their ends and what each scores.
fn random(
    r: &mut Random,
    n: usize,
    links: usize,
    rows: usize,
) -> (Edges, Vec<(u32, u32)>, Vec<Vec<f64>>) {
    let (mut edges, mut ends, mut series) = (Edges::new(rows, false), Vec::new(), Vec::new());
    while ends.len() < links {
        let (a, b) = (r.below(n) as u32, r.below(n) as u32);
        let mut score = |t: usize| {
            if t > 0 && !r.one_in(3) {
                r.below(2000) as f64 / 500.0 - 2.0
            } else {
                0.0
            }
        };
        let s: Vec<f64> = (0..rows).map(&mut score).collect();
        let of = Of::Link(ends.len() as u32);
        if a != b && edges.push(a, b, of, s.iter().copied()).is_some() {
            ends.push((a, b));
            series.push(s);
        }
    }
    (edges, ends, series)
}

/// The links of a cycle that was told, turned as `every` has them.
fn links_of(found: &Found, c: &Cycle, ends: &[(u32, u32)]) -> Vec<usize> {
    let mut out = Vec::new();
    found.edges.unfold(&c.path, &mut out);
    let link = |e: &u32| match found.edges.of[*e as usize] {
        Of::Link(l) => l as usize,
        of => panic!("{of:?} is no link"),
    };
    let mut links: Vec<usize> = out.iter().map(link).collect();
    let least = (0..links.len()).min_by_key(|&i| ends[links[i]].0);
    links.rotate_left(least.unwrap_or(0));
    links
}

#[test]
fn the_search_finds_what_trying_every_path_finds() {
    let mut r = Random(7);
    let mut seen = 0;
    for round in 0..300 {
        let n = 3 + round % 6;
        // Past 64 rows the rows that a link acts at take more than one word.
        let rows = if round % 10 == 0 { 70 } else { 5 };
        let (edges, ends, series) = random(&mut r, n, 2 * n + round % 5, rows);
        let score = |c: &[usize], t: usize| c.iter().map(|&e| series[e][t]).product::<f64>();
        let all = every(n, &ends);
        let acts = |c: &&Vec<usize>| (1..rows).any(|t| score(c, t) != 0.0);
        let acted: Vec<&Vec<usize>> = all.iter().filter(acts).collect();
        let total = |t: usize| acted.iter().map(|c| score(c, t).abs()).sum::<f64>();
        let total: Vec<f64> = (0..rows).map(total).collect();
        let is_worth = |c: &Vec<usize>| {
            (1..rows).any(|t| total[t] > 0.0 && score(c, t).abs() >= 0.001 * total[t])
        };
        let mut want: Vec<Vec<usize>> = Vec::new();
        want.extend(acted.iter().filter(|c| is_worth(c)).map(|c| c.to_vec()));
        // Done in pieces, or all at once.
        let ask = Ask {
            most: usize::MAX,
            ..Ask::default()
        };
        let mut search = Search::new(edges, &nodes(n), ask);
        while !search.advance(if round % 2 == 0 { 50 } else { u64::MAX }) {}
        let found = search.finish(&[]);
        assert!(found.complete);
        assert_eq!(found.found, acted.len());
        let mut got: Vec<Vec<usize>> = Vec::new();
        for c in &found.cycles {
            let links = links_of(&found, c, &ends);
            for (t, total) in total.iter().enumerate() {
                let share = if *total == 0.0 {
                    0.0
                } else {
                    score(&links, t) / total
                };
                assert!((c.share[t] - share).abs() < 1e-12, "{} {share}", c.share[t]);
            }
            got.push(links);
        }
        got.sort();
        want.sort();
        assert_eq!(got, want);
        seen += found.found;
    }
    assert!(seen > 2000, "{seen} cycles seen");
}

/// With too little work to see all there is, what is told is a part of it with
/// the scores it has, each once, and nearly always the loop that leads at a row.
#[test]
fn a_search_that_is_cut_short_finds_the_strongest() {
    let (mut led, mut right) = (0, 0);
    for seed in 1..=4 {
        let graph = || random(&mut Random(seed), 9, 80, 6);
        let ends = graph().1;
        let ask = Ask {
            most: usize::MAX,
            worth: 0.0,
            ..Ask::default()
        };
        let short = Ask {
            work: 60_000,
            ..ask
        };
        let [whole, part] = [ask, short].map(|ask| find(graph().0, &nodes(9), &[], ask));
        assert!(whole.complete && !part.complete && part.found * 2 < whole.found);
        let scores = |found: &Found| -> Vec<(Vec<usize>, Vec<f64>)> {
            let told = found.cycles.iter();
            let mut all: Vec<_> = told
                .map(|c| (links_of(found, c, &ends), c.score.clone()))
                .collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        };
        let (whole, part) = (scores(&whole), scores(&part));
        assert!(
            part.windows(2).all(|w| w[0].0 != w[1].0),
            "one is told twice"
        );
        for (links, score) in &part {
            let same = whole.binary_search_by(|w| w.0.cmp(links));
            let same = &whole[same.expect("it is a loop")].1;
            let near = score
                .iter()
                .zip(same)
                .all(|(a, b)| (a - b).abs() <= 1e-9 * b.abs());
            assert!(near, "{score:?} {same:?}");
        }
        for t in 1..6 {
            let lead =
                |of: &[(Vec<usize>, Vec<f64>)]| of.iter().map(|c| c.1[t].abs()).fold(0.0, f64::max);
            led += 1;
            right += usize::from(lead(&part) >= lead(&whole) * (1.0 - 1e-9));
        }
    }
    assert!(right * 10 >= led * 9, "right {right} times of {led}");
}

/// `n` nodes each linked to every other have more cycles than can be counted.
#[test]
fn a_search_that_is_too_much_stops_and_says_so() {
    let n = 30;
    let all = |rows: usize| {
        let mut edges = Edges::new(rows, false);
        for (a, b) in (0..n).flat_map(|a| (0..n).map(move |b| (a, b))) {
            if a != b {
                edges.push(a, b, Of::Link(0), (0..rows).map(|t| t.min(1) as f64));
            }
        }
        edges
    };
    let nodes = nodes(n as usize);
    let little = Ask {
        work: 1_000_000,
        ..Ask::default()
    };
    let few = Ask {
        kept: 10_000,
        ..little
    };
    for ask in [little, few] {
        let found = find(all(10), &nodes, &[], ask);
        assert!(!found.complete && found.found > 0);
    }
    // Stopped by whoever asked, in the first part of it or the second.
    for work in [100_000, 1_500_000] {
        let mut search = Search::new(all(10), &nodes, little);
        assert!(!search.advance(work));
        let found = search.finish(&[]);
        assert!(!found.complete && found.found > 0);
    }
}

/// A variable that reads a smooth of itself is a loop, through the smooth's stock;
/// one that reads itself a step ago is the same shape and is not.
#[test]
fn a_node_back_to_itself_is_a_loop_if_it_holds_something() {
    for (stock, loops) in [(true, 1), (false, 0)] {
        let mut edges = Edges::new(3, false);
        edges.push(0, 1, Of::Link(0), [0.0, -1.0, -1.0].into_iter());
        edges.push(1, 0, Of::Link(1), [0.0, 1.0, 1.0].into_iter());
        let mut nodes = nodes(2);
        nodes[0].stock = false;
        nodes[1] = Node {
            shown: false,
            hidden: true,
            stock,
            ..nodes[1]
        };
        assert_eq!(find(edges, &nodes, &[], Ask::default()).found, loops);
    }
}

/// Under a cap the loop that leads at a row is told though its mean is small,
/// and so is one that the model has a name for.
#[test]
fn the_loop_that_leads_at_a_row_keeps_its_place() {
    // Ten loops through node 0; the first and the last act only at a row each, where
    // each is nearly all there is, whichever of the others was seen before it.
    let mut edges = Edges::new(20, false);
    for k in 1..=10u32 {
        let score = move |t: usize| match t {
            0 => 0.0,
            5 if k == 10 => 1000.0,
            7 if k == 1 => 1000.0,
            _ if k == 1 || k == 10 => 0.0,
            _ => f64::from(k),
        };
        edges.push(0, k, Of::Link(2 * k), (0..20).map(score));
        edges.push(k, 0, Of::Link(2 * k + 1), (0..20).map(|_| 1.0));
    }
    let ask = Ask {
        most: 4,
        ..Ask::default()
    };
    // Named by its variables, whichever comes first.
    let found = find(edges, &nodes(11), &[vec![2, 0]], ask);
    assert_eq!((found.found, found.worth, found.cycles.len()), (10, 10, 4));
    let has = |what: &dyn Fn(&Cycle) -> bool| found.cycles.iter().any(what);
    assert!(has(&|c| c.share[5] > 0.9) && has(&|c| c.share[7] > 0.9));
    assert!(has(&|c| c.score[1] == 2.0) && has(&|c| c.score[1] == 9.0));
}

/// Past the limit on what is held for them, families are of the loops told,
/// which here are all there are.
#[test]
fn families_that_are_too_many_to_add_up_are_of_the_loops_told() {
    let mut run = ready(
        "dim R = a b c\nrun 0 to 5 by 1\nstock pop[R] = 10 + grow - fall\ngrow[R] = 0.1 * pop\nfall[R] = 0.001 * pop * all\nall = SUM(pop[*])\nstock s = 5 + f\nf = 0.2 * s",
    );
    run.to_end().unwrap();
    let of = |families: usize| {
        let ask = Ask {
            families,
            ..Ask::default()
        };
        let mut search = LoopSearch::of_run_within(&run.history(), ask).unwrap();
        assert!(search.advance(u64::MAX));
        search.finish(&[]).families
    };
    let (added, told) = (of(1_000_000), of(0));
    assert_eq!(added.len(), 4);
    assert_eq!(added.len(), told.len());
    for (a, b) in added.iter().zip(&told) {
        assert_eq!((a.id, a.loops, a.sign), (b.id, b.loops, b.sign));
        assert!((a.mean - b.mean).abs() < 1e-12);
    }
}

/// Each row is a loop with its share at each step, and what is wanted is who leads
/// from which step to which, and by how much on average.
#[test]
fn who_leads_and_when() {
    type Want = (usize, usize, &'static [usize], f64);
    let rows: [(&[&[f64]], &[Want]); 9] = [
        // Nothing goes on at the start.
        (&[&[0.0, 1.0, 1.0]], &[(1, 2, &[0], 1.0)]),
        // One is enough where it is half, and as many as it takes where not.
        (
            &[&[0.5, 0.4], &[0.3, 0.3], &[0.2, 0.3]],
            &[(0, 0, &[0], 0.5), (1, 1, &[0, 1], 0.7)],
        ),
        // One sign wins by its sum, and a tie goes to the plus.
        (
            &[&[-0.4, -0.5], &[0.35, 0.5], &[0.25, 0.0]],
            &[(0, 0, &[1, 2], 0.6), (1, 1, &[1], 0.5)],
        ),
        // The same loops in another order are the same.
        (
            &[&[0.4, 0.3], &[0.3, 0.4], &[-0.3, -0.3]],
            &[(0, 1, &[0, 1], 0.7)],
        ),
        // Two that are equal but for their last bits do not take turns, whatever
        // their signs.
        (
            &[&[0.5, 0.5 - 1e-13], &[-0.5, -0.5 - 1e-13]],
            &[(0, 1, &[0], 0.5)],
        ),
        (
            &[&[0.5, 0.5 - 1e-13], &[0.5, 0.5 + 1e-13]],
            &[(0, 1, &[0], 0.5)],
        ),
        // Half is enough.
        (&[&[0.5, 0.5]], &[(0, 1, &[0], 0.5)]),
        // Nobody leads where all that is told is less than half, and what comes
        // after begins again.
        (&[&[0.6, 0.2, 0.6]], &[(0, 0, &[0], 0.6), (2, 2, &[0], 0.6)]),
        // What is no number is nothing.
        (&[&[f64::NAN, 0.2], &[0.9, 0.8]], &[(0, 1, &[1], 0.85)]),
    ];
    for (shares, want) in rows {
        let shares: Vec<(usize, &[f64])> = shares.iter().copied().enumerate().collect();
        let got = super::periods(&shares);
        let is = |(p, w): (&super::Period, &Want)| {
            (p.first, p.last, &p.loops[..]) == (w.0, w.1, w.2) && (p.share - w.3).abs() < 1e-9
        };
        let same = got.len() == want.len() && got.iter().zip(want).all(is);
        assert!(same, "{shares:?}: {got:?}");
    }
}

/// A sign is what 99 parts of 100 are.
#[test]
fn a_sign_is_what_nearly_all_of_it_is() {
    use super::Sign::*;
    for (plus, minus, want, confidence) in [
        (2.0, 0.0, Plus, 1.0),
        (0.0, 2.0, Minus, 1.0),
        (0.0, 0.0, None, 0.0),
        (199.0, 1.0, MostlyPlus, 0.99),
        (1.0, 199.0, MostlyMinus, 0.99),
        (198.0, 2.0, Mixed, 0.98),
        (2.0, 198.0, Mixed, 0.98),
        (1.0, 1.0, Mixed, 0.0),
    ] {
        let (sign, sure) = super::report::sign((plus, minus));
        assert_eq!(sign, want, "{plus} and {minus}");
        assert!((sure - confidence).abs() < 1e-12, "{sure}");
    }
}
