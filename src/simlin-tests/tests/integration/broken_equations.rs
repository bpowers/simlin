// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An equation someone is in the middle of typing is refused with an error or
//! runs, and never takes the program down: a panic is an abort in a release
//! build, and the model on the screen goes with it.
//!
//! What a model costs here is mostly the model, whatever is typed into it, so
//! the equations share one, and those that are not refused share another to run
//! in.

use std::collections::BTreeSet;

use proptest::prelude::*;
use proptest::sample::{Index, select};
use simlin_base::ErrorCode;
use simlin_base::datamodel::Project;
use simlin_engine::db::{
    DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
    sync_from_datamodel_incremental,
};

/// Where in the model an equation is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Aux,
    Each,
    Square,
    /// One element's own equation, the others having another.
    OneElement,
    Initial,
    Flow,
    InModule,
    EachInModule,
    /// A conveyor's capacity, which the compiler makes a variable of.
    Capacity,
}

const PLACES: [Place; 9] = [
    Place::Aux,
    Place::Each,
    Place::Square,
    Place::OneElement,
    Place::Initial,
    Place::Flow,
    Place::InModule,
    Place::EachInModule,
    Place::Capacity,
];

/// The name of the variable a model has the `i`th of its equations in.
fn name(i: usize) -> String {
    format!("t{i}")
}

