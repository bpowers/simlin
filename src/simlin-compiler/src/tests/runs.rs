// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A run that stops and goes on, and numbers it is given.

use super::*;
use crate::project::{At, Clause, Kind, Variable};
use crate::run::Method;
use simlin_base::datamodel::{Dimension, DimensionElements};

const POND: &str = "run 0 to 10 by 0.5 save 1\nrate = 0.2\nfish0 = 5\nstock fish = fish0 + births\nbirths = fish * rate\nstill = rate * 10\nlast = PREVIOUS(fish, -1)\nlate = DELAY(fish, 2, 0)";

/// The bits of every value in every row.
fn all(run: &Run) -> Vec<(String, Vec<u64>)> {
    let values = run.compiled().values();
    values
        .into_iter()
        .map(|(n, at)| (n, run.series(at).map(f64::to_bits).collect()))
        .collect()
}

/// Stopping anywhere, any number of times, changes no bit of what a run gives.
#[test]
fn a_run_in_parts_is_the_same_run() {
    for method in [Method::Euler, Method::RungeKutta2, Method::RungeKutta4] {
        let (compiled, specs) = compile(POND, Limits::default()).unwrap();
        let mut whole = Run::new(compiled, Specs { method, ..specs }).unwrap();
        let mut parts = whole.clone();
        whole.to_end().unwrap();
        assert_eq!((whole.rows(), whole.last_step()), (11, 20));
        parts.start().unwrap();
        for limit in [0.0, 0.5, 1.0, 1.0, 7.0, 6.0, 7.2, 19.0] {
            parts.to_step(limit).unwrap();
        }
        let mut fork = parts.clone();
        parts.to_end().unwrap();
        fork.to_step(100.0).unwrap();
        assert_eq!(all(&parts), all(&whole), "{method:?}");
        assert_eq!(all(&fork), all(&whole), "{method:?}");
        // Over, it takes no step, and again it is the same.
        parts.to_end().unwrap();
        assert_eq!(parts.rows(), 11);
        parts.reset();
        assert_eq!(parts.rows(), 0);
        parts.to_end().unwrap();
        assert_eq!(all(&parts), all(&whole), "{method:?} again");
    }
}

/// Where it stands, everything is of the step that it takes next.
#[test]
fn a_run_stands_at_a_step_it_has_not_taken() {
    let mut run =
        ready("run 0 to 3 by 1\nstock s = 10 + f\nf = 2\nt = TIME\ny = s + t\np = PREVIOUS(y, -1)");
    let see = |run: &Run| ["time", "s", "y", "p"].map(|n| run.value(place(run, n)));
    run.start().unwrap();
    assert_eq!((see(&run), run.rows()), ([0.0, 10.0, 10.0, -1.0], 0));
    run.to_step(1.0).unwrap();
    assert_eq!((see(&run), run.rows()), ([1.0, 12.0, 13.0, 10.0], 1));
    run.to_end().unwrap();
    assert_eq!((see(&run), run.rows()), ([4.0, 18.0, 22.0, 19.0], 4));
    assert_eq!(run.specs().stop, 3.0);
}

/// A number given part of the way holds from the next step on. What was worked
/// out once is again, and the stocks and what was taken as the run started are
/// as they were.
#[test]
fn a_number_given_part_of_the_way() {
    let mut run = ready(
        "run 0 to 4 by 1\nk = 1\nonce = k * 10\nfirst = INIT(k)\nstock s = k + k\ndouble = once * 2 + TIME * 0\nshared = EXP(k) + TIME * 0\nother = EXP(k) + TIME",
    );
    let k = place(&run, "k");
    run.to_step(2.0).unwrap();
    assert!(run.set(k, 5.0));
    assert_eq!((run.value(k), run.value(place(&run, "once"))), (5.0, 10.0));
    // Going to where it stands works its values out by the number.
    run.to_step(2.0).unwrap();
    assert_eq!(run.value(place(&run, "once")), 50.0);
    run.to_step(4.0).unwrap();
    run.clear();
    run.to_end().unwrap();
    for (name, want) in [
        ("k", [1.0, 1.0, 5.0, 5.0, 1.0]),
        ("once", [10.0, 10.0, 50.0, 50.0, 10.0]),
        ("double", [20.0, 20.0, 100.0, 100.0, 20.0]),
        ("first", [1.0; 5]),
        ("s", [1.0, 2.0, 3.0, 8.0, 13.0]),
        ("shared", [1.0, 1.0, 5.0, 5.0, 1.0].map(f64::exp)),
    ] {
        assert_eq!(series(&run, name), want, "{name}");
    }
    // Given before the start it holds from there, through any number of runs,
    // until it is taken back.
    run.reset();
    assert!(run.set(k, 2.0) && run.set(k, 3.0));
    for _ in 0..2 {
        run.to_end().unwrap();
        assert_eq!(
            [series(&run, "s"), series(&run, "first"), series(&run, "k")],
            [vec![3.0, 6.0, 9.0, 12.0, 15.0], vec![3.0; 5], vec![3.0; 5]]
        );
        run.reset();
    }
    run.clear();
    run.to_end().unwrap();
    assert_eq!(series(&run, "s"), [1.0, 2.0, 3.0, 4.0, 5.0]);
}

