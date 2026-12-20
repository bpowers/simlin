// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The examples of issues about loops and conveyors (`gh issue view 1042`), each with
//! what it asks for. What an issue wants of a host, of a file, or of a large model, is
//! tested there.

use super::loops::{link, loops, near};
use super::*;
use crate::loops::{Family, Step};

/// A family by the variables around it, how many loops it is, and shares that are
/// known of it or of one of its loops: whose, at which row, and how much.
type Told<'a> = (&'a str, usize, &'a [(&'a str, usize, f64)]);

/// The variables around a family, each with the functions that are on the way to the
/// next.
fn around(family: &Family) -> String {
    let step = |s: &Step| [vec![s.name.clone()], s.via.clone()].concat().join("/");
    let steps: Vec<String> = family.chain.iter().map(step).collect();
    steps.join(" ").replace('\u{b7}', ".")
}

const TOTAL: &str = "dim P = p1 p2 p3\nrun 0 to 10 by 1\nstock inventory[P] = 100 + production - shipments\nproduction[P] = base * pressure\nshipments[P] = inventory * 0.2\nbase[p1] = 10\nbase[p2] = 40\nbase[p3] = 60\npressure = total / 300\ntotal = SUM(inventory[*])";
const MAPPED: &str = "dim State = s1 s2 s3\ndim Region = r1 r2 r3\nmap State -> Region: s1=r1 s2=r2 s3=r3\nstock pop[State] = State + f\nx[Region] = pop[State] * 0.1\nf[State] = x[Region]";
const LAG: &str = "run 0 to 6 by 1\ndriver = 1 + 0.5 * reader\nmodule sub = lag in<-driver\nreader = sub.out\nmodel lag\nin = 0\nout = PREVIOUS(in, 0)";
const PERCEIVED: &str = "run 0 to 8 by 1\nseen = SMTH1(demand, 3, 90)\nexpected = SMTH1(cost, 5, 12)\nprice = expected * seen / normal\ndemand = normal * (10 / price) ^ 0.5\ncost = 10 * demand / 100\nnormal = 100";
const SMOOTHED: &str =
    "run 0 to 6 by 1\nsmoothed = SMTH1(driver, 3, 6)\ndriver = 10 - 0.5 * smoothed + STEP(1, 2)";
const SQUARE: &str = "dim A = r1 r2\ndim B = c1 c2\ncube[A,A,B] = 0.0001 * pop[A,A]\nstock pop[A,A] = 100 + x\nx[A,A] = SUM(cube[A,A,*])";
const COLUMN: &str = "dim D = a b\ndim E = c d\nrun 0 to 4 by 1\nfirst[a,c] = 1\nfirst[a,d] = 2\nfirst[b,c] = 3\nfirst[b,d] = 5\nother[a,c] = 7\nother[a,d] = 11\nother[b,c] = 13\nother[b,d] = 17\nstock m[D,E] = first + fm\nstock n[D,E] = other + fn\nidx = IF TIME > 2 THEN 1 ELSE 2\ny[D] = SUM(m[D,*] * n[D,idx]) * 0.01\nfm[D,E] = y[D] * 0.1\nfn[D,E] = y[D] * 0.2";
const SLOTS: &str = "dim R = nyc boston la\ndim S = s1 s2\nrun 0 to 6 by 1\nstock counter = 0 + one\none = 1\ndrive = 1 + counter\nctr = 1 + INT(counter) MOD 2\nq[s1] = drive\nq[s2] = 10 * drive\ngrowth[nyc] = pop[nyc] * 0.01\ngrowth[boston] = q[ctr] * 0.002\ngrowth[la] = pop[la] * 0.03\nstock pop[R] = 10 + growth";
const TWICE: &str = "dim R = nyc boston la\nrun 0 to 5 by 1\nspill = 0.01\nstart[R] = 100 * R\nstock pop[R] = start + growth\ngrowth[R] = pop * 0.02 + pop[nyc] * spill";
const BESIDE: &str = "dim R = nyc boston la\nrun 0 to 5 by 1\nstart[R] = 100 * R\nstock pop[R] = start + growth\ngrowth[R] = pop[R] * 0.02 * (1 - MEAN(pop[*]) / 1000)";

