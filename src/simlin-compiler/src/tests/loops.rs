// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a score, a share and a loop are, on small models whose answer can be
//! worked out by hand. `loops_written_out` holds random models to the
//! definition.

use super::*;
use crate::loops::{Family, Link, LoopSearch, Loops, Named, Sign, links};
use crate::run::History;

/// The whole run of a model.
#[track_caller]
fn history(text: &str) -> History {
    let mut run = ready(text);
    run.to_end().unwrap();
    run.history()
}

#[track_caller]
fn loops_named(history: &History, named: &[Named]) -> Loops {
    let mut search = LoopSearch::of_run(history).unwrap();
    assert!(search.advance(u64::MAX));
    search.finish(named)
}

#[track_caller]
fn loops(text: &str) -> Loops {
    loops_named(&history(text), &[])
}

#[track_caller]
fn link(text: &str, from: &str, to: &str) -> Link {
    let all = links(&history(text)).unwrap();
    let found = all
        .links
        .into_iter()
        .find(|l| (&l.from[..], &l.to[..]) == (from, to));
    found.unwrap_or_else(|| panic!("no link from {from} to {to}\n{text}"))
}

#[track_caller]
fn near(got: &[f64], want: &[f64]) {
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
    let last = one.groups[0].periods.last().unwrap();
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
            assert_eq!((g.meets, g.periods.is_empty()), (meets, meets), "{limit}");
        }
        assert_eq!(parts.families.len(), 2, "{limit}");
    }
    // A total of what does not feed it back is no meeting.
    let apart = loops(&format!(
        "{clock}stock pop[R] = 2.5 + grow\ngrow[R] = 0.1 * pop[R]\ntotal = SUM(pop[*])"
    ));
    assert!(
        apart
            .groups
            .iter()
            .all(|g| !g.meets && g.periods.len() == 1)
    );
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
    let forms: [Form; 9] = [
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
    assert_eq!(loops_named(&run.history(), &[]).found, 200);
    assert_eq!(loops_named(&history, &[]).found, 200);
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
/// make, signed by trying each link.
#[test]
fn a_model_at_rest_is_told_by_its_structure() {
    let text = |start: &str| {
        format!(
            "run 0 to 10 by 1\nstock s = {start} + in - out\nstock t = 7 + wander\nin = 0.1 * s\nout = 0.1 * s * (s / 50) ^ 2\nwander = (7 - t) * odd\nodd = ABS(t - 7)"
        )
    };
    let named = [Named {
        name: "mine".into(),
        variables: vec!["s".into(), "out".into()],
    }];
    let rest = loops_named(&history(&text("50")), &named);
    assert!(rest.structure && rest.complete && rest.times.is_empty());
    let said = |told: &Loops| -> Vec<(String, Sign, Option<String>)> {
        let of = told.loops.iter().map(|l| {
            let names: Vec<&str> = l.chain.iter().map(|s| &s.name[..]).collect();
            (names.join(" "), l.sign, l.name.clone())
        });
        let mut all: Vec<_> = of.collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    // Where `t` stands it pulls neither way, and `odd` grows on both sides.
    assert_eq!(
        said(&rest),
        [
            ("in s".into(), Sign::Plus, None),
            ("odd wander t".into(), Sign::Mixed, None),
            ("out s".into(), Sign::Minus, Some("mine".into())),
            ("t wander".into(), Sign::Mixed, None),
        ]
    );
    let moves = loops_named(&history(&text("40")), &named);
    assert_eq!(
        said(&moves),
        [
            ("in s".into(), Sign::Plus, None),
            ("out s".into(), Sign::Minus, Some("mine".into())),
        ]
    );
    // The loops of the structure can be asked for of a run that moves, and of
    // one that has not begun.
    for history in [history(&text("40")), ready(&text("40")).history()] {
        let mut search = LoopSearch::of_structure(&history).unwrap();
        assert!(search.advance(u64::MAX));
        assert_eq!(search.finish(&[]).loops.len(), 4);
    }
}

/// A stock that goes past every number has not stood still.
#[test]
fn a_run_that_overflows_is_not_at_rest() {
    let told = loops("run 0 to 12 by 1\nstock s = 10 + f\nf = s * s");
    assert_eq!((told.structure, told.found), (false, 1));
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
    let half = loops_named(&given.history(), &[]);
    given.clear();
    given.to_end().unwrap();
    let whole = loops_named(&given.history(), &[]);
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
    let again = loops_named(&given.history(), &[]);
    let written = loops(&format!("{head}\nbirth = 0.6"));
    assert_eq!(again.loops, written.loops);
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