/// Before a run starts there is nothing to read but what it was given.
#[test]
fn a_run_that_has_not_started() {
    let mut run = ready("k = 5\nj = 6\ny = k + j");
    let see = |run: &Run| ["k", "j", "y"].map(|n| run.value(place(run, n)));
    assert_eq!((see(&run), run.is_started()), ([0.0; 3], false));
    let k = place(&run, "k");
    run.set(k, 7.0);
    assert_eq!(see(&run), [7.0, 0.0, 0.0]);
    run.start().unwrap();
    assert_eq!((see(&run), run.is_started()), ([7.0, 6.0, 13.0], true));
    run.to_end().unwrap();
    run.reset();
    assert_eq!((see(&run), run.is_started()), ([7.0, 0.0, 0.0], false));
    run.clear();
    assert_eq!(see(&run), [0.0; 3]);
    run.to_end().unwrap();
    assert_eq!(series(&run, "y"), [11.0; 3]);
}

/// Only the numbers written in a model can be given another value: by element,
/// whatever its neighbours are.
#[test]
fn what_can_be_given_a_value() {
    let text = "dim D = a b c e\nk = 3\nx[a] = 1\nx[b] = k * 2\nx[c] = 5\nx[e] = TIME\ny = SUM(x[*])\none = x[a]\nsame[D] = x[D]\nalso = k\np[a] = 7\np[b] = p[a] * 2\np[c] = p[b] * 2\np[e] = IF 1 THEN 4 ELSE x[a]\nq[D] = IF D = 1 THEN 5 ELSE q[D - 1] + 1\nstock s = 0 + f\nf = x[a]\nw[D] = 6\nh = TIME\ninit h = 5\nsm = SMTH1(k, 2)\nmodule m = sub\nmodel sub\nk = 1\no = k * 2";
    let given = |name: &str, v: f64| {
        let mut run = ready(text);
        let ok = run.set(place(&run, name), v);
        run.to_end().unwrap();
        (ok, run)
    };
    let run = ready(text);
    for (name, _) in run.compiled().values() {
        // What only reads such an element is not it, and an equation that comes
        // to a number at one element is not one.
        let can = [
            "k", "x[a]", "x[c]", "p[a]", "p[e]", "w[a]", "w[b]", "w[c]", "w[e]", "m\u{b7}k",
        ]
        .contains(&&name[..]);
        assert_eq!(given(&name, 2.0).0, can, "{name}");
    }
    assert!(!ready(text).set(0, 1.0) && !ready(text).set(u32::MAX, 1.0));
    let (_, r) = given("x[a]", 100.0);
    assert_eq!(series(&r, "y"), [111.0, 112.0, 113.0]);
    assert_eq!(
        (series(&r, "same[a]"), series(&r, "one")),
        (vec![100.0; 3], vec![100.0; 3])
    );
    assert_eq!(series(&r, "s"), [0.0, 100.0, 200.0]);
    let (_, r) = given("k", 4.0);
    assert_eq!(
        (series(&r, "also"), series(&r, "x[b]"), series(&r, "sm")),
        (vec![4.0; 3], vec![8.0; 3], vec![4.0; 3])
    );
    assert_eq!(series(&given("p[a]", 1.0).1, "p[c]"), [4.0; 3]);
    // An instance of a model has numbers of its own.
    let two = "module a = sub\nmodule b = sub\nmodel sub\nk = 1\no = k * 2";
    let mut run = ready(two);
    assert!(run.set(place(&run, "a\u{b7}k"), 5.0));
    run.to_end().unwrap();
    assert_eq!(
        (series(&run, "a\u{b7}o"), series(&run, "b\u{b7}o")),
        (vec![10.0; 3], vec![2.0; 3])
    );
}