/// A model that holds each equation at its place, with something of each kind
/// for it to read and a loop through it. An equation's `t` is its own variable.
///
/// A belt leaves the whole model without loop scores, so there is one only for
/// a capacity, which is not to be put with the other places.
fn model(typed: &[(Place, &str)]) -> Project {
    let over = |dims: &[&str]| {
        let dims: String = dims
            .iter()
            .map(|dim| format!(r#"<dim name="{dim}"/>"#))
            .collect();
        format!("<dimensions>{dims}</dimensions>")
    };
    let (e, square) = (over(&["E"]), over(&["E", "D"]));
    let (mut main, mut sub, mut inflows) = (String::new(), String::new(), String::new());
    for (i, (place, equation)) in typed.iter().enumerate() {
        let t = name(i);
        let equation: String = pieces(equation)
            .into_iter()
            .map(|piece| if piece == "t" { t.clone() } else { piece })
            .collect();
        let equation = equation
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let is_in_module = matches!(place, Place::InModule | Place::EachInModule);
        let (variables, path) = if is_in_module {
            (&mut sub, format!("sub.{t}"))
        } else {
            (&mut main, t.clone())
        };
        let aux = |dims: &str| format!(r#"<aux name="{t}">{dims}<eqn>{equation}</eqn></aux>"#);
        let (variable, closed_by) = match place {
            Place::Aux | Place::InModule => (aux(""), path),
            Place::Each | Place::EachInModule => (aux(&e), format!("SUM({path}[*])")),
            Place::Square => (aux(&square), format!("SUM({path}[*, *])")),
            Place::OneElement => (
                format!(
                    r#"<aux name="{t}">{e}<element subscript="p"><eqn>{equation}</eqn></element>
<element subscript="q"><eqn>2</eqn></element><element subscript="r"><eqn>3</eqn></element></aux>"#
                ),
                format!("SUM({path}[*])"),
            ),
            Place::Initial => (
                format!(r#"<stock name="{t}"><eqn>{equation}</eqn><inflow>into</inflow></stock>"#),
                path,
            ),
            Place::Flow => (
                format!(
                    r#"<stock name="{t}_level"><eqn>1</eqn><inflow>{t}</inflow></stock>
<flow name="{t}"><eqn>{equation}</eqn></flow>"#
                ),
                format!("{t}_level"),
            ),
            Place::Capacity => (
                format!(
                    r#"<stock name="{t}"><eqn>4</eqn><inflow>{t}_enters</inflow><outflow>{t}_leaves</outflow>
<conveyor><len>2</len><capacity>{equation}</capacity></conveyor></stock>
<flow name="{t}_enters"><eqn>2</eqn></flow><flow name="{t}_leaves"><eqn>0</eqn></flow>"#
                ),
                path,
            ),
        };
        *variables += &variable;
        inflows += &format!("<inflow>{t}_back</inflow>");
        main += &format!(r#"<flow name="{t}_back"><eqn>0.001 * {closed_by}</eqn></flow>"#);
    }
    let table = r#"<gf><xscale min="0" max="2"/><yscale min="0" max="9"/><ypts>1,5,2</ypts></gf>"#;
    let text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><vendor>t</vendor><product version="1">t</product></header>
<sim_specs><start>0</start><stop>2</stop><dt>1</dt></sim_specs>
<dimensions><dim name="E"><elem name="p"/><elem name="q"/><elem name="r"/></dim>
<dim name="D"><elem name="a"/><elem name="b"/></dim><dim name="Sub"><elem name="q"/><elem name="r"/></dim>
<dim name="Kind"><elem name="one"/><elem name="two"/><elem name="three"/><elem name="four"/></dim><dim name="N" size="3"/></dimensions>
<model><variables>
<aux name="v">{e}<eqn>E + 0.01 * s</eqn></aux><aux name="w">{e}<eqn>4 - E</eqn></aux>
<aux name="m">{square}<eqn>E * 10 + D</eqn></aux><aux name="k">{d}<eqn>D</eqn></aux>
<aux name="nn">{n}<eqn>N</eqn></aux><aux name="pp">{profile}<eqn>Kind</eqn></aux>
<aux name="i"><eqn>1 + TIME</eqn></aux><aux name="tab"><eqn>0</eqn>{table}</aux>
<stock name="s"><eqn>5</eqn><inflow>into</inflow>{inflows}</stock><flow name="into"><eqn>0.1 * s</eqn></flow>
<module name="sub"><connect to="sub.given" from="i"/></module>{main}</variables></model>
<model name="sub"><variables><aux name="given" access="input"><eqn>0</eqn></aux>
<aux name="v">{e}<eqn>E * given</eqn></aux><aux name="w">{e}<eqn>4 - E</eqn></aux>
<aux name="pp">{profile}<eqn>Kind</eqn></aux><aux name="out"><eqn>given * 2</eqn></aux>{sub}</variables></model></xmile>"#,
        d = over(&["D"]),
        n = over(&["N"]),
        profile = over(&["E", "Kind"]),
    );
    simlin_formats::open_xmile(&mut text.as_bytes()).expect("the model opens whatever is typed")
}

/// The words of what a build says of a model it refuses, which names every
/// variable that does not compile, in itself or in the name of a part of it.
fn words_of(refusal: &simlin_base::Error) -> Vec<String> {
    let details = refusal.get_details().unwrap_or_default();
    let words = details.split(|c: char| !c.is_alphanumeric());
    words.map(str::to_string).collect()
}

/// Everything a host does with a model as it is typed: its errors, a run with
/// loops and without, and the generated wasm. What is refused, by its errors or
/// by the build.
fn use_it(project: &Project) -> BTreeSet<String> {
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let mut refused = BTreeSet::new();
    for overlay in [LtmOverlay::Off, LtmOverlay::On] {
        let errors = collect_all_diagnostics(&db, sync.project, overlay);
        refused.extend(
            errors
                .into_iter()
                .filter(|d| d.severity == DiagnosticSeverity::Error)
                .filter_map(|d| d.variable),
        );
        match simlin_engine::build_sim(&mut db, sync.project, project, "main", overlay) {
            Ok(mut vm) => drop(vm.run_to_end()),
            Err(refusal) => refused.extend(words_of(&refusal)),
        }
    }
    let budget = Some(std::time::Duration::from_millis(200));
    let _ = simlin_engine::analysis::analyze_model(project, &mut db, sync.project, "main", budget);
    let _ = simlin_wasmgen::compile_datamodel_to_artifact(project, "main", false, false);
    refused
}

/// A subrange that is not declared is an error that names it, wherever a star
/// range can stand and whatever it is a subscript of.
#[test]
fn an_undeclared_subrange_is_named_wherever_it_stands() {
    let equations = [
        "SUM(v[*:nosuch])",
        "v[*:nosuch]",
        "SUM(m[*:nosuch, *])",
        "SUM(m[E.p, *:nosuch] * k[*])",
        "VECTOR SORT ORDER(v[*:nosuch], 1)",
        "VECTOR ELM MAP(v[p], v[*:nosuch])",
        "PREVIOUS(v[*:nosuch], 0)",
        "INIT(SUM(v[*:nosuch]))",
        "SMTH1(SUM(v[*:nosuch]), 3)",
        "LOOKUP(tab, MAX(v[*:nosuch]))",
        "v[INT(SUM(v[*:nosuch]))]",
        "IF 1 = 1 THEN 1 ELSE SUM(v[*:nosuch])",
        // Of a scalar, of a module's output, and of nothing.
        "tab[*:nosuch]",
        "SUM(sub.v[*:nosuch])",
        "SUM(nothing[*:nosuch])",
    ];
    // A build names what does not compile in one model, so each model has its
    // own, and what a conveyor's parameter reads is checked once it is a
    // variable, which is when the model is run.
    let (belts, others): (Vec<Place>, Vec<Place>) =
        PLACES.iter().partition(|place| **place == Place::Capacity);
    let (inside, main): (Vec<Place>, Vec<Place>) = others
        .iter()
        .partition(|place| matches!(place, Place::InModule | Place::EachInModule));
    for places in [&main, &inside, &belts] {
        let typed: Vec<(Place, &str)> = places
            .iter()
            .flat_map(|&place| equations.map(|equation| (place, equation)))
            .collect();
        let project = model(&typed);
        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut db, &project, None);
        let named: BTreeSet<String> = collect_all_diagnostics(&db, sync.project, LtmOverlay::Off)
            .into_iter()
            .filter(|d| {
                d.severity == DiagnosticSeverity::Error
                    && d.code() == ErrorCode::BadDimensionName
                    && d.reason().unwrap_or_default().contains("'nosuch'")
            })
            .filter_map(|d| d.variable)
            .collect();
        let Err(refusal) =
            simlin_engine::build_sim(&mut db, sync.project, &project, "main", LtmOverlay::Off)
        else {
            panic!("{typed:?} run");
        };
        let refused = words_of(&refusal);
        for (i, (place, equation)) in typed.iter().enumerate() {
            assert!(refused.contains(&name(i)), "{place:?} {equation} runs");
            assert!(
                *place == Place::Capacity || named.contains(&name(i)),
                "{place:?} {equation} is not an error that names the subrange"
            );
        }
    }
    use_it(&model(&[(Place::Capacity, equations[0])]));
    use_it(&model(
        &others
            .iter()
            .map(|&place| (place, equations[0]))
            .collect::<Vec<_>>(),
    ));
}

/// Equations that once stopped the program or ran past an array, whole: each is
/// refused, or runs where it has a value to give.
#[test]
fn equations_that_no_equation_should_look_like_are_survived() {
    let one_value = "VECTOR SELECT(RANK(v[*], 1), w[*], 0, 0, 0)";
    let one_for_each = [
        "RANK(v, 1)",
        "ALLOCATE_BY_PRIORITY(v[E], w[RANK(v[E], 1)], 3, 1, 10)",
        "ALLOCATE_BY_PRIORITY(v[E], w[ALLOCATE_AVAILABLE(v[E], pp[E, one], 10)], 3, 1, 10)",
    ];
    let one_for_some = "RANK(v[*:Sub], 1)";

    let (mut run, mut refused) = (Vec::new(), Vec::new());
    for place in PLACES {
        run.push((place, one_value));
        refused.push((place, one_for_some));
        let is_over_e = matches!(
            place,
            Place::Each | Place::Square | Place::OneElement | Place::EachInModule
        );
        let side = if is_over_e { &mut run } else { &mut refused };
        side.extend(one_for_each.map(|equation| (place, equation)));
    }
    for is_belt in [false, true] {
        let of = |typed: &[(Place, &'static str)]| -> Vec<(Place, &'static str)> {
            let typed = typed.iter().copied();
            typed
                .filter(|(place, _)| (*place == Place::Capacity) == is_belt)
                .collect()
        };
        assert_eq!(use_it(&model(&of(&run))), BTreeSet::new());
        let refused = of(&refused);
        let named = use_it(&model(&refused));
        for (i, (place, equation)) in refused.iter().enumerate() {
            assert!(named.contains(&name(i)), "{place:?} {equation} runs");
        }
    }
}

const GOOD: &[&str] = &[
    "SUM(m[*:Sub, *])",
    "SUM(m[E, *] * k[*])",
    "m[E, D] + v[p]",
    "m[INT(i), *]",
    "SUM(v[1:E])",
    "v[E - 1]",
    "v[@1] + SUM(m'[*, *])",
    "SUM(nn[2:3]) + nn[N.2]",
    "IF E = E.p THEN 1 ELSE v[INT(w[E])]",
    "VECTOR SORT ORDER(m[E, *], -1)",
    "RANK(v[*:Sub], 1)",
    "VECTOR ELM MAP(v[p], w[E])",
    "SUM(VECTOR ELM MAP(m[*, a], v[*]))",
    "VECTOR SELECT(v[*], w[*], 0, 0, 0)",
    "ALLOCATE_BY_PRIORITY(v[E], w[E], 3, 1, 10)",
    "ALLOCATE_AVAILABLE(v[E], pp[E, one], 10)",
    "LOOKUP(tab, i) + tab(2)",
    "PREVIOUS(m[INT(i), a] + 1, 2)",
    "INIT(v[*:Sub]) + PREVIOUS(i)",
    "SMTH1(DELAY3(i, 2) + v[E], 3)",
    "DELAYN(i, 2, 1, 0) + TREND(i, 3)",
    "PULSE(1, 2, 3) + RAMP(1, 2) + STEP(3, 1)",
    "SAFEDIV(i, s, 1) + ABS(-i) ^ 2 MOD 3",
    "IF i > 1 AND NOT (s < 2) OR i <> 3 THEN i ELSE s",
    "SUM(IF v[*] > 1 THEN w[*] ELSE 0) + sub.out",
    "SUM(sub.v[*:Sub]) + sub.v[E]",
    "MEAN(1, i, v[p]) + STDDEV(m[*, *]) + SIZE(E)",
];

const WORDS: &[&str] = &[
    "E",
    "D",
    "N",
    "Sub",
    "p",
    "a",
    "one",
    "nosuch",
    "v",
    "w",
    "m",
    "nn",
    "pp",
    "i",
    "s",
    "t",
    "tab",
    "sub",
    "sub.v",
    "sub.nosuch",
    "nosuch.x",
    "TIME",
    "INF",
    "SUM",
    "MAX",
    "SIZE",
    "RANK",
    "VECTOR SORT ORDER",
    "VECTOR ELM MAP",
    "VECTOR SELECT",
    "ALLOCATE_BY_PRIORITY",
    "LOOKUP",
    "PREVIOUS",
    "INIT",
    "SMTH1",
    "IF",
    "THEN",
    "ELSE",
    "NOT",
    "0",
    "1",
    "-1",
    "9",
    "1e9",
    "[",
    "]",
    "(",
    ")",
    ",",
    "*",
    ":",
    "@",
    "@1",
    "@9",
    "'",
    "-",
    "=",
    ".",
    "\"",
    "{",
    "E.p",
    "E.nosuch",
    "N.9",
    "*:nosuch",
    "*:Sub",
    "*:D",
    "1:2",
    "2:1",
    "0:9",
    "r:p",
    "[*]",
    "[*, *]",
    "[E]",
    "[]",
];

/// The words, numbers and signs of `text`, each with what follows it kept apart.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces: Vec<String> = Vec::new();
    for c in text.chars() {
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        match pieces.last_mut() {
            Some(last) if is_word(c) && last.ends_with(is_word) => last.push(c),
            _ => pieces.push(c.to_string()),
        }
    }
    pieces
}

/// One slip: a piece dropped, doubled, misspelled, moved, or another put in its
/// place or before it.
fn slip(pieces: &mut Vec<String>, kind: usize, at: &Index, to: &Index, word: &str) {
    if pieces.is_empty() {
        return pieces.push(word.to_string());
    }
    let at = at.index(pieces.len());
    match kind {
        0 => drop(pieces.remove(at)),
        1 => pieces.insert(at, pieces[at].clone()),
        2 => pieces[at].push('x'),
        3 => {
            let piece = pieces.remove(at);
            pieces.insert(to.index(pieces.len() + 1), piece);
        }
        4 => pieces[at] = word.to_string(),
        _ => pieces.insert(at, word.to_string()),
    }
}

fn a_slip_of_the_hand() -> impl Strategy<Value = (Place, String)> {
    let slips = prop::collection::vec(
        (0..6usize, any::<Index>(), any::<Index>(), select(WORDS)),
        1..4,
    );
    (select(&PLACES[..]), select(GOOD), slips).prop_map(|(place, good, slips)| {
        let mut equation = pieces(good);
        for (kind, at, to, word) in &slips {
            slip(&mut equation, *kind, at, to, word);
        }
        (place, equation.concat())
    })
}

/// Use a model with every equation in it, and then one with those that are not
/// refused, until they run or what is refused is none of them.
fn use_all(typed: &[(Place, String)]) {
    let typed = typed.iter().map(|(place, text)| (*place, text.as_str()));
    let (belts, others): (Vec<_>, Vec<_>) = typed.partition(|(place, _)| *place == Place::Capacity);
    for mut typed in [belts, others] {
        while !typed.is_empty() {
            let refused = use_it(&model(&typed));
            let before = typed.len();
            let mut names = (0..before).map(name);
            typed.retain(|_| names.next().is_some_and(|name| !refused.contains(&name)));
            if typed.len() == before {
                break;
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1))]

    #[test]
    fn broken_equations_do_not_stop_the_program(
        typed in prop::collection::vec(a_slip_of_the_hand(), 48)
    ) {
        use_all(&typed);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3_000))]

    /// The same, over enough equations to find what one in a thousand does.
    #[test]
    #[ignore = "breaks 3,000 equations; run under the gates profile"]
    fn thousands_of_broken_equations_do_not_stop_the_program(
        typed in a_slip_of_the_hand()
    ) {
        use_all(&[typed]);
    }
}
