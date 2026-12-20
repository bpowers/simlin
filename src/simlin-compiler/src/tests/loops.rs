// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a score, a share and a loop are, on small models whose answer can be
//! worked out by hand. `loops_written_out` holds random models to the
//! definition.

use std::collections::{BTreeSet, HashSet};

use super::*;
use crate::loops::{
    Ask, Family, Link, Loop, LoopSearch, Loops, Period, Sign, Unscored, links, links_within,
    periods,
};
use crate::project::ConveyorOption;
use crate::run::History;

/// The whole run of a model.
#[track_caller]
fn history(text: &str) -> History {
    let mut run = ready(text);
    run.to_end().unwrap();
    run.history()
}

#[track_caller]
fn loops_of(history: &History) -> Loops {
    let mut search = LoopSearch::of_run(history).unwrap();
    assert!(search.advance(u64::MAX));
    search.finish(&[])
}

#[track_caller]
pub fn loops(text: &str) -> Loops {
    loops_of(&history(text))
}

#[track_caller]
pub fn link(text: &str, from: &str, to: &str) -> Link {
    let all = links(&history(text)).unwrap();
    let found = all
        .links
        .into_iter()
        .find(|l| (&l.from[..], &l.to[..]) == (from, to));
    found.unwrap_or_else(|| panic!("no link from {from} to {to}\n{text}"))
}

fn times(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a * b).collect()
}

#[track_caller]
pub fn near(got: &[f64], want: &[f64]) {
    let same = |(a, b): (&f64, &f64)| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    assert!(
        got.len() == want.len() && got.iter().zip(want).all(same),
        "{got:?}\n{want:?}"
    );
}

/// Each loop by its variables, with the functions that are on the way.
fn chains(loops: &Loops) -> Vec<String> {
    let step = |s: &crate::loops::Step| {
        if s.via.is_empty() {
            s.name.clone()
        } else {
            format!("{} ({})", s.name, s.via.join(", "))
        }
    };
    let chain = |l: &crate::loops::Loop| l.chain.iter().map(step).collect::<Vec<_>>().join(" ");
    let mut all: Vec<String> = loops.loops.iter().map(chain).collect();
    all.sort();
    all
}

fn names(family: &Family) -> Vec<&str> {
    family.chain.iter().map(|s| &s.name[..]).collect()
}

/// The table of section 4.3 of Schoenberg, Hayward and Eberlein (2023), at the
/// step of the change.
#[test]
fn a_flow_scores_its_part_of_the_net_flow() {
    let text = "run 0 to 5 by 1\nstock s = 100 + in - out\nin = 5 + STEP(5, 2) + 0 * s\nout = 4 + STEP(1, 2) + 0 * s";
    near(
        &link(text, "in", "s").score,
        &[0.0, 0.0, 1.25, 0.0, 0.0, 0.0],
    );
    near(
        &link(text, "out", "s").score,
        &[0.0, 0.0, -0.25, 0.0, 0.0, 0.0],
    );
    // The clock is held with everything else, so a step that nobody caused is
    // credited to nobody.
    assert_eq!(link(text, "s", "in").score, [0.0; 6]);
}

/// Two models of Schoenberg, Davidsen and Eberlein (2020). Where a tenth is born and a
/// twentieth dies the one loop is two thirds of what goes on and the other a third
/// (figure 5). And yeast grows until the alcohol that it makes turns its growth round
/// (the yeast alcohol model), so that loop has no sign of its own: it was of one for
/// 147 steps of 200 and nearly all that it did.
#[test]
fn published_models_have_their_published_loops() {
    let told = loops("run 0 to 10 by 1\nstock a = 100 + b - d\nb = 0.1 * a\nd = a / 20");
    let share = |chain: &str| {
        let is_it = |l: &&crate::loops::Loop| l.chain.iter().any(|s| s.name == chain);
        told.loops.iter().find(is_it).unwrap().share[1..].to_vec()
    };
    near(&share("b"), &[2.0 / 3.0; 10]);
    near(&share("d"), &[-1.0 / 3.0; 10]);

    let yeast = "run 0 to 100 by 0.5\nstock c = 1 + b - d\nstock a = 0 + made\n\
                 b = c * (1.1 - 0.1 * a) / 16\nd = c * EXP(a - 11) / 30\nmade = 0.01 * c";
    let told = loops(yeast);
    let growth = told
        .loops
        .iter()
        .find(|l| l.chain.iter().map(|s| &s.name[..]).eq(["b", "c"]));
    let growth = growth.expect("yeast makes yeast");
    let steps = |up: bool| {
        growth
            .share
            .iter()
            .filter(|s| **s != 0.0 && (**s > 0.0) == up)
            .count()
    };
    assert_eq!((steps(true), steps(false)), (147, 53));
    assert_eq!(growth.sign, Sign::Mixed);
    assert!(
        (growth.confidence - 0.967).abs() < 2e-3,
        "{}",
        growth.confidence
    );
}

/// A flow that stands still makes no change, alone or beside another, and one that
/// goes in and out again makes none however it moves.
#[test]
fn a_flow_that_changes_nothing_scores_nothing() {
    let alone = "run 0 to 4 by 1\nstock s = 100 + in\nin = 5 + STEP(5, 3)";
    near(&link(alone, "in", "s").score, &[0.0, 0.0, 0.0, 1.0, 0.0]);
    let beside = &format!("{alone}\nstock t = 9 + in + more\nmore = 0.1 * t");
    near(&link(beside, "in", "t").score[..3], &[0.0; 3]);
    let told =
        loops("run 0 to 4 by 1\nstock s = 10 + in + pass - pass\nin = 0.1 * s\npass = 0.3 * s");
    assert_eq!(chains(&told), ["in s"]);
}

#[test]
fn a_loop_alone_is_one_whatever_its_gain_step_or_method() {
    for clock in ["1", "0.25", "1 rk2", "0.25 rk2", "1 rk4", "0.25 rk4"] {
        for (gain, sign) in [("0.1", 1.0), ("-0.3", -1.0), ("2", 1.0)] {
            let told = loops(&format!(
                "run 0 to 5 by {clock} save 1\nstock s = 100 + f\nf = {gain} * s"
            ));
            assert_eq!(chains(&told), ["f s"]);
            let l = &told.loops[0];
            near(&l.score, &[0.0, sign, sign, sign, sign, sign]);
            near(&l.share, &l.score);
            assert_eq!(
                (l.confidence, l.competes, l.mean),
                (1.0, false, 5.0 / 6.0 * 6.0 / 5.0)
            );
        }
    }
}

/// `z` reads `x` and `x` a step ago: each with the change of what it reads.
#[test]
fn a_lagged_read_is_scored_by_the_change_it_sees() {
    let text = "run 0 to 4 by 1\nx = TIME * TIME\nz = 3 * x + PREVIOUS(x, 0)";
    // x is 0 1 4 9 16 and z is 0 3 13 31 57; x a step ago changes by 0 0 1 3 5.
    let want = [0.0, 3.0 / 3.0, 10.0 / 10.0, 18.0 / 18.0, 26.0 / 26.0];
    near(&link(text, "x", "z").score, &want);
    let text = "run 0 to 4 by 1\nx = TIME * TIME\nz = PREVIOUS(x, 0) - x";
    // z is 0 -1 -3 -5 -7.
    let want = [
        0.0,
        -1.0,
        1.0 / 2.0 - 3.0 / 2.0,
        3.0 / 2.0 - 5.0 / 2.0,
        -1.0,
    ];
    near(&link(text, "x", "z").score, &want);
}

/// An element that others read too, on no loop with them, is not moved with what
/// they are scored by, whether it comes before them or after.
#[test]
fn a_source_that_is_on_no_loop_is_not_moved_with_one_that_is() {
    for (all, one) in [("a", "b"), ("b", "a")] {
        let told = loops(&format!(
            "run 0 to 9 by 1\ndim R = a b\nstock s[R] = 10 + f\nf[R] = 0.1 * s[R] + 0.05 * s[{all}]"
        ));
        assert_eq!(chains(&told), ["f[a] s[a]", "f[b] s[b]"]);
        let score = |of: &str| {
            let name = format!("s[{of}]");
            let l = told.loops.iter().find(|l| l.chain[1].name == name);
            &l.unwrap().score[1..]
        };
        near(score(all), &[1.0; 9]);
        let (mut x, mut y, mut want) = (10.0, 10.0, Vec::new());
        for _ in 1..10 {
            let (dx, dy) = (0.15 * x, 0.1 * y + 0.05 * x);
            want.push(0.1 * dy / (0.1 * dy + 0.05 * dx));
            (x, y) = (x + dx, y + dy);
        }
        near(score(one), &want);
    }
}