/// A number is one that is written: by an operator or a choice between numbers
/// too, and by the place of an element, but not one that a function comes to.
#[test]
fn what_is_written_as_a_number() {
    let settable = |head: &str, equation: &str, name: &str| {
        let mut run = ready(&format!("{head}\n{equation}"));
        run.set(place(&run, name), 1.0)
    };
    let head = "dim D = a b c\nk = 7\nz[D] = 1";
    for (text, can) in [
        ("2", true),
        ("-(2+3)", true),
        ("1 - 1/4", true),
        ("5 mod 2", true),
        ("MODULO(5, 2)", true),
        ("IF 1 = 1 THEN 2 ELSE 3", true),
        ("NOT 1", true),
        ("PI", true),
        ("INF", true),
        ("SIZE(D) * 2", true),
        ("2^3", false),
        ("k", false),
        ("k * 1", false),
        ("ABS(-2)", false),
        ("MAX(1, 2)", false),
        ("QUANTUM(5, 2)", false),
        ("REM(5, 2)", false),
        ("SIZE(z[*])", false),
        ("INIT(3)", false),
        ("PREVIOUS(1, 2)", false),
        ("1 + MAX(1, 2)", false),
        ("DT", false),
    ] {
        assert_eq!(settable(head, &format!("y = {text}"), "y"), can, "{text}");
    }
    for (text, can) in [
        ("3", true),
        ("D", true),
        ("D * 2 + 1", true),
        ("IF D = 1 THEN 5 ELSE 6", true),
        ("D + k", false),
        ("MAX(D, 2)", false),
        ("z", false),
    ] {
        assert_eq!(
            settable(head, &format!("y[D] = {text}"), "y[b]"),
            can,
            "{text}"
        );
    }
    // An element with no equation is the number 0.
    assert!(settable(head, "y[a] = 5", "y[b]"));
    // By the element, whatever the others are, and in more than one dimension.
    let head = "dim D = a b c\ndim P = b c of D\ny[D,P] = IF D = P THEN D * 10 ELSE 0";
    let mut run = ready(head);
    assert!(run.set(place(&run, "y[c,b]"), 5.0));
    run.to_end().unwrap();
    let y = ["y[b,b]", "y[c,b]", "y[c,c]", "y[a,b]"].map(|n| series(&run, n)[0]);
    assert_eq!(y, [20.0, 5.0, 30.0, 0.0]);
}

/// The values there are, by their names: the clock's, then in the names' order,
/// a module's where the module's name is and an array's by its elements'
/// places.
#[test]
fn values_have_names() {
    let text = "dim D = a b\ndim N = 2\ndim One = a\nz[One] = 1\nmodule m = sub\nb = SMTH1(1, 2)\ny[N,D] = IF D = 1 THEN N ELSE y[N,D-1] * 10\ntable t = (0,1)\nstock A Stock = 1\nm b = 1\nmodel sub\nk = 1";
    let mut run = ready(text);
    let names: Vec<String> = run.compiled().values().into_iter().map(|v| v.0).collect();
    assert_eq!(
        names,
        [
            "time",
            "dt",
            "initial_time",
            "final_time",
            "a_stock",
            "b",
            "m\u{b7}k",
            "m_b",
            "y[1,a]",
            "y[1,b]",
            "y[2,a]",
            "y[2,b]",
            "z",
        ]
    );
    run.to_end().unwrap();
    assert_eq!(
        ["y[1,a]", "y[1,b]", "y[2,a]", "y[2,b]"].map(|n| series(&run, n)[0]),
        [1.0, 10.0, 2.0, 20.0]
    );
    // What a function makes on the way has no name that a person knows.
    let made = ready(
        "dim D = a b\nx[D] = D\ny[D] = RANK(x[D] + 1, 1) + PREVIOUS(x[D], 0) + DELAY(x[D], 1, 0)",
    );
    let names = made.compiled().values().into_iter().skip(4).map(|v| v.0);
    let names: Vec<String> = names.collect();
    assert_eq!(names, ["x[a]", "x[b]", "y[a]", "y[b]"]);
    let clock = "run 1 to 2 by 0.5\nFinal Time = 9\nx = \"final time\" + STOPTIME";
    let mut run = ready(clock);
    assert!(run.set(place(&run, "final_time"), 5.0) && !run.set(place(&run, "dt"), 5.0));
    run.to_end().unwrap();
    for (name, want) in [
        ("time", [1.0, 1.5, 2.0]),
        ("dt", [0.5; 3]),
        ("initial_time", [1.0; 3]),
        // A model's own variable has the name if there is one.
        ("final_time", [5.0; 3]),
        ("x", [7.0; 3]),
    ] {
        assert_eq!(series(&run, name), want, "{name}");
    }
    let names = run.compiled().values();
    assert_eq!(names.iter().filter(|v| v.0 == "final_time").count(), 1);
    // The time itself is where it is whatever a model has by its name.
    let mut run = ready("Time = 5\nx = TIME");
    run.to_end().unwrap();
    assert_eq!(series(&run, "time"), [5.0; 3]);
    let time: Vec<f64> = run.series(Compiled::TIME).collect();
    assert_eq!((&time, &series(&run, "x")), (&vec![0.0, 1.0, 2.0], &time));
}