/// Which loops each example has, those of an array as one, and what is known of
/// their shares.
#[test]
fn the_examples_of_issues_have_their_loops() {
    let rows: &[(u32, &str, &[Told])] = &[
        (
            658,
            TOTAL,
            &[
                ("inventory shipments", 3, &[]),
                ("inventory total pressure production", 3, &[]),
            ],
        ),
        (658, MAPPED, &[("f pop x", 3, &[("pop[s2]", 1, 1.0)])]),
        (
            747,
            SMOOTHED,
            &[("driver/smth1 smoothed", 1, &[("", 1, -1.0)])],
        ),
        (
            773,
            LAG,
            &[(
                "driver sub.in/previous sub.out reader",
                1,
                &[("", 1, 0.0), ("", 2, 1.0)],
            )],
        ),
        // Each of the two did a part, and neither all.
        (
            774,
            PERCEIVED,
            &[
                ("demand/smth1 seen price", 1, &[("", 1, -0.727)]),
                ("cost/smth1 expected price demand", 1, &[("", 1, -0.273)]),
            ],
        ),
        (
            1017,
            SQUARE,
            &[("cube x pop", 8, &[("pop[r1,r2]", 1, 0.5)])],
        ),
        // The shares that the issue works out by hand, and at the step at which
        // the column changes nothing turns round.
        (
            1042,
            COLUMN,
            &[
                (
                    "fm m/sum y",
                    4,
                    &[("m[a,c]", 1, 0.393), ("m[a,d]", 1, 0.393)],
                ),
                (
                    "fn n/sum y",
                    4,
                    &[
                        ("n[a,c]", 1, 0.0),
                        ("n[a,d]", 1, 0.214),
                        ("n[a,d]", 3, 0.22),
                    ],
                ),
            ],
        ),
        (
            1060,
            SLOTS,
            &[(
                "growth pop",
                2,
                &[("pop[nyc]", 1, 1.0), ("pop[la]", 6, 1.0)],
            )],
        ),
        (1061, TWICE, &[("growth pop", 3, &[("pop[nyc]", 1, 1.0)])]),
        // A reduction is a node, so what goes through it is a loop of its own.
        (
            1061,
            BESIDE,
            &[
                ("growth pop", 3, &[("", 1, 0.923)]),
                ("growth pop/mean", 3, &[("", 1, -0.077)]),
            ],
        ),
    ];
    for (issue, text, want) in rows {
        let told = loops(text);
        assert_eq!(told.families.len(), want.len(), "#{issue}");
        for (chain, count, shares) in *want {
            let family = told.families.iter().find(|f| around(f) == *chain);
            let all = || told.families.iter().map(around).collect::<Vec<_>>();
            let family = family.unwrap_or_else(|| panic!("#{issue} {chain}: {:?}", all()));
            assert_eq!(family.loops, *count, "#{issue} {chain}");
            for (whose, row, want) in *shares {
                let is_it = |l: &&crate::loops::Loop| {
                    told.families[l.family].id == family.id
                        && l.chain.iter().any(|s| s.name == *whose)
                };
                let one = told.loops.iter().find(is_it).map(|l| &l.share);
                let got = one.unwrap_or(&family.share)[*row];
                assert!(
                    (got - want).abs() < 0.001,
                    "#{issue} {chain} {whose}: {got}"
                );
            }
        }
        // #672: at each step what the loops of an array did adds up to all there is,
        // whichever of its elements did the most.
        let rows = told.families[0].share.len();
        for row in 1..rows {
            let sum: f64 = told.families.iter().map(|f| f.share[row].abs()).sum();
            assert!(
                sum == 0.0 || (sum - 1.0).abs() < 1e-9,
                "#{issue}: {sum} at {row}"
            );
        }
    }
}

