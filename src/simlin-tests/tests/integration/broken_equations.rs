// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An equation someone is in the middle of typing is refused with an error or
//! runs, and never takes the program down: a panic is an abort in a release
//! build, and the model on the screen goes with it.

use proptest::prelude::*;
use proptest::sample::{Index, select};
use simlin_base::ErrorCode;
use simlin_base::datamodel::Project;
use simlin_engine::db::{
    DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
    sync_from_datamodel_incremental,
};

/// Where in the model the equation is `t`'s.
#[derive(Clone, Copy, Debug)]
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

/// A model that holds `equation` at `place`, with something of each kind for it
/// to read and a loop through it.
fn model(place: Place, equation: &str) -> Project {
    let equation = equation
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let over = |dims: &[&str]| {
        let dims: String = dims
            .iter()
            .map(|dim| format!(r#"<dim name="{dim}"/>"#))
            .collect();
        format!("<dimensions>{dims}</dimensions>")
    };
    let (e, square) = (over(&["E"]), over(&["E", "D"]));
    let aux = |dims: &str| format!(r#"<aux name="t">{dims}<eqn>{equation}</eqn></aux>"#);
    let (t, in_module, capacity, closes) = match place {
        Place::Aux => (aux(""), String::new(), "9", "t"),
        Place::Each => (aux(&e), String::new(), "9", "SUM(t[*])"),
        Place::Square => (aux(&square), String::new(), "9", "SUM(t[*, *])"),
        Place::OneElement => (
            format!(
                r#"<aux name="t">{e}<element subscript="p"><eqn>{equation}</eqn></element>
<element subscript="q"><eqn>2</eqn></element><element subscript="r"><eqn>3</eqn></element></aux>"#
            ),
            String::new(),
            "9",
            "SUM(t[*])",
        ),
        Place::Initial => (
            format!(r#"<stock name="t"><eqn>{equation}</eqn><inflow>into</inflow></stock>"#),
            String::new(),
            "9",
            "t",
        ),
        Place::Flow => (
            format!(
                r#"<stock name="u"><eqn>1</eqn><inflow>t</inflow></stock><flow name="t"><eqn>{equation}</eqn></flow>"#
            ),
            String::new(),
            "9",
            "u",
        ),
        Place::InModule => (String::new(), aux(""), "9", "sub.t"),
        Place::EachInModule => (String::new(), aux(&e), "9", "SUM(sub.t[*])"),
        Place::Capacity => (String::new(), String::new(), equation.as_str(), "belt"),
    };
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
<stock name="s"><eqn>5</eqn><inflow>into</inflow></stock><flow name="into"><eqn>0.1 * s + 0.001 * {closes}</eqn></flow>
<stock name="belt"><eqn>4</eqn><inflow>enters</inflow><outflow>leaves</outflow>
<conveyor><len>2</len><capacity>{capacity}</capacity></conveyor></stock>
<flow name="enters"><eqn>2</eqn></flow><flow name="leaves"><eqn>0</eqn></flow>
<module name="sub"><connect to="sub.given" from="i"/></module>{t}</variables></model>
<model name="sub"><variables><aux name="given" access="input"><eqn>0</eqn></aux>
<aux name="v">{e}<eqn>E * given</eqn></aux><aux name="out"><eqn>given * 2</eqn></aux>{in_module}</variables></model></xmile>"#,
        d = over(&["D"]),
        n = over(&["N"]),
        profile = over(&["E", "Kind"]),
    );
    // A model with a belt has no loop scores, so only its own place has one.
    let text = if matches!(place, Place::Capacity) {
        text
    } else {
        let (from, to) = (
            text.find(r#"<stock name="belt">"#).unwrap(),
            text.find("<module").unwrap(),
        );
        format!("{}{}", &text[..from], &text[to..])
    };
    simlin_formats::open_xmile(&mut text.as_bytes()).expect("the model opens whatever is typed")
}

/// Everything a host does with a model as it is typed: its errors, a run with
/// loops and without, and the generated wasm. What they answer is not looked at.
fn use_it(project: &Project) {
    for overlay in [LtmOverlay::Off, LtmOverlay::On] {
        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut db, project, None);
        collect_all_diagnostics(&db, sync.project, overlay);
        if let Ok(mut vm) =
            simlin_engine::build_sim(&mut db, sync.project, project, "main", overlay)
        {
            let _ = vm.run_to_end();
        }
    }
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let budget = Some(std::time::Duration::from_millis(200));
    let _ = simlin_engine::analysis::analyze_model(project, &mut db, sync.project, "main", budget);
    let _ = simlin_wasmgen::compile_datamodel_to_artifact(project, "main", false, false);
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
    for place in PLACES {
        for equation in equations {
            let project = model(place, equation);
            let mut db = SimlinDb::default();
            let sync = sync_from_datamodel_incremental(&mut db, &project, None);
            let reasons: Vec<String> = collect_all_diagnostics(&db, sync.project, LtmOverlay::Off)
                .iter()
                .filter(|d| {
                    d.severity == DiagnosticSeverity::Error
                        && d.code() == ErrorCode::BadDimensionName
                })
                .map(|d| d.reason().unwrap_or_default().to_string())
                .collect();
            // What a conveyor's parameter reads is checked once it is a
            // variable, which is when the model is run.
            if !matches!(place, Place::Capacity) {
                assert!(
                    reasons.iter().any(|reason| reason.contains("'nosuch'")),
                    "{place:?} {equation}: {reasons:?}"
                );
            }
            let run =
                simlin_engine::build_sim(&mut db, sync.project, &project, "main", LtmOverlay::Off);
            assert!(run.is_err(), "{place:?} {equation} runs");
        }
        use_it(&model(place, equations[0]));
    }
}

/// Equations that once stopped the program or ran past an array, whole.
#[test]
fn equations_that_no_equation_should_look_like_are_survived() {
    for equation in [
        "RANK(v[*:Sub], 1)",
        "RANK(v, 1)",
        "VECTOR SELECT(RANK(v[*], 1), w[*], 0, 0, 0)",
        "ALLOCATE_BY_PRIORITY(v[E], w[RANK(v[E], 1)], 3, 1, 10)",
        "ALLOCATE_BY_PRIORITY(v[E], w[ALLOCATE_AVAILABLE(v[E], pp[E, one], 10)], 3, 1, 10)",
    ] {
        for place in PLACES {
            use_it(&model(place, equation));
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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn a_broken_equation_does_not_stop_the_program((place, equation) in a_slip_of_the_hand()) {
        use_it(&model(place, &equation));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3_000))]

    /// The same, over enough equations to find what one in a thousand does.
    #[test]
    #[ignore = "breaks 3,000 equations; run under the gates profile"]
    fn thousands_of_broken_equations_do_not_stop_the_program(
        (place, equation) in a_slip_of_the_hand()
    ) {
        use_it(&model(place, &equation));
    }
}