/// A variable `x` over dimensions of some names, with a number for each element that a
/// key says, and what it comes to: each element by its name and its number.
fn keyed(dims: &[&[&str]], keys: &[&str]) -> Result<Vec<(String, f64)>, Vec<Finding>> {
    let mut project = text::read("").0;
    let mut dimensions = Vec::new();
    for (d, names) in dims.iter().enumerate() {
        dimensions.push(format!("D{d}"));
        project.dimensions.push(Dimension {
            name: format!("D{d}"),
            elements: DimensionElements::Named(names.iter().map(|n| n.to_string()).collect()),
            mappings: vec![],
            parent: None,
        });
    }
    let clause = |(k, at): (usize, &&str)| Clause {
        at: At::Element(at.to_string()),
        equation: Some((k + 1).to_string()),
        initial: None,
        table: None,
    };
    project.models[0].variables.push(Variable {
        name: "x".into(),
        kind: Kind::Value,
        dimensions,
        units: None,
        clauses: keys.iter().enumerate().map(clause).collect(),
        not_run: None,
    });
    let compiled = compile_within(&project, Limits::default())?;
    let mut run = Run::new(Arc::new(compiled), text::read("").1).unwrap();
    run.to_end().unwrap();
    let all = run.compiled().values().into_iter();
    let own = all.filter(|(name, _)| name.starts_with("x["));
    Ok(own.map(|(name, at)| (name, run.value(at))).collect())
}

/// An element's name may have a comma in it, in quotes or, as a file keeps it, not.
#[test]
fn an_element_with_a_comma_in_its_name() {
    let of = |dims: &[&[&str]], keys: &[&str], want: &[(&str, f64)]| {
        let got = keyed(dims, keys).unwrap_or_else(|f| panic!("{keys:?}: {f:?}"));
        let got: Vec<(&str, f64)> = got.iter().map(|(n, v)| (&n[..], *v)).collect();
        assert_eq!(got, want, "{keys:?}");
    };
    let one: &[&str] = &["\"a, b\"", "c"];
    for key in ["\"a, b\"", "a, b", "a,_b", "A, B"] {
        of(&[one], &["c", key], &[("x[a,_b]", 2.0), ("x[c]", 1.0)]);
    }
    let pair: &[&str] = &["p", "q r"];
    for key in ["\"A, b\",q r", "a,_b,q_r", "a, b,Q R", "a,_b, q_r"] {
        let want = [
            ("x[a,_b,p]", 1.0),
            ("x[a,_b,q_r]", 2.0),
            ("x[c,p]", 3.0),
            ("x[c,q_r]", 4.0),
        ];
        of(&[one, pair], &["a,_b,p", key, "c,p", "c,q_r"], &want);
    }
    // In the last, in both, and as three pieces.
    of(
        &[&["p"], &["a,b,c", "a"]],
        &["p,A,B,C", "p,a"],
        &[("x[p,a,b,c]", 1.0), ("x[p,a]", 2.0)],
    );
    of(
        &[&["p,q", "p"], &["a,b", "b"]],
        &["p,q,a,b", "p,a,b", "p,q,b", "p,b"],
        &[
            ("x[p,q,a,b]", 1.0),
            ("x[p,q,b]", 3.0),
            ("x[p,a,b]", 2.0),
            ("x[p,b]", 4.0),
        ],
    );
    // One dimension has the name whole, and the other lacks what would be left.
    of(
        &[&["a,b", "a"], &["c", "d"]],
        &["a,b,c", "a,b,d", "a,c", "a,d"],
        &[
            ("x[a,b,c]", 1.0),
            ("x[a,b,d]", 2.0),
            ("x[a,c]", 3.0),
            ("x[a,d]", 4.0),
        ],
    );
}