/// What the example of an issue has is what the same model has written another way.
#[test]
fn the_examples_of_issues_mean_what_they_say() {
    let module = "dim R = a b\ndim C = x y\nrun 0 to 6 by 1\nstock s = 10 + f - g\nf = 0.01 * m.o\ng = 0.05 * s\nmodule m = inner in<-s\nmodel inner\nin = 0\npop[a,x] = in\npop[a,y] = 2 * in\npop[b,x] = 3 * in\npop[b,y] = in * in * 0.01\nout[R] = 1 + SUM(pop[R,*])\no = SUM(out[*])";
    let flat = "dim R = a b\ndim C = x y\nrun 0 to 6 by 1\nstock s = 10 + f - g\nf = 0.01 * o\ng = 0.05 * s\npop[a,x] = s\npop[a,y] = 2 * s\npop[b,x] = 3 * s\npop[b,y] = s * s * 0.01\nout[R] = 1 + SUM(pop[R,*])\no = SUM(out[*])";
    let (module, flat) = (loops(module), loops(flat));
    assert_eq!(module.families.len(), 2, "#768");
    for (a, b) in module.families.iter().zip(&flat.families) {
        assert_eq!(a.loops, b.loops, "#768");
        near(&a.score, &b.score);
    }

    // A dimension that no equation has changes nothing, whatever its elements are
    // called.
    let looked_up = "dim D = a1 a2\nrun 0 to 4 by 1\ntable g[a1] = (0,0) (1,10) (2,20)\ntable g[a2] = (0,0) (1,100) (2,200)\nidx = 1 + INT(TIME) MOD 2\ninflow = 1\nstock src = 1 + inflow\ny = LOOKUP(g[idx], src) + 0 * idx";
    let picked = "dim R = nyc boston\ndim A = young old\ndim S = s1 s2\nrun 0 to 5 by 1\nstock counter = 0 + one\none = 1\ndrive = 1 + counter\nctr = 1 + INT(counter) MOD 2\nq[s1] = drive\nq[s2] = 10 * drive\ngrowth[R] = pop[R,young] * 0.1 + q[ctr] * 0.002 + 0 * ctr\nstock pop[R,A] = 10 + in\nin[R,A] = growth[R] * 0.5";
    for (text, dim, from, to) in [
        (looked_up, "dim B = idx spare", "src", "y"),
        (picked, "dim B = ctr spare", "pop", "growth"),
        (picked, "dim B = ctr spare", "ctr", "growth"),
    ] {
        let with = link(&format!("{dim}\n{text}"), from, to).score;
        assert_eq!(link(text, from, to).score, with, "#984 {from} {to}");
    }
    check(&[(looked_up, "y", &[10.0, 200.0, 20.0, 200.0, 20.0])]);
    let of_src = link(looked_up, "src", "y").score;
    near(&of_src, &[0.0, 10.0 / 190.0, 0.0, 0.0, 0.0]);

    // Two of the three elements read the source's own, and one nothing of it.
    near(&link(SLOTS, "pop", "growth").score[1..], &[2.0 / 3.0; 6]);
}