/// What comes out of a fixed delay is what went in, and until something has it
/// changes for no one.
#[test]
fn a_fixed_delay_passes_its_source_on() {
    let text = "run 0 to 5 by 1\nx = TIME * TIME\nz = DELAY(x, 2, 5)";
    // x is 0 1 4 9 16 25 and z is 5 5 0 1 4 9.
    near(&link(text, "x", "z").score, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
}

#[test]
fn what_holds_nothing_is_no_loop() {
    let alone = loops("run 0 to 4 by 1\nx = PREVIOUS(x, 1) * 1.5");
    assert_eq!((alone.found, alone.complete), (0, true));
    let two = loops("run 0 to 4 by 1\nx = PREVIOUS(y, 1) * 1.5\ny = x + 1");
    assert_eq!(chains(&two), ["x y (previous)"]);
    // What holds only as a run starts is no link of it.
    let start = "run 0 to 4 by 1\nstock s = f + f\nf = 0.1 * INIT(s) + TIME";
    let circle = compile(start, Limits::default());
    assert!(circle.is_err(), "it waits for itself");
    let start = loops("run 0 to 4 by 1\nstock s = 5 + f\nf = 0.1 * INIT(s) + TIME");
    assert_eq!(start.found, 0);
}

/// Three elements that feed each other through one sum are three loops, each a
/// third. A loop passes a sum once: it is what the same model gives if the
/// total has a name.
#[test]
fn a_sum_is_a_node() {
    let head = "run 0 to 20 by 1\ndim R = a b c\nstock pop[R] = 100 + grow";
    let inside = loops(&format!("{head}\ngrow[R] = SUM(pop[*]) * 0.05"));
    assert_eq!(
        chains(&inside),
        [
            "grow[a] pop[a] (sum)",
            "grow[b] pop[b] (sum)",
            "grow[c] pop[c] (sum)"
        ]
    );
    let named = loops(&format!("{head}\ngrow[R] = all * 0.05\nall = SUM(pop[*])"));
    for told in [inside, named] {
        assert_eq!((told.found, told.groups.len()), (3, 1));
        for l in &told.loops {
            near(&l.share[1..], &[1.0 / 3.0; 20]);
        }
    }
}

/// Without a node for a reduction, a thousand elements that it feeds would be a
/// million links.
#[test]
fn a_reduction_for_every_element_is_one_node() {
    for equation in [
        "SUM(pop[*])",
        "0 + SUM(pop[*])",
        "MAX(pop[*])",
        "SUM(pop[*]) + MAX(pop[*])",
        "VECTOR SELECT(pop[*], pop[*], 0, 0, 0)",
    ] {
        let told = loops(&format!(
            "run 0 to 5 by 1\ndim R = 100\nstart[R] = 10 + R\nstock pop[R] = start + grow\nall[R] = {equation}\ngrow[R] = 0.0001 * all[R]"
        ));
        // One family for each reduction, and one of the loops that pass both.
        assert!(told.complete && told.families.len() <= 3, "{equation}");
        assert!(told.found <= 10_100, "{equation}: {}", told.found);
        assert_eq!(names(&told.families[0]), ["all", "grow", "pop"]);
        for t in 1..6 {
            let sum: f64 = told.families.iter().map(|f| f.share[t]).sum();
            assert!((sum - 1.0).abs() < 1e-9, "{equation}: {sum}");
        }
    }
}

/// One that an equation has twice is one node, and a loop through it one loop.
#[test]
fn a_reduction_written_twice_is_one_node() {
    let told = loops(
        "run 0 to 8 by 1\ndim R = a b\nstock pop[R] = 10 + grow\ngrow[R] = 0.01 * SUM(pop[*]) + 0.1 * SQRT(SUM(pop[*]))",
    );
    assert_eq!(
        chains(&told),
        ["grow[a] pop[a] (sum)", "grow[b] pop[b] (sum)"]
    );
}

/// A thousand equal elements are each under the cutoff, and their families are
/// not.
#[test]
fn a_thousand_small_loops_are_told_as_a_family() {
    let told = loops(
        "run 0 to 50 by 1\ndim R = 1000\nstock pop[R] = 10 + grow\ngrow[R] = 0.1 * pop[R] * (1 - SUM(pop[*]) / 100000)",
    );
    let said = told.families.iter().map(|f| (names(f), f.loops, f.sign));
    let mut said: Vec<_> = said.collect();
    said.sort_by_key(|s| s.2 == Sign::Minus);
    let chain = vec!["grow", "pop"];
    assert_eq!(told.found, 2000);
    assert_eq!(
        said,
        [
            (chain.clone(), 1000, Sign::Plus),
            (chain, 1000, Sign::Minus)
        ]
    );
    for t in 1..51 {
        let sum: f64 = told.families.iter().map(|f| f.share[t].abs()).sum();
        assert!((sum - 1.0).abs() < 1e-9);
    }
}

/// Elements that do not feed each other are groups of their own. Their family's
/// share is of a group, not of all of them added up: copies of a model say what
/// the model says, and what differs between them is averaged.
#[test]
fn a_family_of_separate_elements_says_what_one_of_them_says() {
    let one = loops(
        "run 0 to 40 by 1\nstock pop = 10 + grow\ngrow = 0.2 * pop * (1 - used)\nused = pop / 1000",
    );
    let many = |start: &str| {
        loops(&format!(
            "run 0 to 40 by 1\ndim R = 9\nstock pop[R] = {start} + grow\ngrow[R] = 0.2 * pop[R] * (1 - used[R])\nused[R] = pop[R] / 1000"
        ))
    };
    let (same, varied) = (many("10"), many("(10 * R)"));
    assert_eq!((one.families.len(), same.families.len()), (2, 2));
    let of = |told: &Loops, like: &Family| {
        let found = told.families.iter().find(|f| names(f) == names(like));
        found.unwrap().clone()
    };
    for f in &one.families {
        let (copies, apart) = (of(&same, f), of(&varied, f));
        assert_eq!((f.loops, copies.loops, copies.groups.len()), (1, 9, 9));
        near(&copies.share, &f.share);
        assert_eq!(apart.told.len(), 9);
        let each = |t: usize| apart.told.iter().map(move |&l| (l, t));
        let mean = |t| each(t).map(|(l, t)| varied.loops[l].share[t]).sum::<f64>() / 9.0;
        near(&apart.share, &(0..41).map(mean).collect::<Vec<_>>());
    }
}

/// A loop that turns from one sign to the other is as much of each in a family
/// as it is alone.
#[test]
fn a_family_has_the_sign_that_most_of_it_has() {
    let flow = "0.4 * pop * (1 - pop / 1000)";
    let one = loops(&format!(
        "run 0 to 30 by 1\nstock pop = 10 + grow\ngrow = {flow}"
    ));
    let two = loops(&format!(
        "dim R = a b\nrun 0 to 30 by 1\nstock pop[R] = 10 + grow\ngrow[R] = {flow}"
    ));
    let (one, two) = (&one.families[0], &two.families[0]);
    assert!(one.share[1] == 1.0 && one.share[30] == -1.0);
    assert_eq!(
        (one.sign, two.sign, two.loops),
        (Sign::Mixed, Sign::Mixed, 2)
    );
    near(&two.share, &one.share);
    near(&two.score, &one.score);
    assert!((one.confidence - two.confidence).abs() < 1e-12);
}

/// Loops through the same variables in another order are other families, which
/// their ids tell apart: they are what a loop is known by in every run.
#[test]
fn each_family_has_an_id_of_its_own() {
    let n = 7;
    let mut text = String::from("run 0 to 5 by 1\n");
    for i in 0..n {
        let others = (0..n).filter(|&j| j != i);
        let sum: Vec<String> = others
            .map(|j| format!("s{j} * 0.0{}", 2 + (i + 2 * j) % 3))
            .collect();
        text += &format!("stock s{i} = 10 + f{i}\nf{i} = {}\n", sum.join(" + "));
    }
    let ask = Ask {
        most: usize::MAX,
        worth: 0.0,
        ..Ask::default()
    };
    let mut search = LoopSearch::of_run_within(&history(&text), ask).unwrap();
    assert!(search.advance(u64::MAX));
    let told = search.finish(&[]);
    // Every way round two or more of seven.
    assert_eq!((told.found, told.families.len()), (2365, 2365));
    let ids: HashSet<u64> = told.families.iter().map(|f| f.id).collect();
    assert_eq!(ids.len(), 2365);
}

/// When the loops of a group led.
fn led(told: &Loops, group: usize) -> Vec<Period> {
    let of = told.loops.iter().enumerate();
    let of = of.filter(|(_, l)| l.group == group);
    periods(&of.map(|(i, l)| (i, &l.share[..])).collect::<Vec<_>>())
}

/// One population that grows to a limit is led by the loop that limits it from
/// about row 50 on. Split into parts, which together do exactly the same, the
/// loops that limit each part carry less and less of it, so nobody is said to
/// lead; a population for each part that has a limit of its own is as good as
/// one alone.
#[test]
fn nothing_leads_where_elements_meet_in_a_total() {
    let clock = "run 0 to 80 by 1\ndim R = 4\n";
    let one = loops(&format!(
        "{clock}stock pop = 10 + grow\ngrow = 0.1 * pop * room\nroom = 1 - pop / 1000"
    ));
    let periods = led(&one, 0);
    let last = periods.last().unwrap();
    assert_eq!(one.loops[last.loops[0]].sign, Sign::Minus);
    assert!(
        (45..60).contains(&last.first) && last.last == 80,
        "{last:?}"
    );
    let shared = "room\nroom = 1 - total / 1000\ntotal = SUM(pop[*])";
    for (limit, meets) in [
        (shared, true),
        ("(1 - SUM(pop[*]) / 1000)", true),
        ("(1 - MEAN(pop[*]) / 250)", true),
        ("room[R]\nroom[R] = 1 - pop[R] / 250", false),
    ] {
        let parts = loops(&format!(
            "{clock}stock pop[R] = 2.5 + grow\ngrow[R] = 0.1 * pop[R] * {limit}"
        ));
        let groups = &parts.groups;
        assert_eq!(groups.len(), if meets { 1 } else { 4 }, "{limit}");
        for g in groups {
            assert_eq!(g.meets, meets, "{limit}");
        }
        assert_eq!(parts.families.len(), 2, "{limit}");
    }
    // A total of what does not feed it back is no meeting.
    let apart = loops(&format!(
        "{clock}stock pop[R] = 2.5 + grow\ngrow[R] = 0.1 * pop[R]\ntotal = SUM(pop[*])"
    ));
    assert!(apart.groups.iter().all(|g| !g.meets));
}

/// A total that only one element feeds and is fed by is no meeting of elements,
/// though it adds up all of them.
#[test]
fn a_total_that_one_element_waits_for_is_no_meeting() {
    let told = loops(
        "run 0 to 20 by 1\ndim R = a b c\nstock pop[R] = 10 + grow\ngrow[a] = 0.1 * pop[a] * (1 - SUM(pop[*]) / 1000)\ngrow[b] = 0.1 * pop[b]\ngrow[c] = 1",
    );
    assert_eq!(told.groups.len(), 2);
    assert!(told.groups.iter().all(|g| !g.meets));
}

/// Loops that have a group to themselves say nothing by their share, which is one
/// whatever they do, and come after those that compete.
#[test]
fn a_loop_alone_comes_last() {
    let told = loops(
        "run 0 to 20 by 1\nstock a = 10 + f\nf = 0.1 * a\nstock s = 10 + in - out\nin = 0.3 * s\nout = 0.1 * s",
    );
    assert_eq!(chains(&told), ["a f", "in s", "out s"]);
    let last = &told.loops[2];
    assert_eq!(
        (names(&told.families[2]), last.competes),
        (vec!["a", "f"], false)
    );
    assert!(told.loops[0].mean < last.mean);
}

/// Every read of a source moves together, however many terms of a reduction
/// read it: the score is what the whole equation gives with the source moved.
#[test]
fn a_source_read_by_many_terms_is_one_link() {
    // The source `x`, and in each term the element `w`.
    type Form = (&'static str, fn(f64, &[f64; 4]) -> f64);
    fn curve(at: f64) -> f64 {
        let (x, y) = ([0.0, 5.0, 10.0, 20.0], [1.0, 4.0, 5.0, 5.5]);
        let i = x.iter().position(|v| *v >= at).unwrap_or(3).max(1);
        y[i - 1] + (at.min(20.0) - x[i - 1]) * (y[i] - y[i - 1]) / (x[i] - x[i - 1])
    }
    let forms: [Form; 11] = [
        // Terms that are the same all along an axis are there as often.
        ("SUM(IF 1 > 2 THEN w[*] ELSE x * x)", |x, _| 4.0 * x * x),
        ("MEAN(IF 1 > 2 THEN w[*] ELSE x * x)", |x, _| x * x),
        ("SUM(IF w[*] > x THEN w[*] - x ELSE 0)", |x, w| {
            w.iter().map(|w| if *w > x { w - x } else { 0.0 }).sum()
        }),
        ("5 + 2 * SUM(x * w[*])", |x, w| {
            5.0 + 2.0 * w.iter().map(|w| x * w).sum::<f64>()
        }),
        ("MEAN(x * w[*] + x)", |x, w| {
            w.iter().map(|w| x * w + x).sum::<f64>() / 4.0
        }),
        ("PROD(1 + x * w[*] / 100)", |x, w| {
            w.iter().map(|w| 1.0 + x * w / 100.0).product()
        }),
        ("MIN(w[*] + x * x)", |x, w| {
            w.iter().map(|w| w + x * x).fold(f64::INFINITY, f64::min)
        }),
        ("MAX(ABS(w[*] - x))", |x, w| {
            w.iter().map(|w| (w - x).abs()).fold(f64::MIN, f64::max)
        }),
        ("STDDEV(w[*] * x)", |x, w| {
            let mean = w.iter().map(|w| w * x).sum::<f64>() / 4.0;
            let squares = w.iter().map(|w| (w * x - mean).powi(2));
            (squares.sum::<f64>() / 4.0).sqrt()
        }),
        ("SUM(w[*] * LOOKUP(curve, x + w[*]))", |x, w| {
            w.iter().map(|w| w * curve(x + w)).sum()
        }),
        ("SUM(w[*] * many[INT(x)])", |x, w| {
            let many = [3.0, 5.0, 9.0, 11.0, 12.0][x as usize - 1];
            w.iter().map(|w| w * many).sum()
        }),
    ];
    for (equation, f) in forms {
        let text = format!(
            "run 0 to 6 by 1\ndim E = 4\ndim I = 5\nw[E] = E * 1.5 + 0.3 * TIME\nmany[I.1] = 3\nmany[I.2] = 5\nmany[I.3] = 9\nmany[I.4] = 11\nmany[I.5] = 12\ntable curve = (0,1) (5,4) (10,5) (20,5.5)\nx = 1.2 + 0.55 * TIME\nz = {equation}"
        );
        let at = |t: usize| {
            let w = std::array::from_fn(|e| (e + 1) as f64 * 1.5 + 0.3 * t as f64);
            (1.2 + 0.55 * t as f64, w)
        };
        let want = |t: usize| {
            if t == 0 {
                return 0.0;
            }
            let ((x, w), (x0, w0)) = (at(t), at(t - 1));
            let (now, before) = (f(x, &w), f(x0, &w0));
            if (now - before).abs() < 1e-12 {
                0.0
            } else {
                (f(x, &w0) - before) / (now - before).abs()
            }
        };
        let want: Vec<f64> = (0..7).map(want).collect();
        near(&link(&text, "x", "z").score, &want);
    }
}

/// The same inside a reduction inside a reduction, in an array, and with the
/// source a step ago.
#[test]
fn a_loop_through_many_terms_is_one_loop() {
    for equation in [
        "SUM(IF w[*] > x[D] THEN w[*] - x[D] ELSE 0)",
        "SUM(w[*] * SUM(x[D] * w[*]))",
        "SUM(w[*] * PREVIOUS(x[D] * w[*], 1))",
        "SUM(w[*] * SMTH1(x[D] * w[*], 3))",
        "PROD(1 - x[D] * w[*] / 1000)",
    ] {
        let told = loops(&format!(
            "run 0 to 8 by 1\ndim D = p q r\ndim E = 3\nw[E] = E * 1.5 + 0.1 * TIME\nstock x[D] = D + pull\npull[D] = 0.01 * ({equation})"
        ));
        assert_eq!(told.found, 3, "{equation}: {:?}", chains(&told));
    }
}

/// A sum over pairs is worked out in little memory, and so are its scores: its
/// terms have no place in what a run saves.
#[test]
fn the_terms_of_a_sum_are_not_kept() {
    let text = "run 0 to 5 by 1\ndim D = 200\ndim E = 200\nw[E] = E * 1.5 + TIME\nstock x[D] = D + pull\npull[D] = 0.00001 * SUM(IF w[*] > x[D] THEN w[*] - x[D] ELSE 0)";
    let history = history(text);
    let limits = Limits {
        saved: 6 * 1100 + 100,
        ..Limits::default()
    };
    let (compiled, specs) = compile(text, limits).unwrap();
    let mut run = Run::new(compiled, specs).unwrap();
    run.to_end().unwrap();
    assert_eq!(loops_of(&run.history()).found, 200);
    assert_eq!(loops_of(&history).found, 200);
}

/// A macro is one step, and its own loops are its own.
#[test]
fn a_smooth_is_one_step_of_a_loop() {
    let told =
        loops("run 0 to 20 by 1\nstock s = 10 + f\nf = (100 - seen) / 5\nseen = SMTH3(s, 4)");
    assert_eq!(chains(&told), ["f s (smth3) seen"]);
    let l = &told.loops[0];
    let signs: Vec<Sign> = l.chain.iter().map(|s| s.sign).collect();
    assert_eq!(signs, [Sign::Plus, Sign::Plus, Sign::Minus]);
    assert_eq!(l.sign, Sign::Minus);
    let stocks: Vec<bool> = l.chain.iter().map(|s| s.stock).collect();
    assert_eq!(stocks, [false, true, false]);
}

/// A function that the project has is told by the name it is called by, and one
/// it calls in its turn is a part of it.
#[test]
fn a_function_is_told_by_the_name_it_is_called_by() {
    let told = loops(
        "run 0 to 9 by 1\nstock s = 10 + f\nf = 5 - slow(s) / 3\nmodel slow(p) = o\np = 0\no = SMTH1(p, 2) + SMTH1(p, 5)",
    );
    assert_eq!(chains(&told), ["f s (slow)"]);
    // The loops of a module that a person made are shown, by the module.
    let told = loops(
        "run 0 to 9 by 1\nk = 0.1\nmodule m = sub rate<-k\nmodel sub\nrate = 0\nstock s = 10 + f\nf = s * rate",
    );
    assert_eq!(chains(&told), ["m\u{b7}f m\u{b7}s"]);
    assert_eq!(told.groups[0].stocks, ["m\u{b7}s"]);
}

/// A total inside a function is part of the function, and of the ways through one
/// the strongest is the function's (the reference, sections 6.3 and 6.4).
#[test]
fn what_is_inside_a_function_is_its_own() {
    let told = loops(
        "dim R = 3\nrun 0 to 9 by 1\nstock s = 10 + f\nf = spread(s)\nmodel spread(p) = o\np = 0\nq[R] = 0.01 * p * R\no = SUM(q[*])",
    );
    assert_eq!(chains(&told), ["f s (spread)"]);
    for (a, b, strongest) in [("3", "0 - 2", 3.0), ("2", "0 - 3", -3.0)] {
        let text = format!(
            "run 0 to 4 by 1\nx = TIME * TIME\nz = two(x)\nmodel two(p) = o\np = 0\na = ({a}) * p\nb = ({b}) * p\no = a + b"
        );
        let want = [0.0, strongest, strongest, strongest, strongest];
        near(&link(&text, "x", "z").score, &want);
    }
}

/// A source that every element of what a total adds up reads moves them all at
/// once, whatever they go through on the way: it scores what it does where one
/// variable is in place of the array.
#[test]
fn the_ways_through_an_arrays_elements_add_up() {
    for (parts, whole) in [
        ("SUM(x * w[*])", "x * 10"),
        ("SUM(PREVIOUS(x * w[*], 0))", "PREVIOUS(x * 10, 0)"),
        ("SUM(SMTH1(x * w[*], 3))", "SMTH1(x * 10, 3)"),
        ("1 + SUM(DELAY(x * w[*], 2, 0))", "1 + DELAY(x * 10, 2, 0)"),
    ] {
        let head = "run 0 to 6 by 1\ndim R = 4\nw[R] = R\n";
        let of = |z: &str| link(&format!("{head}x = TIME * TIME\nz = {z}"), "x", "z");
        near(&of(parts).score, &of(whole).score);
        let of = |z: &str| loops(&format!("{head}stock x = 1 + z\nz = 0.01 * ({z})"));
        let (parts, whole) = (of(parts), of(whole));
        assert_eq!((parts.found, whole.found), (1, 1));
        near(&parts.loops[0].score, &whole.loops[0].score);
    }
}

/// Scores have no units: the same model in units a billion billion times larger
/// has the same ones.
#[test]
fn scores_do_not_depend_on_units() {
    let at = |start: &str, limit: &str| {
        loops(&format!(
            "run 0 to 20 by 1\nstock s = {start} + f - o\nf = 0.2 * s * (1 - s / {limit})\no = 0.05 * s"
        ))
    };
    let (one, small) = (at("5", "1000"), at("5e-18", "1000e-18"));
    assert_eq!((one.loops.len(), small.loops.len()), (2, 2));
    for (a, b) in one.loops.iter().zip(&small.loops) {
        assert_eq!(a.chain, b.chain);
        near(&b.share, &a.share);
    }
}

/// At rest there are no scores, and the loops are the ones that the equations
/// make, with the signs that those settle.
#[test]
fn a_model_at_rest_is_told_by_its_structure() {
    let text = |start: &str| {
        format!(
            "run 0 to 10 by 1\nstock s = {start} + in - out\nstock t = 7 + wander\nin = 0.1 * s\nout = 0.1 * s * (s / 50) ^ 2\nwander = (7 - t) * odd\nodd = ABS(t - 7)"
        )
    };
    let rest = loops_of(&history(&text("50")));
    assert!(rest.structure && rest.complete && rest.times.len() == 11);
    assert!(rest.loops.iter().all(|l| l.share.is_empty()));
    let said = |told: &Loops| -> Vec<(String, Sign)> {
        let of = told.loops.iter().map(|l| {
            let names: Vec<&str> = l.chain.iter().map(|s| &s.name[..]).collect();
            (names.join(" "), l.sign)
        });
        let mut all: Vec<_> = of.collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    // `odd` grows on both sides of 7, and is never below zero. `s` is in a square,
    // and could be below zero for all that its equations say, but is not here.
    assert_eq!(
        said(&rest),
        [
            ("in s".into(), Sign::Plus),
            ("odd wander t".into(), Sign::Mixed),
            ("out s".into(), Sign::Minus),
            ("t wander".into(), Sign::Minus),
        ]
    );
    let moves = loops_of(&history(&text("40")));
    assert_eq!(
        said(&moves),
        [("in s".into(), Sign::Plus), ("out s".into(), Sign::Minus),]
    );
    // The loops of the structure can be asked for of a run that moves, and of
    // one that has not begun.
    for history in [history(&text("40")), ready(&text("40")).history()] {
        let mut search = LoopSearch::of_structure(&history).unwrap();
        assert!(search.advance(u64::MAX));
        assert_eq!(search.finish(&[]).loops.len(), 4);
    }
}

/// The sign that is known of a loop before anything runs: the one that its
/// equations settle, whatever comes of a run, and none otherwise. A constant counts
/// by its value, and what else changes by what its own equation can give.
#[test]
fn a_sign_is_known_without_a_run_where_the_equations_settle_it() {
    let (up, down, none) = (Sign::Plus, Sign::Minus, Sign::Mixed);
    for (flow, sign) in [
        ("two * s", up),
        ("s * (0 - two)", down),
        ("s / two", up),
        ("nothing * s", none),
        ("s + s - 3 * s", none),
        // What it is multiplied or divided by: another stock, or something that is
        // never below zero whatever that stock is.
        ("s * other", none),
        ("s * s", none),
        ("s * EXP(other)", up),
        ("s * rises", up),
        ("s * wide", none),
        ("s * TIME", up),
        ("s * (TIME - 3)", none),
        ("two / s", none),
        ("two / EXP(s)", down),
        ("SAFEDIV(s, two)", up),
        ("SAFEDIV(two, s)", none),
        ("SAFEDIV(two, EXP(s))", none),
        ("SAFEDIV(two, 1 + EXP(s))", down),
        ("SAFEDIV(two, 0 - 1 - EXP(s))", up),
        // What it is multiplied by is one over something, or no less than another
        // stock and less than a number.
        ("s * (two / (half + EXP(other)))", up),
        ("s * (two / (0 - EXP(other)))", down),
        ("s * (two / other)", none),
        ("s * (two / MIN(other, half))", none),
        ("s * (two / (half * SIN(other)))", none),
        ("two / (0 - EXP(s))", up),
        ("s * ABS(other)", up),
        ("s * ABS(MIN(other, 1))", up),
        ("s * (ABS(other) - half)", none),
        ("s * (2 - ABS(MIN(MAX(other, 0 - 3), 1)))", none),
        ("s * (SQRT(EXP(other)) - half)", none),
        ("s * (1 - SQRT(MIN(EXP(other), 4)))", none),
        ("s * MIN(other, 1)", none),
        ("s * MAX(other, half)", up),
        // A gap that is closed in a constant time, and in one that changes.
        ("(9 - s) / two", down),
        ("(9 - s) / other", none),
        ("(9 - s) / MAX(other, 1)", down),
        // Of the largest of two that go different ways it depends on which it is.
        ("MAX(9 - s, s - 9)", none),
        ("MAX(9 - s, 3)", down),
        ("MIN(s, 2 * s)", up),
        // A condition that is a constant takes one side; one that is not can go from
        // side to side, up or down.
        ("IF two > 1 THEN s ELSE 0 - s", up),
        ("IF other > 1 THEN s ELSE 0 - s", none),
        ("IF other > 1 THEN s ELSE 2 * s", up),
        ("IF s > 3 THEN 5 ELSE 2", up),
        ("IF s > 3 THEN 2 ELSE 5", down),
        ("IF s <= 3 THEN 2 ELSE 5", up),
        ("IF s = 3 THEN 2 ELSE 5", none),
        ("IF s > 3 AND two > 1 THEN 5 ELSE 2", up),
        ("IF s THEN 5 ELSE 2", none),
        ("IF NOT(s > 3) THEN 5 ELSE 2", down),
        ("IF s > 30 THEN 0.2 * (10 - s) ELSE 0.3 * (s - 10)", none),
        ("IF s > 3 AND other > 1 THEN 5 ELSE 2", up),
        ("IF s > 3 THEN MAX(other, 2) ELSE MIN(other, 2)", up),
        ("IF s > 3 THEN MIN(other, 2) ELSE MAX(other, 2)", down),
        // What always holds, or never does, whatever the other stock is.
        ("IF nothing THEN s ELSE 0 - s", down),
        ("IF 1 + EXP(other) THEN s ELSE 0 - s", up),
        ("IF 0 - 1 - EXP(other) THEN s ELSE 0 - s", up),
        ("IF EXP(other) THEN s ELSE 0 - s", none),
        ("IF 0 - EXP(other) THEN s ELSE 0 - s", none),
        ("IF NOT(1 + EXP(other)) THEN s ELSE 0 - s", down),
        ("IF 0 - EXP(other) < 0 THEN s ELSE 0 - s", none),
        ("IF 0 - EXP(other) <= 0 THEN s ELSE 0 - s", up),
        ("IF EXP(other) > 0 THEN s ELSE 0 - s", none),
        ("IF EXP(other) >= 0 THEN s ELSE 0 - s", up),
        ("IF two < 1 AND other > 1 THEN s ELSE 0 - s", down),
        ("IF two > 1 OR other > 1 THEN s ELSE 0 - s", up),
        ("IF two > 1 AND 1 + EXP(other) THEN s ELSE 0 - s", up),
        ("IF two < 1 OR other > 1 THEN s ELSE 0 - s", none),
        // Powers.
        ("s ^ 2", none),
        ("s ^ 3", up),
        ("s ^ 0.5", up),
        ("EXP(s) ^ 2", up),
        ("EXP(s) ^ (0 - 1)", down),
        ("two ^ s", up),
        ("half ^ s", down),
        ("other ^ s", none),
        ("(1 + EXP(other)) ^ s", up),
        ("MIN(EXP(other), 1) ^ s", down),
        ("(half + MIN(EXP(other), 1)) ^ s", none),
        // Functions of one thing.
        ("ABS(s)", none),
        ("ABS(EXP(s))", up),
        ("SIN(s)", none),
        ("INT(s) + ARCTAN(s) + SQRT(s) + LN(s)", up),
        ("ARCCOS(s)", down),
        ("s MOD 3", none),
        ("LOOKUP(rising, s)", up),
        ("LOOKUP(falling, s)", down),
        ("LOOKUP(hump, s)", none),
        ("LOOKUP(level, s)", none),
        ("LOOKUP(rising, 0 - s)", down),
        ("LOOKUP(rise[INT(other)], s)", up),
        ("LOOKUP(turn[INT(other)], s)", none),
        ("LOOKUP(rise[INT(s)], other)", none),
        ("STEP(s, 3) + PULSE(s, 1, 2) + RAMP(s, 1, 4)", up),
        ("RAMP(s, 4, 1)", none),
        ("STEP(2, s)", none),
        // Over an array, and through what is of one.
        ("SUM(s * many[*])", up),
        ("SUM(s * mixed[*])", none),
        ("s * mixed[R.a] + s * mixed[R.b]", up),
        ("s * mixed[R.c]", down),
        ("MEAN(s * many[*]) + MAX(s * many[*])", up),
        ("PROD(EXP(s) * many[*])", up),
        ("PROD(s * many[*])", none),
        ("s * PROD(EXP(other) * many[*])", up),
        // Of three below zero one makes with the two others what it does, and of
        // two with the other the opposite.
        ("PROD(0 - EXP(s) * many[*])", down),
        ("PROD(0 - EXP(s) * pair[*])", up),
        ("s * PROD(0 - EXP(other) * many[*])", down),
        ("s * PROD(0 - EXP(other) * pair[*])", up),
        ("s * PROD(SIN(other) / many[*])", none),
        ("STDDEV(s * many[*])", none),
        ("many[INT(s)]", none),
        ("many[INT(other)] * s", up),
        // Through a state, and through a function that has several.
        ("PREVIOUS(s, 0) + DELAY(s, two, 0)", up),
        ("9 - SMTH1(s, two)", down),
        ("SMTH1(s, other)", none),
    ] {
        let text = format!(
            "dim R = a b c\ndim P = 2\nrun 0 to 6 by 1\ntwo = 2\nhalf = 0.5\nnothing = 0\nmany[R] = R\npair[P] = P\nmixed[R.a] = 1\nmixed[R.b] = 2\nmixed[R.c] = -1\ntable rising = (0,3) (5,3) (9,7)\ntable falling = (0,3) (5,1) (9,1)\ntable hump = (0,3) (5,4) (9,1)\ntable level = (0,3) (5,3)\ntable rise[R.a] = (0,3) (9,4)\ntable rise[R.b] = (0,1) (9,7)\ntable rise[R.c] = (0,0) (9,1)\ntable turn[R.a] = (0,3) (9,4)\ntable turn[R.b] = (0,3) (9,1)\ntable turn[R.c] = (0,0) (9,1)\nrises = LOOKUP(rising, other)\nwide = 2 * other\nstock other = 1 + drift\ndrift = 0.3\nstock s = 5 + f\nf = {flow}"
        );
        let mut search = LoopSearch::of_structure(&ready(&text).history()).unwrap();
        assert!(search.advance(u64::MAX));
        let told = search.finish(&[]);
        let signs: std::collections::HashSet<Sign> = told.loops.iter().map(|l| l.sign).collect();
        assert_eq!(signs, [sign].into(), "{flow}: {:?}", chains(&told));
        let links = links(&ready(&text).history()).unwrap().links;
        let link = links
            .iter()
            .find(|l| (&l.from[..], &l.to[..]) == ("s", "f"));
        assert_eq!(link.unwrap().sign, sign, "{flow}");
    }
}

/// What a run does not move has the sign that its target's equation settles by the
/// values that there were: a constant above all, which stays on its side of zero.
#[test]
fn a_link_that_never_acts_has_the_sign_of_what_the_run_was() {
    let (up, down, none) = (Sign::Plus, Sign::Minus, Sign::Mixed);
    for (flow, sign, before) in [
        ("k * s", up, none),
        ("k * (s - 5)", up, none),
        // The stock goes from 1 to 7.
        ("k * (s - 2)", none, none),
        ("(9 - s) / k", down, none),
        ("k * k", up, up),
        ("9 - k", down, down),
        ("IF k > 1 THEN k ELSE 0 - k", none, none),
        ("IF s > 0 THEN k ELSE 0 - k", up, none),
        ("IF s < 0 OR s <= 0 THEN 0 - k ELSE k", up, none),
        ("IF s >= 1 AND NOT(s < 1) THEN k ELSE 0 - k", up, none),
        ("IF s > 3 OR s > 5 THEN k ELSE 0 - k", none, none),
        // What is no number is neither more nor less than anything.
        ("IF one[TIME] > 0 THEN k ELSE 0 - k", none, none),
        ("IF one[TIME + 1] > 0 THEN k ELSE 0 - k", up, up),
        ("IF one[1] > 0 THEN k ELSE 0 - k", up, up),
        ("IF SQRT(k - 3) >= 0 THEN k ELSE 0 - k", none, none),
        ("IF SQRT(k) >= 0 THEN k ELSE 0 - k", up, up),
        ("IF MAX(SQRT(k - 3), 0) > 0 THEN k ELSE 0 - k", none, none),
        ("one[TIME] * k", up, up),
        ("other * k", none, none),
        // What a constant is made of is on the side of zero that its value is.
        ("k * k; half", up, up),
        ("k * k; minus", down, down),
        ("k * k; nothing", none, none),
    ] {
        let first = if flow.contains("- 5") { 6 } else { 1 };
        let (flow, k) = flow.split_once("; ").unwrap_or((flow, "2"));
        let k = match k {
            "half" => "0.5",
            "minus" => "0 - 0.5",
            "nothing" => "0",
            k => k,
        };
        let text = format!(
            "run 0 to 3 by 1\nk = {k}\nstock s = {first} + grow\ngrow = 2\nstock other = 1 + drift\ndrift = -1\n\
             dim R = 4\none[R] = 1\nf = {flow}"
        );
        let sign_of = |history: &History| {
            let links = links(history).unwrap().links;
            let link = links
                .iter()
                .find(|l| (&l.from[..], &l.to[..]) == ("k", "f"));
            link.unwrap().sign
        };
        assert_eq!(sign_of(&history(&text)), sign, "{flow}");
        assert_eq!(sign_of(&ready(&text).history()), before, "{flow}");
    }
    // At rest it is the loops that never act.
    let text = "run 0 to 9 by 1\nstock s = 10 + in - out\nin = 0.5 * s\nout = 0.05 * s * s";
    let told = loops(text);
    let signs: Vec<Sign> = told.loops.iter().map(|l| l.sign).collect();
    assert_eq!((told.structure, &signs[..]), (true, &[down, up][..]));
}

/// A constant that a run was given another value of on the way is all that it was.
#[test]
fn a_constant_that_was_changed_settles_a_sign_only_if_its_sign_stayed() {
    for (later, sign) in [
        (&[2.0][..], Sign::Plus),
        (&[-2.0], Sign::Mixed),
        (&[-0.5], Sign::Mixed),
        (&[-2.0, 3.0], Sign::Mixed),
        (&[0.5, 3.0], Sign::Plus),
    ] {
        let mut run =
            ready("run 0 to 6 by 1\nk = 1\ntwice = 2 * k\nstock s = 5 + f\nf = twice * s");
        for (at, &later) in (2..).zip(later) {
            run.to_step(f64::from(at)).unwrap();
            assert!(run.set(place(&run, "k"), later));
        }
        run.to_end().unwrap();
        let mut search = LoopSearch::of_structure(&run.history()).unwrap();
        assert!(search.advance(u64::MAX));
        assert_eq!(search.finish(&[]).loops[0].sign, sign);
    }
}

/// One element that raises an equation and another that lowers it are two links, by
/// which each element's loop has a sign of its own; and so has one that is multiplied
/// by where it is.
#[test]
fn a_sign_is_of_the_element_that_is_read() {
    let of_others = "f[R.a] = p[R.a] - p[R.b]\nf[R.b] = 0 - p[R.b]";
    for (flow, signs) in [
        (of_others, [Sign::Plus, Sign::Minus]),
        ("f[R] = (R - 1.5) * p", [Sign::Minus, Sign::Plus]),
    ] {
        let text = format!("dim R = a b\nrun 0 to 6 by 1\nstock p[R] = R + f\n{flow}");
        let mut search = LoopSearch::of_structure(&ready(&text).history()).unwrap();
        assert!(search.advance(u64::MAX));
        let told = search.finish(&[]);
        let of = |stock: &str| -> Vec<Sign> {
            let own = told.loops.iter().filter(|l| l.chain[1].name == stock);
            own.map(|l| l.sign).collect()
        };
        assert_eq!([of("p[a]"), of("p[b]")], signs.map(|s| vec![s]), "{flow}");
    }
}

/// A map can read any element of its source from the one it counts from, and from
/// none where there is none to count from.
#[test]
fn a_map_from_no_element_reads_none() {
    for (map, loops) in [
        // Each its own and the other two's: three, three pairs and two rounds.
        ("p[R]", 8),
        ("p[R - 1]", 3),
    ] {
        let text = format!(
            "dim R = a b c\nrun 0 to 6 by 1\nk = 0\nstock p[R] = R + f\nf[R] = VECTOR ELM MAP({map}, INT(k))"
        );
        let mut search = LoopSearch::of_structure(&ready(&text).history()).unwrap();
        assert!(search.advance(u64::MAX));
        let told = search.finish(&[]);
        assert_eq!(told.found, loops, "{map}: {:?}", chains(&told));
    }
}

/// A loop through a function has the sign that the function shows, by however many
/// stocks, and where some of the ways through it do nothing: `DELAYN` has one for
/// each number of stocks that a run may have, and takes one of them.
#[test]
fn a_loop_through_a_function_has_the_sign_of_what_the_function_does() {
    for function in [
        "SMTHN(s, 4, 900)",
        "DELAY3(s, 4)",
        "DELAYN(s, 4, 2)",
        "DELAYN(s, 4, 6)",
    ] {
        for (sum, sign) in [("0.1 *", Sign::Plus), ("20 -", Sign::Minus)] {
            let text = format!("run 0 to 20 by 1\nstock s = 10 + f\nf = {sum} {function}");
            let history = history(&text);
            let mut search = LoopSearch::of_structure(&history).unwrap();
            assert!(search.advance(u64::MAX));
            let told = search.finish(&[]);
            let signs: Vec<Sign> = told.loops.iter().map(|l| l.sign).collect();
            assert_eq!(signs, [sign], "{text}");
            let links = links(&ready(&text).history()).unwrap().links;
            let link = links.iter().find(|l| l.to == "f").unwrap();
            assert_eq!((&link.from[..], link.sign), ("s", sign), "{text}");
        }
    }
}

/// A family and a group are told apart by numbers that every run and the
/// structure of a model agree on.
#[test]
fn a_loop_is_known_again_in_another_run() {
    let text = "dim R = a b\nrun 0 to 9 by 1\nrate = 0.1\nstock pop[R] = 10 + births - deaths\nbirths[R] = rate * pop\ndeaths[R] = 0.02 * pop * SUM(pop[*]) + 0.01 * SMTH1(pop, 2)\nstock s = 5 + f\nf = 0.1 * s - 0.3 * SMTH1(s, 2) + 0.2 * SMTH1(s, 3)";
    let mut still = ready(text);
    assert!(still.set(place(&still, "rate"), 0.0));
    still.to_end().unwrap();
    let mut search = LoopSearch::of_structure(&history(text)).unwrap();
    assert!(search.advance(u64::MAX));
    let all = search.finish(&[]);
    let known = |told: &Loops| -> Vec<(u64, Vec<String>, Vec<Vec<String>>)> {
        let of = |f: &Family| {
            let groups = f.groups.iter().map(|&g| {
                let g = &told.groups[g];
                (g.id, g.stocks.clone())
            });
            let groups: std::collections::BTreeMap<_, _> = groups.collect();
            let chain = f.chain.iter().map(|s| format!("{} {:?}", s.name, s.via));
            (f.id, chain.collect(), groups.into_values().collect())
        };
        told.families.iter().map(of).collect()
    };
    let structure = known(&all);
    let ids: std::collections::HashSet<u64> = structure.iter().map(|f| f.0).collect();
    assert_eq!((structure.len(), ids.len()), (7, 7));
    for run in [history(text), still.history()] {
        let told = known(&loops_of(&run));
        assert!(!told.is_empty());
        assert!(
            told.iter().all(|f| structure.contains(f)),
            "{told:#?}\n{structure:#?}"
        );
    }
}

/// A loop is the same one where only some of the ways through a function that it
/// goes by do anything in a run.
#[test]
fn a_loop_is_the_same_by_whichever_way_it_goes() {
    let text = "run 0 to 9 by 1\none = 1\ntwo = 1\nstock s = 10 + f\nf = 0.1 * mix(s, one, two)\nmodel mix(p, a, b) = o\np = 0\na = 0\nb = 0\nseen = SMTH1(p, 2)\no = a * seen + b * PREVIOUS(seen, 9)";
    let ids = [[1.0, 1.0], [0.0, 1.0], [1.0, 0.0]].map(|given| {
        let mut run = ready(text);
        for (name, value) in ["one", "two"].iter().zip(given) {
            assert!(run.set(place(&run, name), value));
        }
        run.to_end().unwrap();
        let told = loops_of(&run.history());
        assert_eq!(chains(&told), ["f s (mix)"]);
        told.families[0].id
    });
    assert!(ids[0] == ids[1] && ids[0] == ids[2], "{ids:?}");
}

/// A stock that goes past every number has not stood still.
#[test]
fn a_run_that_overflows_is_not_at_rest() {
    let told = loops("run 0 to 12 by 1\nstock s = 10 + f\nf = s * s");
    assert_eq!((told.structure, told.found), (false, 1));
}

/// What is left of flows that should cancel, by the rounding of each, is no
/// movement.
#[test]
fn a_run_that_moves_by_rounding_is_at_rest() {
    let mut run =
        ready("run 0 to 20 by 1\nstock s = 7.7 + in - out\nin = 0.1 * s\nout = 0.7 * s - 0.6 * s");
    run.to_end().unwrap();
    let moves = series(&run, "s").windows(2).any(|w| w[0] != w[1]);
    assert!(moves, "it does not even move");
    assert!(loops_of(&run.history()).structure);
    assert!(!loops("run 0 to 20 by 1\nstock s = 7.7 + in\nin = 1e-9 * s").structure);
    // It is by the size of what flows, where that is more than what there is: a
    // billionth is much of 1, and nothing where millions come and go.
    let through = |by: &str| {
        format!(
            "run 0 to 20 by 1\nstock s = 1 + a + b - c\na = 1e7 * s / 3\nb = 1e7 * s / 13{by}\nc = 1e7 * s * 16 / 39"
        )
    };
    assert!(loops(&through("")).structure);
    assert!(!loops(&through(" + s / 100")).structure);
}

/// A step on the way round has the sign of what the run showed, and one that turned
/// has both.
#[test]
fn a_step_that_turns_has_no_one_sign() {
    let told = loops("run 0 to 40 by 1\nstock s = 1 + f\nf = 0.1 * s * (6 - s)");
    let steps: Vec<(&str, Sign)> = told.loops[0]
        .chain
        .iter()
        .map(|step| (&step.name[..], step.sign))
        .collect();
    assert_eq!(steps, [("f", Sign::Plus), ("s", Sign::Mixed)]);
}

/// Links that there are too many of to lay out are left out, and with them their
/// loops, and the answer says that it is not whole.
#[test]
fn what_is_left_out_is_said() {
    let text = |n: usize| {
        format!(
            "run 0 to 2 by 1\ndim R = {n}\nstock s[R] = R + f\nf[R] = 0.01 * RANK(s[*], 1)\nstock a = 1 + g\ng = 0.1 * a"
        )
    };
    let (all, some) = (loops(&text(3)), loops(&text(2100)));
    assert!(all.complete && some.found == 1 && !some.complete);
    assert_eq!(chains(&some), ["a g"]);
}

/// A loop that is named is told however little it does, and however many there
/// are.
#[test]
fn a_loop_that_is_asked_for_is_told() {
    let n = 6;
    let mut text = String::from("run 0 to 9 by 1\n");
    for i in 0..n {
        let others = (0..n).filter(|j| *j != i);
        let sum: Vec<String> = others
            .map(|j| format!("{} * s{j}", 0.001 * (i + j) as f64))
            .collect();
        text += &format!(
            "stock s{i} = {} + f{i}\nf{i} = {}\n",
            5 + i,
            sum.join(" + ")
        );
    }
    let history = history(&text);
    let told = |kept: &[Vec<String>]| {
        let mut search = LoopSearch::of_run(&history).unwrap();
        assert!(search.advance(u64::MAX));
        search.finish(kept)
    };
    let found = told(&[]);
    assert_eq!(found.found, 409);
    let many = found.loops.len();
    // Each set of the stocks, by its bits, with the flows between them.
    let around = |set: usize| -> Vec<String> {
        let of = (0..n).filter(|i| set >> i & 1 == 1);
        of.flat_map(|i| [format!("s{i}"), format!("f{i}")])
            .collect()
    };
    let is_told = |of: &Loops, names: &[String]| {
        let same = |l: &crate::loops::Loop| {
            l.chain.len() == names.len() && l.chain.iter().all(|s| names.contains(&s.name))
        };
        of.loops.iter().any(same)
    };
    let sets = (0..1 << n).map(around).filter(|names| names.len() > 2);
    let left = sets.clone().find(|names| !is_told(&found, names));
    let left = left.expect("some are too weak to be told");
    let more = told(&[left.clone(), vec!["nobody".into()]]);
    assert!(is_told(&more, &left) && more.loops.len() > many);
    let others = sets.filter(|names| *names != left);
    assert!(
        others
            .into_iter()
            .all(|names| is_told(&more, &names) == is_told(&found, &names))
    );
}

/// The loops are of the run they are asked of: with the numbers it was given,
/// from the steps it was given them at, and as far as it went.
#[test]
fn a_run_is_made_again_as_it_was() {
    let head = "run 0 to 12 by 1\nstock s = 10 + in - out\nin = birth * s\nout = 0.1 * s * s / 50";
    let mut given = ready(&format!("{head}\nbirth = 0.3"));
    let birth = place(&given, "birth");
    given.set(birth, 0.2);
    given.start().unwrap();
    given.to_step(4.0).unwrap();
    given.set(birth, 0.5);
    given.set(birth, 0.4);
    given.to_step(9.0).unwrap();
    let half = loops_of(&given.history());
    given.clear();
    given.to_end().unwrap();
    let whole = loops_of(&given.history());
    // The same by an equation, which is as it was a step ago when a link is
    // scored.
    let written = loops(&format!(
        "{head}\nbirth = IF TIME < 4 THEN 0.2 ELSE IF TIME < 9 THEN 0.4 ELSE 0.3"
    ));
    assert_eq!((half.times.len(), whole.times.len()), (9, 13));
    assert_eq!((whole.loops.len(), written.loops.len()), (2, 2));
    for (a, b) in whole.loops.iter().zip(&written.loops) {
        assert_eq!(a.chain, b.chain);
        near(&a.score, &b.score);
    }
    for l in &half.loops {
        let same = whole.loops.iter().find(|w| w.chain == l.chain);
        near(&l.score, &same.unwrap().score[..9]);
    }
    // After a reset it begins again with what it was given last.
    given.set(birth, 0.6);
    given.reset();
    given.to_end().unwrap();
    let again = loops_of(&given.history());
    let written = loops(&format!("{head}\nbirth = 0.6"));
    assert_eq!(again.loops, written.loops);
}

/// A link between arrays has a sign where all their elements agree on it, and none
/// where one does not, however little that one is of it all. One that turns for a
/// moment is mostly what it was the rest of the time.
#[test]
fn a_link_whose_elements_go_different_ways_has_no_sign() {
    let of = |rates: [f64; 3]| {
        let [a, b, c] = rates;
        let text = format!(
            "dim R = a b c\nrun 0 to 5 by 1\nk[R.a] = {a}\nk[R.b] = {b}\nk[R.c] = {c}\nstock s[R] = 10 + f\nf[R] = s * k\nmany = SUM(s[*] * k[*])"
        );
        let before = links(&ready(&text).history()).unwrap().links;
        let find = |to: &str| {
            let of = before.iter().find(|l| l.from == "s" && l.to == to);
            (of.unwrap().sign, link(&text, "s", to).sign)
        };
        (find("f"), find("many"))
    };
    let (up, down, none) = (Sign::Plus, Sign::Minus, Sign::Mixed);
    assert_eq!(of([0.1, 0.1, 0.2]), ((up, up), (up, up)));
    // The stocks that shrink go down, and with them what they are multiplied by.
    assert_eq!(of([-0.1, -0.1, -0.2]), ((down, down), (down, down)));
    // What the elements of a sum make together, whichever way each goes, a run can
    // tell.
    assert_eq!(of([0.1, 0.1, -0.001]), ((none, none), (none, up)));

    let turns = |last: f64| {
        let text = format!(
            "run 0 to 20 by 1\nx = TIME\ng = IF TIME < 10 THEN 1 ELSE {last}\ny = IF TIME < 10 THEN 0 ELSE 50 * TIME\nz = x * g + y"
        );
        link(&text, "x", "z").sign
    };
    assert_eq!(turns(-0.004), Sign::MostlyPlus);
    assert_eq!(turns(-4.0), Sign::Mixed);
}

/// Where there are more loops than are told, the strongest of each group is told all
/// the same, however little it competes with, and once for the elements of an array;
/// and it is told how many there are.
#[test]
fn a_loop_that_is_all_that_drives_its_stock_is_told_before_others() {
    let all_to_all = "stock a = 1 + fa\nstock b = 2 + fb\nstock c = 3 + fc\nfa = 0.01 * a + 0.02 * b - 0.03 * c\nfb = 0.01 * b - 0.02 * a + 0.03 * c\nfc = 0.03 * a - 0.02 * b - 0.01 * c";
    let text = format!(
        "dim R = 3\nrun 0 to 9 by 1\n{all_to_all}\nstock pop = 10 + births\nbirths = 0.1 * pop\nstock t[R] = R + grow - fall\ngrow[R] = 0.1 * t\nfall[R] = 0.01 * t * t"
    );
    let history = history(&text);
    let told = |most: usize| {
        let ask = Ask {
            most,
            ..Ask::default()
        };
        let mut search = LoopSearch::of_run_within(&history, ask).unwrap();
        assert!(search.advance(u64::MAX));
        search.finish(&[])
    };
    let all = told(200);
    // Eight of three stocks that all feed each other and themselves, one of the
    // people, and two for each element.
    assert_eq!((all.loops.len(), all.worth, all.lines), (15, 15, Some(11)));
    assert_eq!(all.families.len(), 11);
    let of_element = |l: &Loop| l.chain.iter().any(|s| s.name.contains('['));
    for most in [3, 5, 8] {
        let some = told(most);
        assert_eq!(
            (some.families.len(), some.worth, some.lines),
            (most, 15, Some(11))
        );
        let has = |stock: &str| {
            let on = |l: &&Loop| l.chain.iter().any(|s| s.name == stock);
            some.loops.iter().find(on)
        };
        let births = has("pop").expect("the people have a loop");
        assert!(!births.competes && some.families[births.family].loops == 1);
        // The strongest of the three that all feed each other.
        let first = all.loops.iter().find(|l| !of_element(l)).unwrap();
        assert!(some.loops.iter().any(|l| l.chain == first.chain), "{most}");
        // And the stronger of the two that each element has, with all its elements.
        let of_arrays = some.families.iter().filter(|f| f.loops == 3);
        let of_arrays: Vec<usize> = of_arrays.map(|f| f.told.len()).collect();
        assert!(
            !of_arrays.is_empty() && of_arrays.iter().all(|&n| n == 3),
            "{of_arrays:?}"
        );
        assert!(most > 3 || of_arrays.len() == 1);
    }
    // Where there is no room for every element's loop, each family has its first,
    // and it is known how many there are.
    let ask = Ask {
        told: 13 * all.times.len(),
        ..Ask::default()
    };
    let mut search = LoopSearch::of_run_within(&history, ask).unwrap();
    assert!(search.advance(u64::MAX));
    let some = search.finish(&[]);
    assert_eq!((some.loops.len(), some.families.len()), (13, 11));
    assert!(some.families.iter().all(|f| !f.told.is_empty()));
    assert_eq!(some.families.iter().map(|f| f.loops).sum::<usize>(), 15);
}

/// Where to score every row would be too much, one in so many is, and every series
/// still has a value for each row that was saved: at a row that was not scored the
/// one of the last that was. Leads change hands only where there was a score.
#[test]
fn a_row_that_was_not_scored_has_the_value_of_the_last_one_that_was() {
    let text = "dim R = 2\nrun 0 to 20 by 0.5\nstock s = 10 + in - out\nin = 0.4 * s\nout = 0.004 * s * s\nstock t[R] = R + grow\ngrow[R] = 0.1 * t";
    let history = history(text);
    let within = |scores: usize| {
        let ask = Ask {
            scores,
            ..Ask::default()
        };
        let mut search = LoopSearch::of_run_within(&history, ask).unwrap();
        assert!(search.advance(u64::MAX));
        (search.finish(&[]), links_within(&history, ask).unwrap())
    };
    let (all, all_links) = within(usize::MAX);
    let (some, some_links) = within(150);
    assert_eq!((all.every, all_links.every), (1, 1));
    let rows = all.times.len();
    assert_eq!(
        (rows, some.times.len(), some_links.times.len()),
        (41, 41, 41)
    );
    assert_eq!((&some.times, &some_links.times), (&all.times, &all.times));

    let check = |some: &[f64], all: &[f64], every: usize| {
        assert!(every > 1 && every < 20 && some.len() == rows);
        for (row, v) in some.iter().enumerate() {
            assert_eq!(*v, all[row / every * every], "{row} of every {every}");
        }
    };
    assert_eq!(some.loops.len(), all.loops.len());
    for l in &some.loops {
        let same = all.loops.iter().find(|a| a.chain == l.chain).unwrap();
        check(&l.score, &same.score, some.every);
        check(&l.share, &same.share, some.every);
    }
    for f in &some.families {
        let same = all.families.iter().find(|a| a.id == f.id).unwrap();
        check(&f.score, &same.score, some.every);
        check(&f.share, &same.share, some.every);
    }
    for (some, all) in some_links.links.iter().zip(&all_links.links) {
        check(&some.score, &all.score, some_links.every);
        check(&some.share, &all.share, some_links.every);
    }
    let of = |loops: &Loops| -> Vec<(usize, usize)> {
        let periods = led(loops, 0);
        periods.iter().map(|p| (p.first, p.last)).collect()
    };
    let (all, periods) = (of(&all), of(&some));
    assert_eq!((all.len(), periods.len()), (2, 2));
    assert_eq!((periods[0].0, periods[1].0 % some.every), (some.every, 0));
    assert_eq!((periods[1].0, periods[1].1), (periods[0].1 + 1, 40));
    assert!(periods[1].0.abs_diff(all[1].0) < some.every);
}

/// What a source does by several ways that cancel is nothing, though what is left
/// of them by rounding is all that happens to the target.
#[test]
fn ways_that_cancel_but_for_rounding_are_no_effect() {
    let text = "dim Way = a b c\nrun 0 to 6 by 1\nstock s = 10 + f\nf = 0.3 * s\nw[Way.a] = 0.1\nw[Way.b] = 0.2\nw[Way.c] = 0.3\ny = SUM(w[*] * s) - 0.6 * s\nz = SUM(w[*] * s) - 0.1 * s";
    let mut run = ready(text);
    run.to_end().unwrap();
    let y = series(&run, "y");
    assert!(y.windows(2).any(|w| w[0] != w[1]) && y.iter().all(|y| y.abs() < 1e-14));
    let found = links(&run.history()).unwrap();
    let of = |to: &str| {
        let link = found.links.iter().find(|l| l.from == "s" && l.to == to);
        link.unwrap()
    };
    assert!(
        of("y")
            .score
            .iter()
            .chain(&of("y").share)
            .all(|s| *s == 0.0)
    );
    assert_eq!(of("y").sign, Sign::Mixed);
    near(&of("z").share[1..], &[1.0; 6]);
}

/// What stays the same but for rounding does not change, whatever moves the parts of
/// it: a total of stocks that flow into each other, and Vensim's own example of
/// `ACTIVE INITIAL` (test/sdeverywhere/models/active_initial), where what is wanted is
/// what is made however much there is of it.
#[test]
fn a_total_that_moves_by_rounding_is_no_effect() {
    let text = "run 0 to 40 by 1\nstock a = 1 - f\nstock b = 0.1 + f\nf = 0.07 * a\n\
        total = a + b\nout = total * 3";
    let moves = |text: &str, name: &str, from: usize| {
        let mut run = ready(text);
        run.to_end().unwrap();
        series(&run, name)[from..].windows(2).any(|w| w[0] != w[1])
    };
    assert!(moves(text, "total", 0), "it is no longer an example");
    for (from, to) in [("a", "total"), ("b", "total"), ("total", "out")] {
        assert_eq!(link(text, from, to).score, vec![0.0; 41], "{from} -> {to}");
    }
    assert!(link(text, "f", "a").score[2..].iter().all(|s| *s != 0.0));

    let text = "run 0 to 100 by 1\nstock capacity = target + rate\n\
        rate = (target - capacity) / 10\ntarget = capacity * use ^ 1\ninit target = 100\n\
        use = made / capacity\nmade = IF TIME >= 10 THEN 200 ELSE 100";
    assert!(moves(text, "target", 11), "it is no longer an example");
    let told = loops(text);
    let direct = |l: &&Loop| l.chain.len() == 2;
    let share = &told.loops.iter().find(direct).unwrap().share;
    near(&share[12..], &[-1.0; 89]);
}

/// An equation too long to be worked out in one go is taken apart into variables
/// that nobody wrote. Its links and loops are those of a short one that means the
/// same, with the same scores and signs, and no such variable is on them.
#[test]
fn a_long_equation_has_the_loops_of_a_short_one() {
    let sum = |term: &str, n: usize| vec![term; n].join(" + ");
    let deep = |inner: &str, n: usize| {
        let (open, close) = ("ABS(".repeat(n), ")".repeat(n));
        format!("{open}{inner}{close}")
    };
    for (long, short) in [
        (sum("0.0004 * s", 250), "0.1 * s".to_string()),
        (
            format!("{} - 0.02 * s", sum("0.0004 * s + 0.0001 * o", 260)),
            "0.104 * s + 0.026 * o - 0.02 * s".to_string(),
        ),
        (
            format!("{} + SUM(p[*])", sum("0.0004 * s", 250)),
            "0.1 * s + SUM(p[*])".to_string(),
        ),
        (
            format!("0.1 * {} - 0.01 * o", deep("s", 150)),
            "0.1 * ABS(s) - 0.01 * o".to_string(),
        ),
        (
            format!("0.1 * SMTH1({}, 3)", sum("0.004 * s", 250)),
            "0.1 * SMTH1(1.0 * s, 3)".to_string(),
        ),
    ] {
        let of = |flow: &str| {
            let text = format!(
                "dim R = a b\nrun 0 to 9 by 1\nstock s = 10 + f\nstock o = 5 + g\ng = 0.05 * o + 0.01 * s\nstock p[R] = R + h\nh[R] = 0.01 * p + 0.001 * s\nf = {flow}"
            );
            let history = history(&text);
            let mut structure = LoopSearch::of_structure(&history).unwrap();
            assert!(structure.advance(u64::MAX));
            (
                loops_of(&history),
                structure.finish(&[]),
                links(&history).unwrap(),
            )
        };
        let short_flow = short.clone();
        let ((long, long_made, long_links), (short, short_made, short_links)) =
            (of(&long), of(&short));
        for (long, short) in [(&long, &short), (&long_made, &short_made)] {
            assert_eq!(
                chains(long),
                chains(short),
                "{short_flow} {}",
                long.structure
            );
            for f in &short.families {
                let same = long
                    .families
                    .iter()
                    .find(|l| names(l) == names(f) && l.loops == f.loops);
                let same = same.unwrap_or_else(|| panic!("{:?}", chains(long)));
                assert_eq!(same.sign, f.sign, "{:?}", names(f));
                near(&same.score, &f.score);
                near(&same.share, &f.share);
            }
        }
        assert_eq!(long_links.links.len(), short_links.links.len());
        for (long, short) in long_links.links.iter().zip(&short_links.links) {
            let ends = |l: &Link| (l.from.clone(), l.to.clone(), l.sign);
            assert_eq!(ends(long), ends(short));
            near(&long.score, &short.score);
        }
    }
}

/// The shares of the links into a variable add up to one, whatever they go
/// through; a constant is a link that never acts.
#[test]
fn shares_of_a_target_add_up() {
    let text = "run 0 to 10 by 1\nstock s = 10 + in - out\nin = 0.1 * s + 0.3 * SMTH1(s, 3) + TIME\nout = rate * s\nrate = 0.05\nall[R] = s * R\ntotal = SUM(all[*])";
    let text = format!("dim R = 3\n{text}");
    let found = links(&history(&text)).unwrap();
    assert!(found.complete && found.times.len() == 11);
    let said = |l: &Link| format!("{} {} {:?}", l.from, l.to, l.sign);
    let said: Vec<String> = found.links.iter().map(said).collect();
    assert_eq!(
        said,
        [
            "all total Plus",
            "in s Plus",
            "out s Minus",
            "rate out Plus",
            "s all Plus",
            "s in Plus",
            "s out Plus",
        ]
    );
    for to in ["s", "in", "out", "all", "total"] {
        let of = |t: usize| {
            found
                .links
                .iter()
                .filter(|l| l.to == to)
                .map(move |l| l.share[t])
        };
        for t in 1..11 {
            let sum = of(t).map(f64::abs).sum::<f64>();
            assert!((sum - 1.0).abs() < 1e-9, "{to} at {t}: {sum}");
        }
    }
    // Of a run that has not begun there are the signs.
    let before = links(&ready(&text).history()).unwrap();
    assert_eq!(before.links.len(), 7);
    let same = before.links.iter().zip(&found.links);
    assert!(
        same.clone()
            .all(|(a, b)| (&a.from, &a.to) == (&b.from, &b.to))
    );
    assert!(
        before
            .links
            .iter()
            .all(|l| l.score.is_empty() && l.sign != Sign::None)
    );
}

/// A variable that is another by a second name shares its place in an ordinary
/// run, and is a step of its loop all the same.
#[test]
fn a_second_name_is_a_step_of_a_loop() {
    let told = loops("run 0 to 9 by 1\nstock s = 10 + f\nseen = s\nagain = seen\nf = 0.1 * again");
    assert_eq!(chains(&told), ["again f s seen"]);
}

/// A run that saves one row has nothing before it to be scored by, and is told
/// by its structure.
#[test]
fn a_run_too_short_to_score() {
    for clock in ["run 0 to 0 by 1", "run 0 to 1 by 1 save 5"] {
        let told = loops(&format!("{clock}\nstock s = 10 + f\nf = 0.1 * s"));
        assert_eq!((told.structure, told.found), (true, 1), "{clock}");
    }
}

/// The loops of a model's structure, each with its sign and what it passes that there is
/// no score for.
fn structure(text: &str) -> Vec<(String, Sign, String)> {
    let mut search = LoopSearch::of_structure(&ready(text).history()).unwrap();
    assert!(search.advance(u64::MAX));
    let told = search.finish(&[]);
    for f in &told.families {
        let own = f.told.iter().map(|&l| &told.loops[l].unscored);
        assert!(own.into_iter().all(|by| *by == f.unscored), "{f:?}");
    }
    let one = |l: &Loop| {
        let by: Vec<&str> = l.unscored.iter().map(|by| by.name()).collect();
        let alone = Loops {
            loops: vec![l.clone()],
            ..told.clone()
        };
        (chains(&alone).remove(0), l.sign, by.join(", "))
    };
    let mut all: Vec<_> = told.loops.iter().map(one).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// "Treats the instantaneous response to changing inputs as if it were the eventual
/// response" (the reference, section 7.2): a conveyor is a stock that what flows in
/// and out of changes, and what is on it moves what leaves at its end.
#[test]
fn a_conveyor_is_a_stock_whose_outflow_goes_by_what_is_on_it() {
    // There are 40 on it, 10 a step, and half of that again flows in:
    //   s    40  50  65   87.5   121.25  161.875
    //   in   20  25  32.5 43.75  60.625  80.9375
    //   out  10  10  10   10     20      25
    //   net  10  15  22.5 33.75  40.625  55.9375
    let text = "run 0 to 5 by 1\nconveyor s = 40 + in - out | len 4\nin = 0.5 * s";
    let told = loops(text);
    assert_eq!(chains(&told), ["in s", "out s"]);
    let score = |name: &str| {
        let mut all = told.loops.iter();
        let l = all.find(|l| l.chain[0].name == name).unwrap();
        assert!(l.chain[1].stock && l.unscored.is_empty(), "{l:?}");
        (l.sign, l.score.clone())
    };
    let (sign, grows) = score("in");
    assert_eq!(sign, Sign::Plus);
    near(
        &grows,
        &[0.0, 1.0, 1.0, 1.0, 16.875 / 6.875, 20.3125 / 15.3125],
    );
    // What leaves changes when what flowed in since the start comes to the end, and
    // until then what is on it does nothing to it.
    let (sign, drains) = score("out");
    assert_eq!(sign, Sign::Minus);
    near(
        &drains,
        &[0.0, 0.0, 0.0, 0.0, -10.0 / 6.875, -5.0 / 15.3125],
    );
    assert_eq!(told.groups[0].stocks, ["s"]);
    near(
        &link(text, "s", "out").score,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0],
    );
    near(&link(text, "out", "s").score, &drains);
    assert_eq!(
        structure(text),
        [
            ("in s".into(), Sign::Plus, "".into()),
            ("out s".into(), Sign::Minus, "".into())
        ]
    );
}

/// What is on it counts beside a transit time that changes too: what would leave is
/// the one over the other.
#[test]
fn what_is_on_a_conveyor_moves_its_outflow_beside_a_transit_time() {
    //   s    40  40  50  70  100  140  180
    //   in   10  20  30  40  50   60
    //   out  10  10  10  10  10   20   30
    //   s/4  10  10  12.5    25   35        and at 6 it is 180/8
    let text = "run 0 to 6 by 1\nconveyor s = 40 + in - out | len ride\nin = 10 + 10 * TIME\nride = 4 + STEP(4, 6)";
    let by_content = link(text, "s", "out");
    assert!(by_content.unscored.is_empty() && by_content.sign == Sign::Plus);
    near(
        &by_content.score,
        &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0 / 12.5],
    );
    let by_time = link(text, "ride", "out");
    let time = [Unscored::Option(ConveyorOption::TransitTime)];
    assert_eq!(
        (&by_time.unscored[..], by_time.sign),
        (&time[..], Sign::Minus)
    );
    assert_eq!(by_time.score, [0.0; 7]);
}

/// The paper has no rule for a leak, for how much a slat holds, nor for what changes
/// the way that material rides. A loop through one is known, has no score, and says what
/// it passes.
#[test]
fn a_loop_that_there_is_no_rule_for_has_no_score() {
    let (up, down, none) = (Sign::Plus, Sign::Minus, Sign::Mixed);
    let own = |more: &[(&'static str, Sign, &'static str)]| {
        let mut all = vec![("out s", down, "")];
        all.extend(more);
        all
    };
    let grows = ("in s", up, "");
    for (text, want) in [
        (
            "conveyor s = 40 + in - out | len 4\nin = 0.5 * s",
            own(&[grows]),
        ),
        (
            "conveyor s = 40 + in - out - lost! | len 4\nin = 0.5 * s\nlost = 0.1",
            own(&[grows, ("lost s", down, "a leak")]),
        ),
        // The more there is, the longer it rides, and the less leaves.
        (
            "conveyor s = 40 + in - out | len ride\nin = 0.5 * s\nride = 4 + s / 100",
            own(&[grows, ("out s ride (transit time)", up, "a transit time")]),
        ),
        (
            "conveyor s = 40 + in - out | len 4 + s / 100\nin = 9",
            own(&[("out s (transit time)", up, "a transit time")]),
        ),
        (
            "conveyor s = 40 + in - out | len 4 | arrest s > 90\nin = 9",
            own(&[
                ("in s (arrest condition)", none, "an arrest condition"),
                ("out s (arrest condition)", none, "an arrest condition"),
            ]),
        ),
        (
            "conveyor s = 40 + in - out | len 4 + TIME | sample s < 90\nin = 9",
            own(&[("out s (sample condition)", none, "a sample condition")]),
        ),
        (
            "conveyor s = 40 + in - out - lost! | len 4\nin = 9\nlost = s / 1000",
            own(&[
                ("lost s", down, "a leak"),
                ("lost s (leak fraction)", down, "a leak fraction"),
                ("out s (leak fraction)", none, "a leak fraction"),
            ]),
        ),
        (
            "conveyor s = 40 + in - out | len 4\nin = 0.2 * s[1] + 1",
            own(&[("in s", up, "the slats of a conveyor")]),
        ),
        (
            "conveyor s = 40 + in - out | len 4\nin = 0.2 * MEAN(s) + 1",
            own(&[("in s (mean)", up, "the slats of a conveyor")]),
        ),
        (
            "conveyor s = 40 + in - out | len 4\nin = 0.2 * SIZE(s) + 1",
            own(&[("in s (size)", none, "the slats of a conveyor")]),
        ),
        // All that is on it is what it is.
        (
            "conveyor s = 40 + in - out | len 4\nin = 0.2 * SUM(s)",
            own(&[("in s (sum)", up, "")]),
        ),
    ] {
        let text = &format!("run 0 to 9 by 1\n{text}");
        let mut want: Vec<_> = want
            .into_iter()
            .map(|(chain, sign, by)| (chain.to_string(), sign, by.to_string()))
            .collect();
        want.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(structure(text), want, "{text}");
        // None without a score is among those of the run, which says so.
        let told = loops(text);
        let by: BTreeSet<&str> = want
            .iter()
            .map(|w| &w.2[..])
            .filter(|by| !by.is_empty())
            .collect();
        let all: BTreeSet<&str> = told.unscored.iter().map(|by| by.name()).collect();
        assert_eq!((told.structure, all), (false, by.clone()), "{text}");
        assert!(
            told.groups.iter().all(|g| g.leaves_out != by.is_empty()),
            "{text}"
        );
        let scored = want.iter().filter(|w| w.2.is_empty()).map(|w| &w.0);
        assert!(
            chains(&told).iter().all(|c| scored.clone().any(|w| w == c)),
            "{text}"
        );
    }
}

/// A capacity is a limit like any other: what is on a conveyor leaves less room, and
/// what leaves makes some.
#[test]
fn a_capacity_makes_loops_of_its_own() {
    // It is full from the start: what flows in is what leaves.
    let text =
        "run 0 to 6 by 1\nconveyor s = 10, 20, 30, 40 + in - out | len 4 | capacity 100\nin = 50";
    assert_eq!(
        structure(text),
        [
            ("in s".into(), Sign::Minus, "".into()),
            ("in s out".into(), Sign::Plus, "".into()),
            ("out s".into(), Sign::Minus, "".into()),
        ]
    );
    near(
        &link(text, "out", "in").score,
        &[0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
    );
}

/// A conveyor that is full takes in what it lets go. What is on it does not change but
/// for the rounding of that, so no loop acts through it, whatever flows.
#[test]
fn what_is_on_a_full_conveyor_does_not_change() {
    let text = "run 0 to 20 by 0.25\nconveyor s = 17.3, 21.9, 3.77, 40.1 + in - out | len 4 | capacity 83.07\nstock v = 1 + net\nnet = 0.1 * v\nin = 90 - v";
    let mut run = ready(text);
    run.to_end().unwrap();
    let on: Vec<f64> = run.series(place(&run, "s")).collect();
    assert!(on.iter().any(|v| *v != on[0]), "it is rounded: {on:?}");
    let told = loops_of(&run.history());
    assert_eq!(chains(&told), ["net v"]);

    // What is a billionth of what is on one is a change.
    let much = "run 0 to 3 by 1\nconveyor s = 4000000 + in - out | len 4\nin = 1000000 + TIME * 0.004 + 0 * s";
    assert_eq!(link(much, "in", "s").score, [0.0, 1.0, 1.0, 1.0]);
}

/// One at rest has the loops of its structure, as any stock has.
#[test]
fn a_conveyor_at_rest_has_the_loops_of_its_structure() {
    let told = loops("run 0 to 9 by 0.25\nconveyor s = 40 + in - out | len 4\nin = s / 4");
    assert_eq!((told.structure, told.found), (true, 2));
}

/// What leaves a conveyor for a stock, and comes back by it.
#[test]
fn a_loop_goes_through_a_conveyor_and_on() {
    // The training of section 11.5 of the reference: who is hired is an apprentice
    // for four months. The loops through the workers and the one of the conveyor by
    // itself add up to what goes on at every step.
    let text = "run 0 to 24 by 1\nconveyor apprentices = 40 + hiring - finishing | len 4\nstock workers = 90 + net\nnet = finishing - leaving\nleaving = 0.1 * workers\nhiring = MAX(0, leaving + (110 - workers) / 5)";
    let told = loops(text);
    assert_eq!(
        chains(&told),
        [
            "apprentices finishing",
            "apprentices finishing net workers hiring",
            "apprentices finishing net workers leaving hiring",
            "leaving net workers",
        ]
    );
    assert_eq!(told.groups.len(), 1);
    assert_eq!(told.groups[0].stocks, ["apprentices", "workers"]);
    let signs: Vec<Sign> = told.families.iter().map(|f| f.sign).collect();
    assert!(
        signs.contains(&Sign::Minus) && told.unscored.is_empty(),
        "{signs:?}"
    );
    for t in 0..25 {
        let sum: f64 = told.loops.iter().map(|l| l.share[t].abs()).sum();
        assert!(sum == 0.0 || (sum - 1.0).abs() < 1e-9, "{t}: {sum}");
    }
    // And in two conveyors, each of which waits for nothing of the other.
    let ring =
        "run 0 to 9 by 1\nconveyor a = 1, 2, 4 + y - x | len 3\nconveyor b = 3, 5 + x - y | len 2";
    let told = loops(ring);
    assert_eq!(chains(&told), ["a x", "a x b y", "b y"]);
}

/// Each element of an array of conveyors has loops of its own, and a conveyor in a
/// module has them there.
#[test]
fn conveyors_in_arrays_and_modules_have_loops() {
    let array = "run 0 to 9 by 1\ndim D = p q\nk[p] = 0.5\nk[q] = 0.1\nconveyor s[D] = 40 + in - out | len 4\nin[D] = k[D] * s[D]";
    let told = loops(array);
    assert_eq!(
        chains(&told),
        ["in[p] s[p]", "in[q] s[q]", "out[p] s[p]", "out[q] s[q]"]
    );
    assert_eq!((told.groups.len(), told.families.len()), (2, 2));
    let alone = loops("run 0 to 9 by 1\nconveyor s = 40 + in - out | len 4\nin = 0.5 * s");
    let of = |told: &Loops, name: &str| {
        let mut all = told.loops.iter();
        all.find(|l| l.chain[0].name == name).unwrap().score.clone()
    };
    near(&of(&told, "out[p]"), &of(&alone, "out"));
    let module = "run 0 to 9 by 1\nh = 0.5\nmodule m = sub k<-h\nmodel sub\nk = 0\nconveyor s = 40 + in - out | len 4\nin = k * s";
    let told = loops(module);
    assert_eq!(chains(&told), ["m\u{b7}in m\u{b7}s", "m\u{b7}out m\u{b7}s"]);
    near(&of(&told, "m\u{b7}out"), &of(&alone, "out"));
}

/// What a discrete conveyor keeps of a unit is the conveyor: a loop that goes by that is
/// the one that a person drew, and has its score too.
#[test]
fn what_a_conveyor_keeps_makes_no_loop_of_its_own() {
    let text = "run 0 to 8 by 0.5\nconveyor a = 40 + in - out | len 4 | discrete | limit 12\nin = 0.36 * a";
    let told = loops(text);
    assert_eq!(chains(&told), ["a in", "a out"]);
    assert_eq!(structure(text).len(), 2);
    let own = told.loops.iter().find(|l| l.chain[1].name == "in").unwrap();
    let both = times(&link(text, "a", "in").score, &link(text, "in", "a").score);
    near(&own.score, &both);
    // At the third step the part of a unit takes the one way and the rest the other.
    near(
        &own.score[..6],
        &[0.0, 1.0 / 12.0, 0.0, 41.0 / 336.0, 0.0, 55.0 / 552.0],
    );
}

/// A run that stopped has the loops of what there is of it, the step that it could not
/// go on from too.
#[test]
fn a_run_that_stopped_has_loops() {
    let text = |end: &str, at: &str| {
        format!(
            "run 0 to {end} by 1\nconveyor s = 40 + in - out | len 4 - STEP(4, {at})\nin = 0.5 * s"
        )
    };
    let mut run = ready(&text("9", "6"));
    assert!(run.to_end().is_err());
    let told = loops_of(&run.history());
    let whole = loops(&text("6", "7"));
    assert_eq!((told.times.len(), run.rows()), (7, 7));
    assert_eq!(chains(&told), chains(&whole));
    for (told, whole) in told.loops.iter().zip(&whole.loops) {
        // What leaves goes by the time that is none now.
        near(&told.score[..6], &whole.score[..6]);
    }
    near(&told.loops[0].score, &whole.loops[0].score);
}