/// What can be two elements is neither.
#[test]
fn a_name_with_a_comma_that_can_be_two_elements_is_refused() {
    let dims: &[&[&str]] = &[&["a,b", "a"], &["c", "b,c"]];
    let wrong = keyed(dims, &["a,b,c", "a,c"]).unwrap_err();
    let told: Vec<_> = wrong.iter().map(|f| (f.kind, &f.message[..])).collect();
    let says = "'a,b,c' can be two elements, 'a' and 'b,c', or 'a,b' and 'c': \
                give one of them a name without a comma";
    assert_eq!(told, [(FindingKind::Subscript, says)]);
    assert_eq!(wrong[0].variable.as_deref(), Some("x"));
    // With its quotes there is only one that it can be.
    let quoted = keyed(dims, &["\"a,b\",c", "a,\"b,c\"", "a,c", "\"a,b\",\"b,c\""]).unwrap();
    let numbers: Vec<f64> = quoted.iter().map(|x| x.1).collect();
    assert_eq!(numbers, [1.0, 4.0, 3.0, 2.0]);
}

/// A run that is given a number at every step keeps what that changes, and not
/// all that stays; and there is a limit to that as there is to the rows.
#[test]
fn numbers_given_at_every_step_keep_what_changed() {
    let text = "run 0 to 9 by 1\ndim D = 50\nstill[D] = 7\nk = 1\nonce = k * 10\nstock s = 0 + k";
    // Seven in each of ten rows, the clock's six and the stock; and of the past, by the last time that is
    // looked at, nine of `k` and eight of `once`, each with the row it is of.
    let saved = 10 * 7 + 17 * 2;
    let steer = |saved: u64| {
        let limits = Limits {
            saved,
            ..Limits::default()
        };
        let (compiled, specs) = compile(text, limits).unwrap();
        let mut run = Run::new(compiled, specs).unwrap();
        let k = place(&run, "k");
        for step in 0..10 {
            run.to_step(f64::from(step))?;
            assert!(run.set(k, f64::from(step)));
        }
        run.to_end()?;
        Ok::<_, Box<Finding>>((
            series(&run, "k"),
            series(&run, "once"),
            series(&run, "still[50]"),
        ))
    };
    let k: Vec<f64> = (0..10).map(f64::from).collect();
    let once = k.iter().map(|k| k * 10.0).collect();
    assert_eq!(steer(saved).unwrap(), (k, once, vec![7.0; 10]));
    let wrong = steer(saved - 1).unwrap_err();
    assert_eq!(wrong.kind, FindingKind::TooLarge);
    assert_eq!(
        wrong.message,
        "with the numbers it was given on its way the run would be saving 104 numbers, and the most there can be is 103"
    );
}

#[test]
fn a_run_there_is_no_room_for() {
    let limits = Limits {
        numbers: 2000,
        saved: 60,
        ..Limits::default()
    };
    let small = compile("stock s = 0 + f\nf = 1\nd = f + TIME", limits).unwrap();
    // Nine numbers in a row: the clock's six, the stock and two values, one
    // of which never changes.
    let run = |stop: f64| {
        Run::new(
            small.0.clone(),
            Specs {
                stop,
                ..small.1.clone()
            },
        )
    };
    assert!(run(6.0).is_ok());
    let wrong = run(7.0).unwrap_err();
    assert_eq!((wrong.kind, wrong.variable), (FindingKind::TooLarge, None));
    assert_eq!(
        wrong.message,
        "the run would be saving 64 numbers, and the most there can be is 60"
    );
    let wrong = run(-1.0).unwrap_err();
    assert_eq!(
        (wrong.kind, &wrong.message[..]),
        (
            FindingKind::Clock,
            "the run ends at -1, before it starts at 0"
        )
    );
    // What a delay holds is known only as the run starts, by the numbers it is
    // given.
    let text = "run 0 to 1000 by 1 save 1000\ndim D = a b c d\nk = 1\nshort = DELAY(TIME, 500, 0)\ny[D] = DELAY(TIME * D, k * 100, 0)";
    let (compiled, specs) = compile(text, limits).unwrap();
    let mut run = Run::new(compiled, specs).unwrap();
    run.start().unwrap();
    run.reset();
    assert!(run.set(place(&run, "k"), 4.0));
    let wrong = run.to_end().unwrap_err();
    assert_eq!(
        (wrong.kind, wrong.variable.as_deref(), run.rows()),
        (FindingKind::TooLarge, Some("y"), 0)
    );
    assert_eq!(
        wrong.message,
        "with this delay the model would hold 2100 numbers of the past, and the most there can be is 2000"
    );
    assert!(run.set(place(&run, "k"), 1.0));
    run.to_end().unwrap();
    assert_eq!(run.rows(), 2);
}