/// The numbers that the examples about conveyors have, worked out by hand.
#[test]
fn the_examples_of_issues_have_conveyors_that_do_what_they_say() {
    // #865: 100 a step rides one, and at 5 the table has 0.05 of it leak.
    let table = "run 0 to 6 by 1\nin = 100\nconveyor s = 0 + in - out - lost! | len 1\nlost = (0,0) (10,0.1) of TIME";
    // #940: a conveyor in a module, used twice.
    let module = "run 0 to 5 by 1\nmodule a = line in<-x\nmodule b = line in<-y\nx = 3\ny = TIME\nmodel line\nin = 0\nconveyor s = 0 + in - out | len 2";
    // #942: a third of a person a step is one in some steps, and none in the others.
    let whole = "run 0 to 6 by 1\nin = 0\nconveyor s = 20 + in - out - lost!whole | len 20 | exponential\nlost = 0.02";
    // #944: the deaths of two stages, a tenth of the first in each step and half of
    // what comes to the second, added up, and what they were a step ago.
    let deaths = "dim D = x y\nrun 0 to 4 by 1\nin[x] = IF TIME = 0 THEN 100 ELSE 0\nin[y] = IF TIME = 0 THEN 50 ELSE 0\nconveyor p[D] = 0 + in - on - early! | len 2 | exponential\nearly[D] = 0.1\nconveyor q[D] = 0 + on - out - late! | len 1\nlate[D] = 0.5\ndeaths = SUM(early[*]) + SUM(late[*])\nbefore = PREVIOUS(deaths, 0)\nstock dead = 0 + deaths";
    check(&[
        (table, "lost", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        (table, "out", &[0.0, 99.0, 98.0, 97.0, 96.0, 95.0, 94.0]),
        (module, "a\u{b7}out", &[0.0, 0.0, 3.0]),
        (module, "b\u{b7}out", &[0.0, 0.0, 0.0, 1.0, 2.0, 3.0]),
        (deaths, "deaths", &[0.0, 15.0, 13.5, 60.75, 0.0]),
        (deaths, "before", &[0.0, 0.0, 15.0, 13.5, 60.75]),
        (deaths, "dead", &[0.0, 0.0, 15.0, 28.5, 89.25]),
    ]);
    let mut run = ready(whole);
    run.to_end().unwrap();
    let lost = series(&run, "lost");
    assert!(lost.iter().all(|l| *l == 0.0 || *l == 1.0), "#942 {lost:?}");
    assert!(lost.contains(&0.0) && lost.contains(&1.0), "#942 {lost:?}");
}

/// What two of them ask to be refused is refused, with a sentence.
#[test]
fn the_examples_of_issues_are_refused_where_they_ask_for_it() {
    let two =
        "conveyor s = 0 + in - out - lost!(0.5) | len 1\nin = 100\nlost = (0,0) (10,0.1) of TIME";
    // #947: nothing comes onto a conveyor that stands still, since one that is fed by
    // another cannot be made to.
    let still = "conveyor a = 9 - b - lost!whole | len 9\nlost = 0.5\nconveyor s = 0 + lost - out | len 3 | arrest TIME > 2";
    for (issue, text, whose, says) in [
        (
            865,
            two,
            "lost",
            "the leak has a fraction of its own, and a table to look one up in: only one of them can say how much leaks",
        ),
        (
            947,
            still,
            "s",
            "a conveyor that another one feeds cannot be arrested, and 'lost' comes from one",
        ),
    ] {
        let found = compile(text, Limits::default()).unwrap_err();
        let told: Vec<_> = found
            .iter()
            .map(|f| (f.variable.as_deref(), &f.message[..]))
            .collect();
        assert_eq!(told, [(Some(whose), says)], "#{issue}");
    }
}

/// #938: a run that one conveyor stops is as it was before the step for every other,
/// however often it is asked to go on; and it goes on from its start with a time that
/// it can be.
#[test]
fn a_run_that_stops_is_not_half_a_step_on() {
    let text = "run 0 to 9 by 1\nconveyor a = 1, 2, 3, 4 + in - x | len 4\nin = 5 + TIME\nlong = 3\nconveyor b = 6 + in2 - y | len IF TIME < 3 THEN 2 ELSE long\nin2 = 1";
    let short = Limits {
        slats: 4.0,
        ..Limits::default()
    };
    let (compiled, specs) = compile(text, short).unwrap();
    let mut run = Run::new(compiled, specs).unwrap();
    run.to_end().unwrap();
    let whole: Vec<Vec<f64>> = ["a", "x", "b", "y"].map(|n| series(&run, n)).into();
    run.reset();
    run.set(place(&run, "long"), 9.0);
    let why = run.to_end().unwrap_err();
    assert_eq!((run.rows(), why.variable.as_deref()), (4, Some("b")));
    let stands = |run: &Run| ["a", "x", "b", "y"].map(|n| run.value(place(run, n)));
    let was = stands(&run);
    assert_eq!(was, [0, 1, 2, 3].map(|v| whole[v][3]));
    for _ in 0..3 {
        assert_eq!(run.to_end().unwrap_err(), why);
        assert_eq!((stands(&run), run.rows()), (was, 4));
    }
    run.reset();
    run.set(place(&run, "long"), 3.0);
    run.to_end().unwrap();
    for (name, want) in ["a", "x", "b", "y"].into_iter().zip(&whole) {
        assert_eq!(series(&run, name), *want, "{name}");
    }
}
