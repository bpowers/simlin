// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What an array equation computes: in a host's run, on the bytecode VM and in
//! generated wasm.
//!
//! Each model is the text of a file a person could open, read by the XMILE or
//! the Vensim reader, and each expected value is worked out by hand or read off
//! Vensim's own output. That the VM and the wasm agree proves nothing about
//! either, since the wasm lowering mirrors the VM opcode for opcode.
//!
//! What the bytecode compiler refuses, a host can run or refuse too, and each
//! row says which.

use std::io::BufReader;

use simlin_base::Results;
use simlin_base::common::{Canonical, Ident};
use simlin_base::datamodel::Project;
use simlin_engine::db::{
    DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
    sync_from_datamodel_incremental,
};

use crate::test_helpers::{try_simulated, vm_results_for_special, wasm_results_for_special};

/// An XMILE file from time 0 to 2 by 1 over `dimensions`, whose main model
/// holds `variables` and which `models` (further `<model>`s) follow.
fn xmile(dimensions: &str, variables: &str, models: &str) -> Project {
    let text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0"
       xmlns:simlin="https://simlin.com/XMILE/v1.0">
<header><vendor>x</vendor><product version="1.0">y</product></header>
<sim_specs method="euler"><start>0</start><stop>2</stop><dt>1</dt></sim_specs>
<dimensions>{dimensions}</dimensions>
<model><variables>{variables}</variables></model>
{models}
</xmile>"#
    );
    simlin_formats::open_xmile(&mut BufReader::new(text.as_bytes())).expect("the XMILE opens")
}

/// A Vensim file from time 0 to 2 by 1 that holds `equations`.
fn mdl(equations: &str) -> Project {
    let text = format!(
        "{{UTF-8}}\n{equations}\nINITIAL TIME = 0 ~~|\nFINAL TIME = 2 ~~|\nTIME STEP = 1 ~~|\n\
         SAVEPER = 1 ~~|\n\\\\\\---/// Sketch information - do not modify anything except names\n"
    );
    simlin_formats::open_vensim(&text).expect("the Vensim file opens")
}

fn series(results: &Results, name: &str) -> Vec<f64> {
    let offset = *results
        .offsets
        .get(&Ident::<Canonical>::new(name))
        .unwrap_or_else(|| panic!("no series {name}"));
    results.iter().map(|row| row[offset]).collect()
}

/// Hold each named series of a host's run to its values.
fn assert_a_host_computes(project: &Project, expected: &[(&str, &[f64])]) {
    let host = try_simulated(project).unwrap_or_else(|e| panic!("a host runs the model: {e}"));
    assert_holds("a host", &host, expected);
}

/// Run `project` as a host does and on both backends, and hold each named series
/// to its values, one per saved step. A not-a-number is expected as one.
fn assert_computes(project: &Project, expected: &[(&str, &[f64])]) {
    assert_a_host_computes(project, expected);
    let vm = vm_results_for_special(project, "main");
    let wasm =
        wasm_results_for_special(project, "main").expect("the wasm backend lowers the model");
    assert_holds("vm", &vm, expected);
    assert_holds("wasm", &wasm, expected);
}

/// [`assert_computes`] for a model the wasm backend refuses.
fn assert_computes_but_in_wasm(project: &Project, expected: &[(&str, &[f64])]) {
    assert_a_host_computes(project, expected);
    assert_holds("vm", &vm_results_for_special(project, "main"), expected);
    assert!(wasm_results_for_special(project, "main").is_err());
}

fn assert_holds(backend: &str, results: &Results, expected: &[(&str, &[f64])]) {
    for (name, want) in expected {
        let got = series(results, name);
        let same = got.len() == want.len()
            && got
                .iter()
                .zip(*want)
                .all(|(got, want)| (got.is_nan() && want.is_nan()) || (got - want).abs() < 1e-9);
        assert!(same, "{backend}: {name} is {got:?}, not {want:?}");
    }
}

/// Hold `project` to being refused by a host, and by the bytecode compiler with
/// an error on `variable` whose message holds `why`.
fn assert_refused(project: &Project, variable: &str, why: &str) {
    if let Ok(host) = try_simulated(project) {
        let names: Vec<&str> = host.offsets.keys().map(|n| n.as_str()).collect();
        panic!("a host runs what the bytecode compiler refuses ({why}): {names:?}");
    }
    assert_the_bytecode_refuses(project, variable, why);
}

/// Hold `project` to being refused by the bytecode compiler, with an error on
/// `variable` whose message holds `why`, and run by a host.
fn assert_a_host_alone_computes(
    project: &Project,
    (variable, why): (&str, &str),
    expected: &[(&str, &[f64])],
) {
    assert_the_bytecode_refuses(project, variable, why);
    assert_a_host_computes(project, expected);
}

/// Hold `project` to being refused by a host, whose message holds `why`, and run
/// by the bytecode VM.
fn assert_the_bytecode_alone_computes(project: &Project, why: &str, expected: &[(&str, &[f64])]) {
    let refused = try_simulated(project).map(|_| ()).unwrap_err();
    assert!(refused.to_string().contains(why), "{refused}");
    assert_holds("vm", &vm_results_for_special(project, "main"), expected);
}

fn assert_the_bytecode_refuses(project: &Project, variable: &str, why: &str) {
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let errors: Vec<(String, String)> = collect_all_diagnostics(&db, sync.project, LtmOverlay::Off)
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| {
            (
                d.variable.clone().unwrap_or_default(),
                d.reason().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert!(
        errors
            .iter()
            .any(|(on, reason)| on == variable && reason.contains(why)),
        "no error on {variable} saying {why:?}: {errors:?}"
    );
}

const D: &str = r#"<dim name="D"><elem name="a"/><elem name="b"/><elem name="c"/></dim>
<dim name="P"><elem name="kind"/><elem name="priority"/><elem name="width"/><elem name="extra"/></dim>"#;

/// A sub-model may compute an array of its own that no equation of the main
/// model needs room for: `SUM(v[*] * v[*])` holds the three products while it
/// sums them.
#[test]
fn a_module_computes_an_array_the_main_model_has_no_room_for() {
    let sub = r#"<model name="sub"><variables>
<aux name="v"><dimensions><dim name="D"/></dimensions><eqn>D + TIME</eqn></aux>
<aux name="out"><eqn>SUM(v[*] * v[*])</eqn></aux>
</variables></model>"#;
    let project = xmile(
        D,
        r#"<module name="s" simlin:model_name="sub"/><aux name="x"><eqn>s.out + 1</eqn></aux>"#,
        sub,
    );
    // 1 + 4 + 9, then 4 + 9 + 16, then 9 + 16 + 25.
    assert_computes(
        &project,
        &[("s.out", &[14.0, 29.0, 50.0]), ("x", &[15.0, 30.0, 51.0])],
    );
}

/// The largest array of any model decides the room: here the module two
/// levels down holds four products, the one between them one and the main
/// model two, and each reads its own.
#[test]
fn nested_modules_and_the_main_model_each_read_their_own_arrays() {
    let dims = r#"<dim name="D"><elem name="a"/><elem name="b"/></dim>
<dim name="E"><elem name="p"/><elem name="q"/></dim>"#;
    let models = r#"<model name="mid"><variables>
<module name="deep" simlin:model_name="inner"/>
<aux name="one"><eqn>deep.out + 1</eqn></aux>
</variables></model>
<model name="inner"><variables>
<aux name="v"><dimensions><dim name="D"/><dim name="E"/></dimensions><eqn>D * 10 + E</eqn></aux>
<aux name="out"><eqn>SUM(v[*,*] * 2)</eqn></aux>
</variables></model>"#;
    let project = xmile(
        dims,
        r#"<module name="m" simlin:model_name="mid"/>
<aux name="w"><dimensions><dim name="D"/></dimensions><eqn>D</eqn></aux>
<aux name="before"><eqn>SUM(w[*] * 3)</eqn></aux>
<aux name="after"><eqn>m.one + SUM(w[*] * m.one)</eqn></aux>"#,
        models,
    );
    // v is 11, 12, 21, 22, so out is 132 and one 133; w is 1, 2.
    assert_computes(
        &project,
        &[
            ("before", &[9.0; 3]),
            ("m.deep.out", &[132.0; 3]),
            ("after", &[133.0 + 3.0 * 133.0; 3]),
        ],
    );
}

const E: &str = r#"<dim name="E"><elem name="p"/><elem name="q"/><elem name="r"/></dim>
<dim name="Late"><elem name="q"/><elem name="r"/></dim>"#;

/// Three elements each of `v` (0, 1, 2), `w` (1, 2, 3) and `y` (10, 20, 30),
/// then `variables`.
fn over_e(variables: &str) -> Project {
    xmile(
        &format!("{E}{D}"),
        &format!(
            r#"<aux name="v"><dimensions><dim name="E"/></dimensions><eqn>E - 1</eqn></aux>
<aux name="w"><dimensions><dim name="E"/></dimensions><eqn>E</eqn></aux>
<aux name="y"><dimensions><dim name="E"/></dimensions><eqn>E * 10</eqn></aux>
{variables}"#
        ),
        "",
    )
}

/// A position each term of a sum computes picks the element that term reads.
#[test]
fn a_sum_reads_the_element_each_term_computes() {
    let t = |eqn: &str| over_e(&format!(r#"<aux name="t"><eqn>{eqn}</eqn></aux>"#));
    for (eqn, want) in [
        ("SUM(y[INT(1 + v[*])] * w[*])", 10.0 + 40.0 + 90.0),
        ("SUM(w[*] * y[INT(3 - v[*])])", 30.0 + 40.0 + 30.0),
        ("SUM(y[INT(1 + v[*])])", 60.0),
        ("SUM(y[1 + v[*]])", 60.0),
        ("MAX(y[w[*]])", 30.0),
        ("SUM(y[4 - INIT(w[*])] * w[*])", 30.0 + 40.0 + 30.0),
        (
            "SUM(y[INT(1 + VECTOR SORT ORDER(v[*], 0))] * w[*])",
            30.0 + 40.0 + 30.0,
        ),
    ] {
        assert_computes(&t(eqn), &[("t", &[want; 3])]);
    }
}

/// A run of elements whose ends the model computes has no length to line up
/// with the array beside it.
#[test]
fn a_moving_range_beside_an_array_is_refused() {
    let project = over_e(
        r#"<aux name="i"><eqn>1 + TIME</eqn></aux><aux name="t"><eqn>SUM(y[i:3] * w[*])</eqn></aux>"#,
    );
    assert_refused(&project, "t", "'y' is read over several elements");
}

/// An index may itself be a subscript, whichever axis it is on.
#[test]
fn a_subscript_inside_a_subscript_reads_its_own_element() {
    let project = over_e(
        r#"<aux name="m"><dimensions><dim name="E"/><dim name="D"/></dimensions><eqn>E * 10 + D</eqn></aux>
<aux name="two"><eqn>2 + 0 * TIME</eqn></aux>
<aux name="last"><eqn>m[two, w[two + 1]]</eqn></aux>
<aux name="first"><eqn>m[w[two], two]</eqn></aux>
<aux name="both"><eqn>m[w[w[two]], v[w[two + 1]]]</eqn></aux>
<aux name="each"><dimensions><dim name="D"/></dimensions><eqn>m[w[two + 1], w[D * two / 2]]</eqn></aux>
<aux name="past"><eqn>m[two, w[two + 2]]</eqn></aux>"#,
    );
    assert_computes(
        &project,
        &[
            ("last", &[23.0; 3]),
            ("first", &[22.0; 3]),
            ("both", &[22.0; 3]),
            ("each[a]", &[31.0; 3]),
            ("each[b]", &[32.0; 3]),
            ("each[c]", &[33.0; 3]),
            ("past", &[f64::NAN; 3]),
        ],
    );
}

/// An element the model picks as it runs is one number beside the array it is
/// combined with, read on its own or under a reducer of its own.
#[test]
fn a_moving_element_is_combined_with_every_element_of_an_array() {
    let project = over_e(
        r#"<aux name="i"><eqn>1 + TIME</eqn></aux>
<aux name="element"><eqn>SUM(y[i] * w[*])</eqn></aux>
<aux name="reduced"><eqn>SUM(ABS(v[*] * 2) * MEAN(w[i]))</eqn></aux>"#,
    );
    assert_computes(
        &project,
        &[
            ("element", &[60.0, 120.0, 180.0]),
            ("reduced", &[6.0, 12.0, 18.0]),
        ],
    );
}

/// Arrays declared on the same dimensions in another order are lined up by
/// dimension, also where one of them is itself worked out.
#[test]
fn arrays_in_two_orders_are_lined_up_by_dimension() {
    // `m[E,D]` is 11..33 and `n[D,E]` 99, 98, .. 297: `n[d,e]` is 100 d - e.
    let of = |eqn: &str| {
        over_e(&format!(
            r#"<aux name="m"><dimensions><dim name="E"/><dim name="D"/></dimensions><eqn>E * 10 + D</eqn></aux>
<aux name="n"><dimensions><dim name="D"/><dim name="E"/></dimensions><eqn>D * 100 - E</eqn></aux>
<aux name="t"><eqn>{eqn}</eqn></aux>"#
        ))
    };
    // The sums over all nine pairs: of m 198, of n 1782. The largest of
    // `m - n` is at e = 3, d = 1: 31 - 97.
    for (eqn, want) in [
        ("SUM(m[*,*] + n[*,*])", 1980.0),
        ("SUM(m[*,*] + (n[*,*] - 1))", 1971.0),
        ("SUM((n[*,*] - 1) + m[*,*])", 1971.0),
        ("MAX(m[*,*] - (n[*,*] + 0 * TIME))", -66.0),
        ("MAX((0 * TIME - n[*,*]) + m[*,*])", -66.0),
        // One element of the second is a number like any other.
        ("SUM(m[*,*] * n[1, 2])", 198.0 * 98.0),
        ("SUM(n[a, q] + m[*,*])", 198.0 + 9.0 * 98.0),
    ] {
        assert_computes(&of(eqn), &[("t", &[want; 3])]);
    }
    // A transpose of an array lines up the same way; one of an array the
    // equation works out has nothing to turn in bytecode.
    assert_computes(&of("MAX(m[*,*] - n')"), &[("t", &[-66.0; 3])]);
    assert_a_host_alone_computes(
        &of("SUM((m[*,*] * 2)')"),
        ("t", "transpose"),
        &[("t", &[396.0; 3])],
    );
}

/// `m[E, D]` is 11, 12, 13; 21, 22, 23; 31, 32, 33 and `k[D]` 3, 2, 1, beside
/// a moving `i` of 1, 2, 3, then `variables`.
fn over_e_and_d(variables: &str) -> Project {
    over_e(&format!(
        r#"<aux name="m"><dimensions><dim name="E"/><dim name="D"/></dimensions><eqn>E * 10 + D</eqn></aux>
<aux name="k"><dimensions><dim name="D"/></dimensions><eqn>4 - D</eqn></aux>
<aux name="i"><eqn>1 + TIME</eqn></aux>
{variables}"#
    ))
}

/// An aux `t` over `dims` (`E`, `D`, `E,D`, or none).
fn aux_t(dims: &str, equation: &str) -> String {
    let equation = equation.replace('<', "&lt;").replace('>', "&gt;");
    if dims.is_empty() {
        return format!(r#"<aux name="t"><eqn>{equation}</eqn></aux>"#);
    }
    let dims: String = dims
        .split(',')
        .map(|dim| format!(r#"<dim name="{dim}"/>"#))
        .collect();
    format!(r#"<aux name="t"><dimensions>{dims}</dimensions><eqn>{equation}</eqn></aux>"#)
}

/// A dimension written `*` is summed whole, whatever stands beside it and
/// whether or not the equation goes over that dimension too: a row the element
/// computes, and one the model picks as it runs.
#[test]
fn a_star_beside_a_computed_index_is_the_whole_dimension() {
    let nan = f64::NAN;
    let row_before = |first: f64| {
        let mut out = Vec::new();
        for (e, v) in [("p", first), ("q", 36.0), ("r", 66.0)] {
            for d in ["a", "b", "c"] {
                out.push((format!("t[{e},{d}]"), [v; 3]));
            }
        }
        out
    };
    let holds = |dims: &str, eqn: &str, want: &[(String, [f64; 3])]| {
        let want: Vec<(&str, &[f64])> = want.iter().map(|(n, v)| (n.as_str(), &v[..])).collect();
        assert_computes(&over_e_and_d(&aux_t(dims, eqn)), &want);
    };
    holds("E,D", "SUM(m[E - 1, *])", &row_before(nan));
    holds(
        "E,D",
        "IF E = 1 THEN 0 ELSE SUM(m[E - 1, *])",
        &row_before(0.0),
    );
    holds(
        "E,D",
        "IF E > 1 THEN SUM(m[E - 1, *] + 0 * k[*]) ELSE 5",
        &row_before(5.0),
    );
    // The row before the first is no row, so in bytecode what it is combined
    // with cannot say how many terms the sum has. A host reads it as it reads
    // the row by itself.
    assert_a_host_alone_computes(
        &over_e_and_d(&aux_t("E,D", "SUM(m[E - 1, *] + 0 * k[*])")),
        ("t", "names none of its elements"),
        &[
            ("t[p,a]", &[nan; 3]),
            ("t[q,b]", &[36.0; 3]),
            ("t[r,c]", &[66.0; 3]),
        ],
    );
    for d in ["a", "b", "c"] {
        holds(
            "D",
            "SUM(m[i, *])",
            &[(format!("t[{d}]"), [36.0, 66.0, 96.0])],
        );
        // The largest of the column `i` picks, in an equation over the other
        // dimension.
        holds(
            "D",
            "MAX(m[*, i])",
            &[(format!("t[{d}]"), [31.0, 32.0, 33.0])],
        );
    }
}

/// In an equation for one number a row the model picks is refused in bytecode.
#[test]
fn a_scalar_sum_of_a_moving_row() {
    assert_a_host_alone_computes(
        &over_e_and_d(&aux_t("", "SUM(m[i, *])")),
        ("t", "'m' is arrayed over 'd'"),
        &[("t", &[36.0, 66.0, 96.0])],
    );
}

/// Part of a dimension, or a range whose end moves, is summed as far as it
/// goes. The wasm backend works out every element's place before the run, and
/// refuses both.
#[test]
fn part_of_a_dimension_beside_a_computed_index_is_summed_as_far_as_it_goes() {
    assert_computes_but_in_wasm(
        &over_e_and_d(&aux_t("D", "SUM(m[*:Late, i])")),
        &[("t[b]", &[52.0, 54.0, 56.0])],
    );
    for (dims, t) in [("D", "t[b]"), ("", "t")] {
        assert_computes_but_in_wasm(
            &over_e_and_d(&aux_t(dims, "SUM(k[1:i])")),
            &[(t, &[3.0, 5.0, 6.0])],
        );
    }
}

/// The same for a function that sorts, ranks or shares a row, whose dimension
/// is named rather than starred. The bytecode has to know the row's length, and
/// one the model picks as it runs does not say it.
#[test]
fn a_function_over_a_computed_row_reads_all_of_it() {
    let nan = f64::NAN;
    for eqn in [
        "VECTOR SORT ORDER(m[E - 1, D], 0)",
        "VECTOR SORT ORDER(m[E - 1, *], 0)",
    ] {
        assert_computes(
            &over_e_and_d(&aux_t("E,D", eqn)),
            &[
                ("t[p,a]", &[nan; 3]),
                ("t[q,a]", &[2.0; 3]),
                ("t[q,b]", &[1.0; 3]),
                ("t[q,c]", &[0.0; 3]),
                ("t[r,a]", &[2.0; 3]),
            ],
        );
    }
    // Rows of `m` rise, and `k` is 3, 2, 1. The rows sum to 36, 66 and 96.
    type Row<'a> = (&'a str, [[f64; 3]; 3]);
    let rows: [Row; 4] = [
        (
            "VECTOR SORT ORDER(m[i, D], 1)",
            [[0.0; 3], [1.0; 3], [2.0; 3]],
        ),
        ("RANK(m[i, D], 1)", [[1.0; 3], [2.0; 3], [3.0; 3]]),
        (
            "ALLOCATE_BY_PRIORITY(m[i, D], k[D], 3, 1, 40)",
            [[11.0, 21.0, 31.0], [12.0, 19.0, 9.0], [13.0, 0.0, 0.0]],
        ),
        (
            "ALLOCATE_BY_PRIORITY(k[D], m[i, D], 3, 1, 4)",
            [[1.0; 3], [2.0; 3], [1.0; 3]],
        ),
    ];
    let unknown = "how many elements it is given";
    for (eqn, [a, b, c]) in rows {
        assert_a_host_alone_computes(
            &over_e_and_d(&aux_t("D", eqn)),
            ("t", unknown),
            &[("t[a]", &a), ("t[b]", &b), ("t[c]", &c)],
        );
    }
    assert_refused(
        &over_e_and_d(&aux_t("D", "VECTOR SORT ORDER(k[1:i], 1)")),
        "t",
        unknown,
    );
}

/// A smooth, a lag or a starting value of each element of an array is an array
/// the model has to keep. The bytecode compiler cannot do that inside a sum and
/// refuses it, where it would otherwise be one element's; in a host's run it is
/// what it is written out as a variable. That is right in both, and so is one of
/// a whole array the model has, or of one number.
#[test]
fn what_is_kept_for_each_element_inside_a_sum() {
    for (dims, t) in [("E", "t[q]"), ("E,D", "t[q,a]"), ("D", "t[b]"), ("", "t")] {
        // `v` is 0, 1, 2, `w` 1, 2, 3 and `i` starts at 1.
        for (eqn, func, want) in [
            ("SUM(SMTH1(v[*] + TIME, 2))", "smth1", [3.0, 3.0, 4.5]),
            ("SUM(PREVIOUS(v[*] * w[*]))", "previous", [0.0, 8.0, 8.0]),
            ("SUM(INIT(v[*] + w[*]))", "init", [9.0; 3]),
            ("MAX(INIT(m[*, i]))", "init", [31.0; 3]),
            ("SUM(INIT(w[INT(v[*:Late])]))", "init", [3.0; 3]),
            (
                "SUM(v[*] * PREVIOUS(SUM(m[*, *]) + w[*], 0))",
                "previous",
                [0.0, 602.0, 602.0],
            ),
            (
                "VECTOR SELECT(v[*], DELAY1(w[*], 2), 0, 0, 0)",
                "delay1",
                [8.0; 3],
            ),
        ] {
            assert_a_host_alone_computes(
                &over_e_and_d(&aux_t(dims, eqn)),
                (
                    "t",
                    &format!("'{func}' has one value for each element of the equation"),
                ),
                &[(t, &want)],
            );
        }
    }
    let project = over_e_and_d(
        r#"<aux name="kept"><dimensions><dim name="E"/></dimensions><eqn>INIT(w[E] + TIME)</eqn></aux>
<aux name="apart"><dimensions><dim name="E"/></dimensions><eqn>SUM(kept[*])</eqn></aux>
<aux name="stored"><dimensions><dim name="E"/></dimensions><eqn>SUM(PREVIOUS(w[*]))</eqn></aux>
<aux name="number"><dimensions><dim name="E"/></dimensions><eqn>SUM(w[*] * INIT(1 + SUM(w[*])))</eqn></aux>
<aux name="own"><dimensions><dim name="E"/></dimensions><eqn>PREVIOUS(v[*] * w[*])</eqn></aux>"#,
    );
    assert_computes(
        &project,
        &[
            ("apart[p]", &[6.0; 3]),
            ("stored[q]", &[0.0, 6.0, 6.0]),
            ("number[r]", &[42.0; 3]),
            ("own[r]", &[0.0, 6.0, 6.0]),
        ],
    );
}

/// Both arms of a conditional inside a sum say what the sum goes over, also
/// where the condition is settled before the run and only one is read.
#[test]
fn a_conditional_is_summed_over_the_dimensions_of_both_its_arms() {
    // v sums to 3, and to 9 with each element beside the three of k.
    for (dims, eqn, want) in [
        ("", "SUM(IF 1 = 1 THEN v[*] ELSE m[*, *])", vec![("t", 9.0)]),
        ("", "SUM(IF 1 = 2 THEN k[*] ELSE v[*])", vec![("t", 9.0)]),
        (
            "",
            "SUM((IF 1 = 1 THEN 2 ELSE k[*]) * v[*])",
            vec![("t", 18.0)],
        ),
        ("", "SUM(IF 1 = 1 THEN v[*] ELSE w[*])", vec![("t", 3.0)]),
        (
            "D",
            "SUM(IF D = 2 THEN m[*, *] ELSE v[*])",
            vec![("t[a]", 9.0), ("t[b]", 198.0), ("t[c]", 9.0)],
        ),
    ] {
        let want: Vec<(&str, [f64; 3])> = want.into_iter().map(|(n, v)| (n, [v; 3])).collect();
        let want: Vec<(&str, &[f64])> = want.iter().map(|(n, v)| (*n, &v[..])).collect();
        assert_computes(&over_e_and_d(&aux_t(dims, eqn)), &want);
    }
}

/// VECTOR SELECT pairs its two arrays by dimension: elements of one they share,
/// and every pair of elements of two they do not.
#[test]
fn vector_select_pairs_every_element_of_two_dimensions() {
    // m's rows are 11..13, 21..23, 31..33; v is 0, 1, 2; k is 3, 2, 1.
    for (dims, t, eqn, want) in [
        // (1 + 2) * (3 + 2 + 1)
        ("", "t", "VECTOR SELECT(v[*], k[*], 0, 0, 0)", 18.0),
        // each selected element of v with each of k: the mean of k
        ("", "t", "VECTOR SELECT(v[*], k[*], 0, 10, 0)", 2.0),
        // v picks rows q and r of m: 66 + 2 * 96
        ("", "t", "VECTOR SELECT(v[*], m[*, *], 0, 0, 0)", 258.0),
        ("", "t", "VECTOR SELECT(m[*, *], v[*], 0, 0, 0)", 258.0),
        // one row or column of m, by the equation's own element
        (
            "E",
            "t[q]",
            "VECTOR SELECT(k[*], m[E, *], 0, 0, 0)",
            63.0 + 44.0 + 23.0,
        ),
        (
            "D",
            "t[b]",
            "VECTOR SELECT(v[*], m[*, D], 0, 6, 0)",
            22.0 + 32.0,
        ),
        (
            "D",
            "t[b]",
            "VECTOR SELECT(v[*], m[*, D] - D, 0, 9, 0)",
            30.0,
        ),
        ("E", "t[q]", "VECTOR SELECT(v[E], k[*], -1, 0, 0)", 6.0),
        ("E", "t[p]", "VECTOR SELECT(v[E], k[*], -1, 0, 0)", -1.0),
        // a selection that is a number: every value counts twice
        ("", "t", "VECTOR SELECT(2, k[*], 0, 0, 0)", 12.0),
        ("", "t", "VECTOR SELECT(v[*], w[i], 0, 6, 0)", 2.0),
    ] {
        let want: &[f64] = if eqn.contains("w[i]") {
            &[2.0, 4.0, 6.0]
        } else {
            &[want; 3]
        };
        assert_computes(&over_e_and_d(&aux_t(dims, eqn)), &[(t, want)]);
    }
    // 3, 2 and 1 of each row.
    assert_a_host_alone_computes(
        &over_e_and_d(&aux_t("D", "VECTOR SELECT(k[*], m[i, *], 0, 0, 0)")),
        ("t", "VECTOR SELECT pairs the elements"),
        &[("t[b]", &[70.0, 130.0, 190.0])],
    );
}

/// An allocation shares among the elements of the last dimension of its
/// requests, once for each element of the others, by the priorities of the
/// element being computed. `ALLOCATE BY PRIORITY`'s curve is `width` wide in
/// all, so with priorities three apart and a width of 2 whoever is first is
/// served in full before the next gets anything.
#[test]
fn each_element_of_the_other_dimensions_is_an_allocation_of_its_own() {
    // The requests are m's rows (36, 66 and 96 in all) or k (3, 2, 1).
    let priorities = r#"<aux name="first"><dimensions><dim name="D"/></dimensions><eqn>3 * D</eqn></aux>
<aux name="by_e"><dimensions><dim name="E"/><dim name="D"/></dimensions><eqn>IF E = 2 THEN 9 - 3 * D ELSE 3 * D</eqn></aux>
<aux name="profile"><dimensions><dim name="E"/><dim name="D"/><dim name="P"/></dimensions><eqn>IF P = 1 THEN 1 ELSE IF P = 2 THEN by_e[E, D] ELSE IF P = 3 THEN 2 ELSE 0</eqn></aux>"#;
    let with = |dims: &str, eqn: &str| over_e_and_d(&format!("{priorities}{}", aux_t(dims, eqn)));
    type Row = (&'static str, &'static str, &'static [(&'static str, f64)]);
    let rows: [Row; 7] = [
        // 20 to each row, the third column first: all 13 of p's, 7 of its 12;
        // 20 of q's 23, 20 of r's 33.
        (
            "E,D",
            "ALLOCATE_BY_PRIORITY(m[E, D], first[D], 3, 2, 20)",
            &[
                ("t[p,a]", 0.0),
                ("t[p,b]", 7.0),
                ("t[p,c]", 13.0),
                ("t[q,c]", 20.0),
                ("t[r,b]", 0.0),
            ],
        ),
        // The same requests for every element of E, each by priorities of its
        // own: q serves the first column first.
        (
            "E,D",
            "ALLOCATE_BY_PRIORITY(k[D], by_e[E, D], 3, 2, 4)",
            &[
                ("t[p,a]", 1.0),
                ("t[p,c]", 1.0),
                ("t[q,a]", 3.0),
                ("t[q,b]", 1.0),
                ("t[q,c]", 0.0),
            ],
        ),
        (
            "E,D",
            "ALLOCATE_BY_PRIORITY(k[D], first[D], 3, 2, E)",
            &[
                ("t[p,b]", 0.0),
                ("t[p,c]", 1.0),
                ("t[q,b]", 1.0),
                ("t[r,b]", 2.0),
                ("t[r,a]", 0.0),
            ],
        ),
        // A dimension of the equation's that neither has.
        (
            "D,E",
            "ALLOCATE_BY_PRIORITY(k[D], first[D], 3, 2, 2)",
            &[("t[c,p]", 1.0), ("t[b,r]", 1.0), ("t[a,q]", 0.0)],
        ),
        (
            "E,D",
            "ALLOCATE_AVAILABLE(k[D], profile[E, D, kind], 4)",
            &[
                ("t[p,a]", 1.0),
                ("t[p,c]", 1.0),
                ("t[q,a]", 3.0),
                ("t[q,c]", 0.0),
            ],
        ),
        // Every row at once, summed for each element of E.
        (
            "E",
            "SUM(ALLOCATE_BY_PRIORITY(m[E, *], first[*], 3, 2, 20))",
            &[("t[p]", 20.0), ("t[r]", 20.0)],
        ),
        (
            "",
            "SUM(ALLOCATE_BY_PRIORITY(m[*, *], first[*], 3, 2, 20))",
            &[("t", 60.0)],
        ),
    ];
    for (dims, eqn, want) in rows {
        let want: Vec<(&str, [f64; 3])> = want.iter().map(|&(n, v)| (n, [v; 3])).collect();
        let want: Vec<(&str, &[f64])> = want.iter().map(|(n, v)| (*n, &v[..])).collect();
        assert_computes(&with(dims, eqn), &want);
    }
    for (eqn, why) in [
        (
            "ALLOCATE_BY_PRIORITY(k[D], w[*:Late], 3, 2, 4)",
            "a priority for each request",
        ),
        (
            "ALLOCATE_AVAILABLE(k[D], profile[E, D, width], 4)",
            "reads four numbers",
        ),
    ] {
        assert_refused(&with("E,D", eqn), "t", why);
    }
}

/// A dimension's name, read as a value, is a number, and in a Vensim model an
/// element of a part of a dimension keeps the number it has in the whole
/// (Vensim's own runs: `mdl_vensim_truth`). In an XMILE model it is numbered in
/// the dimension named (XMILE 1.0, section 3.7.1).
#[test]
fn a_part_of_a_dimension_numbers_its_elements_as_the_file_it_came_from_does() {
    let vensim = mdl(
        "Age: young, adult, old, oldest ~~|\nLater: old, adult, oldest ~~|\nHead: young, adult ~~|
number[Later] = Later ~~|\nheads[Head] = Head ~~|\nx[Age] = Age * 10 ~~|
same[Age, Later] = IF THEN ELSE(Age = Later, 1, 0) ~~|
named[Later] = IF THEN ELSE(Later = adult, 1, 0) ~~|
total = SUM(number[Later!]) ~~|",
    );
    assert_computes(
        &vensim,
        &[
            ("number[old]", &[3.0; 3]),
            ("number[adult]", &[2.0; 3]),
            ("number[oldest]", &[4.0; 3]),
            ("heads[adult]", &[2.0; 3]),
            ("same[adult,adult]", &[1.0; 3]),
            ("same[adult,old]", &[0.0; 3]),
            ("same[old,old]", &[1.0; 3]),
            ("named[adult]", &[1.0; 3]),
            ("named[old]", &[0.0; 3]),
            ("total", &[9.0; 3]),
        ],
    );

    // In an index the number is the one the element has along what is indexed,
    // so one less is the element before it there. Vensim has no such index: it
    // is what a person can write once the model is here.
    let mut edited = vensim.clone();
    let later = |ident: &str, equation: &str| {
        simlin_base::datamodel::Variable::Aux(simlin_base::datamodel::Aux {
            ident: ident.to_string(),
            equation: simlin_base::datamodel::Equation::ApplyToAll(
                vec!["Later".to_string()],
                equation.to_string(),
            ),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: Default::default(),
        })
    };
    for (ident, equation) in [
        ("in_the_whole", "x[Later - 1]"),
        (
            "in_the_part",
            "IF Later = Age.old THEN 0 ELSE number[Later - 1]",
        ),
        ("as_it_runs", "x[Later - 1 + 0 * TIME]"),
    ] {
        edited.models[0].variables.push(later(ident, equation));
    }
    assert_computes(
        &edited,
        &[
            ("in_the_whole[old]", &[20.0; 3]),
            ("in_the_whole[adult]", &[10.0; 3]),
            ("in_the_whole[oldest]", &[30.0; 3]),
            ("in_the_part[adult]", &[3.0; 3]),
            ("in_the_part[oldest]", &[2.0; 3]),
            ("as_it_runs[adult]", &[10.0; 3]),
        ],
    );
    let mut edited = vensim.clone();
    let range = later("summed", "SUM(x[1:Later])");
    edited.models[0].variables.push(range);
    assert_computes_but_in_wasm(&edited, &[("summed[old]", &[60.0; 3])]);

    let xmile = over_e(
        r#"<aux name="number"><dimensions><dim name="Late"/></dimensions><eqn>Late</eqn></aux>
<aux name="before"><dimensions><dim name="Late"/></dimensions><eqn>number[Late - 1]</eqn></aux>"#,
    );
    assert_computes(
        &xmile,
        &[
            ("number[q]", &[1.0; 3]),
            ("number[r]", &[2.0; 3]),
            ("before[r]", &[1.0; 3]),
        ],
    );
}

/// `VECTOR ELM MAP` gives the value that is so many elements on from the one
/// its first argument names, over the whole variable, and a dimension of the
/// equation named there is the element being computed: each row of
/// `rows[Row,Part] = VECTOR ELM MAP(m[Row,a], off[Part])` is read from its own
/// (Vensim's run of `f` in `test/sdeverywhere/models/vector`, whose offsets are
/// over the dimension of the source; `compiler::Context::lower_elm_map`).
#[test]
fn a_mapped_element_is_counted_from_the_one_the_source_names() {
    let nan = f64::NAN;
    let vensim = mdl("All: a, b, c, d ~~|\nPart: b, c, d ~~|\nRow: r1, r2 ~~|
off[Part] = 0, 1, 2 ~~|\nwhole[All] = 0, 1, 2, 3 ~~|
m[Row, All] = 1, 2, 3, 4; 10, 20, 30, 40; ~~|
rows[Row, Part] = VECTOR ELM MAP(m[Row, a], off[Part]) ~~|
all rows[Row, All] = VECTOR ELM MAP(m[Row, a], whole[All]) ~~|
total[Row] = SUM(VECTOR ELM MAP(m[Row, a], off[Part!])) ~~|");
    assert_computes(
        &vensim,
        &[
            ("rows[r1,b]", &[1.0; 3]),
            ("rows[r1,d]", &[3.0; 3]),
            ("rows[r2,b]", &[10.0; 3]),
            ("rows[r2,c]", &[20.0; 3]),
            ("rows[r2,d]", &[30.0; 3]),
            ("all_rows[r1,d]", &[4.0; 3]),
            ("all_rows[r2,a]", &[10.0; 3]),
            ("all_rows[r2,d]", &[40.0; 3]),
            ("total[r1]", &[6.0; 3]),
            ("total[r2]", &[60.0; 3]),
        ],
    );

    // The offset is one number for the element being computed, however it is
    // written: a variable, a constant, or worked out.
    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a [f64])]);
    let each: &[Case] = &[
        (
            "E,D",
            "VECTOR ELM MAP(m[E, a], k[D] - 1)",
            &[
                ("t[p,a]", &[13.0; 3]),
                ("t[q,a]", &[23.0; 3]),
                ("t[r,c]", &[31.0; 3]),
            ],
        ),
        (
            "E",
            "VECTOR ELM MAP(y[E], v[E])",
            &[
                ("t[p]", &[10.0; 3]),
                ("t[q]", &[30.0; 3]),
                ("t[r]", &[nan; 3]),
            ],
        ),
        (
            "E",
            "VECTOR ELM MAP(y[p], i)",
            &[("t[p]", &[20.0, 30.0, nan]), ("t[r]", &[20.0, 30.0, nan])],
        ),
        (
            "D",
            "VECTOR ELM MAP(m[p, D], 1)",
            &[("t[a]", &[12.0; 3]), ("t[c]", &[21.0; 3])],
        ),
        (
            "E",
            "SUM(VECTOR ELM MAP(y[p], v[E]))",
            &[("t[p]", &[10.0; 3]), ("t[r]", &[30.0; 3])],
        ),
        (
            "",
            "VECTOR ELM MAP(y[q], i - 1)",
            &[("t", &[20.0, 30.0, nan])],
        ),
        ("", "VECTOR ELM MAP(y[q], 1)", &[("t", &[30.0; 3])]),
        // A name inside another function's array is what it is there.
        (
            "E",
            "VECTOR SORT ORDER(VECTOR ELM MAP(y[p], v[E]), 0)",
            &[("t[p]", &[2.0; 3]), ("t[r]", &[0.0; 3])],
        ),
        (
            "E",
            "VECTOR SORT ORDER(VECTOR ELM MAP(y[E], 0 * v[E]), 0)",
            &[("t[p]", &[2.0; 3]), ("t[r]", &[0.0; 3])],
        ),
    ];
    for (dims, eqn, expected) in each {
        assert_computes(&over_e_and_d(&aux_t(dims, eqn)), expected);
    }

    // A host takes no source that is picked as the model runs.
    let picked = over_e_and_d(&aux_t("D", "VECTOR ELM MAP(m[i, D], 1)"));
    assert_the_bytecode_alone_computes(
        &picked,
        "counts from cannot change as the model runs",
        &[("t[a]", &[12.0, 22.0, 32.0]), ("t[c]", &[21.0, 31.0, nan])],
    );
    assert_refused(
        &over_e_and_d(&aux_t("", "SUM(VECTOR ELM MAP(y[1 + v[*]], 0))")),
        "t",
        "reads several elements of 'y'",
    );

    for (dims, eqn, why) in [
        // No offset says which row.
        (
            "D",
            "VECTOR ELM MAP(m[*, a], k[D])",
            "its first argument is all of 'e'",
        ),
        // Outside a reduction a `*` is no one element.
        (
            "",
            "VECTOR ELM MAP(y[*], i)",
            "its first argument is all of 'e'",
        ),
        (
            "E",
            "VECTOR ELM MAP(y[*], v[E])",
            "its first argument is all of 'e'",
        ),
    ] {
        assert_refused(&over_e_and_d(&aux_t(dims, eqn)), "t", why);
    }
}

/// An array function given a part of a dimension by name works along the part:
/// it shares, sorts and ranks among those elements alone, as the same function
/// over `*` of the part does. For an allocation Vensim's rule says so (it goes
/// along the last subscript of the requests); that a sort or a rank numbers its
/// elements along the part is unverified, since no run checked in has one.
#[test]
fn an_array_function_over_a_part_of_a_dimension_works_along_the_part() {
    let farms = |dims: &str, equation: &str| {
        xmile(
            r#"<dim name="Farm"><elem name="f1"/><elem name="f2"/><elem name="f3"/><elem name="f4"/></dim>
<dim name="Late"><elem name="f3"/><elem name="f4"/></dim>
<dim name="Ends"><elem name="f1"/><elem name="f4"/></dim>
<dim name="Turned"><elem name="f4"/><elem name="f3"/><elem name="f2"/><elem name="f1"/></dim>
<dim name="Year"><elem name="y1"/><elem name="y2"/></dim>
<dim name="Slot" size="4"/><dim name="Early" size="2"/>"#,
            &format!(
                r#"<aux name="demand"><dimensions><dim name="Farm"/></dimensions><eqn>10</eqn></aux>
<aux name="prio"><dimensions><dim name="Farm"/></dimensions><eqn>10 - Farm</eqn></aux>
<aux name="numbered"><dimensions><dim name="Slot"/></dimensions><eqn>10 - Slot</eqn></aux>
<aux name="by_year"><dimensions><dim name="Year"/><dim name="Farm"/></dimensions><eqn>IF Year = 1 THEN 10 - Farm ELSE Farm</eqn></aux>
{}"#,
                aux_t(dims, equation)
            ),
            "",
        )
    };
    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, f64)]);
    let cases: &[Case] = &[
        // The priorities are 9, 8, 7, 6: `f3` and `f4` share 15 as 10 and 5.
        (
            "Late",
            "ALLOCATE_BY_PRIORITY(demand[Late], prio[Late], 0, 1, 15)",
            &[("t[f3]", 10.0), ("t[f4]", 5.0)],
        ),
        (
            "Late",
            "ALLOCATE_BY_PRIORITY(demand[*:Late], prio[Late], 0, 1, 15)",
            &[("t[f3]", 10.0), ("t[f4]", 5.0)],
        ),
        (
            "Ends",
            "ALLOCATE_BY_PRIORITY(demand[Ends], prio[Ends], 0, 1, 15)",
            &[("t[f1]", 10.0), ("t[f4]", 5.0)],
        ),
        (
            "Year,Late",
            "ALLOCATE_BY_PRIORITY(demand[Late], by_year[Year, Late], 0, 0.5, 15)",
            &[
                ("t[y1,f3]", 10.0),
                ("t[y1,f4]", 5.0),
                ("t[y2,f3]", 5.0),
                ("t[y2,f4]", 10.0),
            ],
        ),
        (
            "Late",
            "VECTOR SORT ORDER(prio[Late], -1)",
            &[("t[f3]", 0.0), ("t[f4]", 1.0)],
        ),
        (
            "Late",
            "VECTOR SORT ORDER(prio[Late] * 2, 1)",
            &[("t[f3]", 1.0), ("t[f4]", 0.0)],
        ),
        (
            "Ends",
            "VECTOR SORT ORDER(prio[Ends], 1)",
            &[("t[f1]", 1.0), ("t[f4]", 0.0)],
        ),
        (
            "Turned",
            "VECTOR SORT ORDER(prio[Turned], 1)",
            &[("t[f4]", 0.0), ("t[f1]", 3.0)],
        ),
        (
            "Late",
            "RANK(prio[Late], 1)",
            &[("t[f3]", 2.0), ("t[f4]", 1.0)],
        ),
        (
            "Early",
            "VECTOR SORT ORDER(numbered[Early], 1)",
            &[("t[1]", 1.0), ("t[2]", 0.0)],
        ),
        // All of the dimension is still all of it.
        (
            "Farm",
            "VECTOR SORT ORDER(prio[Farm], 1)",
            &[("t[f1]", 3.0), ("t[f4]", 0.0)],
        ),
    ];
    for (dims, equation, expected) in cases {
        let expected: Vec<(&str, [f64; 3])> =
            expected.iter().map(|(name, v)| (*name, [*v; 3])).collect();
        let expected: Vec<(&str, &[f64])> =
            expected.iter().map(|(name, v)| (*name, &v[..])).collect();
        assert_computes(&farms(dims, equation), &expected);
    }
    // Named, the part is the equation's element of the order, and only the star
    // is what the sum goes along: 20 times the place of each. The bytecode goes
    // along both at once.
    let project = farms(
        "Late",
        "SUM(VECTOR SORT ORDER(prio[Late], 1) * demand[*:Late])",
    );
    assert_a_host_computes(&project, &[("t[f3]", &[20.0; 3]), ("t[f4]", &[0.0; 3])]);
    let vm = vm_results_for_special(&project, "main");
    assert_holds("vm", &vm, &[("t[f3]", &[10.0; 3]), ("t[f4]", &[10.0; 3])]);
}

/// Bytecode reads an allocation's requests and its priorities place by place, so
/// priorities over a dimension that has the requesters in another order are
/// refused, which would serve one requester by another's priority; priorities
/// over one with each of them in the same place are read. In a host's run a
/// priority goes with the request of its name, or the one it is mapped to.
#[test]
fn an_allocation_by_priorities_in_another_order() {
    let farms = |variables: &str| {
        xmile(
            r#"<dim name="Farm"><elem name="f1"/><elem name="f2"/><elem name="f3"/></dim>
<dim name="Order"><elem name="f3"/><elem name="f1"/><elem name="f2"/></dim>
<dim name="Again"><elem name="f1"/><elem name="f2"/><elem name="f3"/></dim>
<dim name="Owner"><elem name="o1"/><elem name="o2"/><elem name="o3"/><simlin:mapping target="Farm"/></dim>
<dim name="Turned"><elem name="u1"/><elem name="u2"/><elem name="u3"/>
<simlin:mapping target="Farm"><simlin:elem from="u1" to="f3"/><simlin:elem from="u2" to="f2"/><simlin:elem from="u3" to="f1"/></simlin:mapping></dim>
<dim name="Row" size="3"/><dim name="Col" size="3"/>"#,
            &format!(
                r#"<aux name="demand"><dimensions><dim name="Farm"/></dimensions><eqn>10</eqn></aux>
<aux name="want"><dimensions><dim name="Row"/><dim name="Col"/></dimensions><eqn>10</eqn></aux>
<aux name="first"><dimensions><dim name="Col"/></dimensions><eqn>4 - Col</eqn></aux>
<aux name="turned"><dimensions><dim name="Col"/><dim name="Row"/></dimensions><eqn>4 - Col</eqn></aux>
{variables}"#
            ),
            "",
        )
    };
    let over = |dim: &str| {
        farms(&format!(
            r#"<aux name="prio"><dimensions><dim name="{dim}"/></dimensions><eqn>10 - {dim}</eqn></aux>
{}"#,
            aux_t("Farm", "ALLOCATE_BY_PRIORITY(demand[*], prio[*], 0, 1, 10)")
        ))
    };
    for dim in ["Farm", "Again", "Owner"] {
        assert_computes(&over(dim), &[("t[f1]", &[10.0; 3]), ("t[f3]", &[0.0; 3])]);
    }
    // `f3` is the first of both, and has the highest priority.
    for dim in ["Order", "Turned"] {
        assert_a_host_alone_computes(
            &over(dim),
            ("t", "in the same order"),
            &[("t[f1]", &[0.0; 3]), ("t[f3]", &[10.0; 3])],
        );
    }
    // Two numbered dimensions of one length have their elements in the same
    // places, but not those of the rows and the columns of a square.
    let of = |equation: &str| farms(&aux_t("Row,Col", equation));
    assert_computes(
        &of("ALLOCATE_BY_PRIORITY(want[*,*], first[*], 0, 1, 10)"),
        &[("t[2,1]", &[10.0; 3]), ("t[2,3]", &[0.0; 3])],
    );
    assert_a_host_alone_computes(
        &of("ALLOCATE_BY_PRIORITY(want[*,*], turned[*,*], 0, 1, 10)"),
        ("t", "in the same order"),
        &[("t[2,1]", &[10.0; 3]), ("t[2,3]", &[0.0; 3])],
    );
}

/// An IF inside a sum that reads a row only where there is one (`IF E > 1 THEN
/// m[E - 1, *]`) runs: the element with no such row takes the other branch, and
/// the one it does not take is no read.
#[test]
fn a_sum_reads_a_row_only_where_its_condition_does() {
    // `m[E,D]` sums to 36, 66 and 96 along its rows, and `k[D]` is 3, 2, 1.
    let cases: &[(&str, &[(&str, f64)])] = &[
        (
            "SUM(IF E > 1 THEN m[E - 1, *] ELSE k[*])",
            &[("t[p]", 6.0), ("t[q]", 36.0), ("t[r]", 66.0)],
        ),
        // One number beside a row is that number for each of the row.
        (
            "SUM(IF E > 1 THEN m[E - 1, *] ELSE 2)",
            &[("t[p]", 6.0), ("t[q]", 36.0), ("t[r]", 66.0)],
        ),
        (
            "SUM(IF E > 1 THEN m[E - 1, *] * 2 + k[*] ELSE k[*])",
            &[("t[p]", 6.0), ("t[q]", 78.0), ("t[r]", 138.0)],
        ),
        (
            "SUM(IF E = 3 THEN k[*] ELSE IF E = 2 THEN m[E + 1, *] ELSE m[E - 0, *])",
            &[("t[p]", 36.0), ("t[q]", 96.0), ("t[r]", 6.0)],
        ),
        (
            "MAX(IF E < 3 THEN m[E + 1, *] ELSE k[*])",
            &[("t[p]", 23.0), ("t[q]", 33.0), ("t[r]", 3.0)],
        ),
    ];
    for (equation, expected) in cases {
        let expected: Vec<(&str, [f64; 3])> =
            expected.iter().map(|(name, v)| (*name, [*v; 3])).collect();
        let expected: Vec<(&str, &[f64])> =
            expected.iter().map(|(name, v)| (*name, &v[..])).collect();
        assert_computes(&over_e_and_d(&aux_t("E", equation)), &expected);
    }
    // A recurrence whose first row is a number reads no row there.
    assert_computes(
        &over_e_and_d(&aux_t("E,D", "SUM(IF E > 1 THEN t[E - 1, *] ELSE 1) + D")),
        &[
            ("t[p,a]", &[4.0; 3]),
            ("t[p,c]", &[6.0; 3]),
            ("t[q,a]", &[16.0; 3]),
            ("t[r,a]", &[52.0; 3]),
        ],
    );
    // Where the row that is taken is no row, it is still told: by an error, or
    // by what is no number.
    assert_a_host_alone_computes(
        &over_e_and_d(&aux_t("E", "SUM(IF E > 0 THEN m[E - 1, *] * 2 ELSE k[*])")),
        ("t", "names none of its elements"),
        &[("t[p]", &[f64::NAN; 3]), ("t[r]", &[132.0; 3])],
    );
}

/// A mean of an array worked out over one dimension twice is refused by the
/// bytecode compiler, as a sum of one is: no array of the VM's says which of the
/// two each element is along, so inside another sum the mean read the diagonal.
/// The square itself, and a mean over two dimensions, are read, and a host's run
/// has every pair.
#[test]
fn a_mean_over_one_dimension_twice() {
    let square = |equation: &str| {
        over_e_and_d(&format!(
            r#"<aux name="sq"><dimensions><dim name="D"/><dim name="D"/></dimensions><eqn>5</eqn>
<element subscript="a,b"><eqn>14</eqn></element></aux>
<aux name="five"><eqn>5</eqn></aux>{}"#,
            aux_t("", equation)
        ))
    };
    // Eight fives and a 14 have a mean of 6; `k` sums to 6, and has a mean of 2.
    for (equation, want) in [
        ("SUM(k[*] * MEAN(MIN(sq[*,*], five)))", 6.0 * 5.0),
        ("SUM(k[*] * SUM(MIN(sq[*,*], five)))", 6.0 * 45.0),
        ("SUM(k[*] * MEAN(sq[*,*] * 2))", 6.0 * 12.0),
        ("SUM(k[*] * MEAN(sq[*,*] + k[*]))", 6.0 * 8.0),
    ] {
        assert_a_host_alone_computes(
            &square(equation),
            ("t", "an array operand here must be"),
            &[("t", &[want; 3])],
        );
    }
    // `m` is 11 to 33 and `k` sums to 6.
    for (equation, want) in [
        ("SUM(k[*] * MEAN(m[*,*] * 2))", 6.0 * 44.0),
        ("SUM(k[*] * MEAN(MIN(m[*,*], five)))", 6.0 * 5.0),
        ("SUM(k[*] * MEAN(i * 0 + five))", 6.0 * 5.0),
        ("MEAN(five * 2)", 10.0),
    ] {
        assert_computes(&square(equation), &[("t", &[want; 3])]);
    }
}

/// `VECTOR ELM MAP` counts from the element its source names, and a `!` (here a
/// `*`) names the element each term of a reduction is for, so a mapping inside
/// a reduction is the same mapping written as a variable first and then
/// reduced. No Vensim run checked in has the form: unverified.
#[test]
fn a_mapping_reduced_in_place_is_the_one_written_as_a_variable_first() {
    // Each map with its dimensions, those it is reduced over marked `!`, and
    // what the sum of it is.
    let maps: &[(&str, &str, f64)] = &[
        ("D!", "x[D!], off[D!]", 60.0),
        ("D!", "x[D!], zero[D!]", 60.0),
        ("D!", "x[D!], 0", 60.0),
        ("D!", "x[D!], one * 0", 60.0),
        ("R!,D!", "m[R!, D!], zero[D!]", 66.0),
        ("R!,D!", "m[R!, D!], row off[R!]", 39.0),
        ("R!,D!", "m[R!, D!], 0", 66.0),
        ("D!", "m[r2, D!], off back[D!]", 50.0),
        ("R!", "m[R!, a], one", 22.0),
        ("Late!,R!", "x[Late!], row off[R!]", 80.0),
        ("Late!", "x[Late!], off[Late!]", 40.0),
        ("Late!,D!", "x[Late!], zero[D!]", 150.0),
        ("D!", "x[a], off up[D!]", 60.0),
    ];
    let mut equations = "D: a, b, c ~~|\nLate: b, c ~~|\nR: r1, r2 ~~|
x[D] = 10, 20, 30 ~~|\noff[D] = 1, 1, -2 ~~|\nzero[D] = 0, 0, 0 ~~|
off back[D] = 1, 0, -2 ~~|\noff up[D] = 0, 1, 2 ~~|\nrow off[R] = 0, -1 ~~|\none = 1 ~~|
m[R, D] = 1, 2, 3; 10, 20, 30; ~~|\n"
        .to_string();
    let mut names = Vec::new();
    for (i, (over, args, sum)) in maps.iter().enumerate() {
        equations += &format!(
            "map{i}[{}] = VECTOR ELM MAP({}) ~~|\n",
            over.replace('!', ""),
            args.replace('!', "")
        );
        for function in ["SUM", "VMAX", "VMIN"] {
            equations += &format!(
                "{function} by {i} = {function}(map{i}[{over}]) ~~|\n\
                 {function} in {i} = {function}(VECTOR ELM MAP({args})) ~~|\n\
                 {function} beside {i} = {function}(1 + VECTOR ELM MAP({args})) - 1 ~~|\n"
            );
            names.push((function, i, args, *sum));
        }
    }
    let project = mdl(&equations);
    let vm = vm_results_for_special(&project, "main");
    let wasm = wasm_results_for_special(&project, "main").expect("wasm lowers the model");
    let host = try_simulated(&project).expect("a host runs the model");
    for results in [&host, &vm, &wasm] {
        for (function, i, args, sum) in &names {
            let of =
                |how: &str| series(results, &format!("{}_{how}_{i}", function.to_lowercase()))[0];
            let (by, inside, beside) = (of("by"), of("in"), of("beside"));
            assert_eq!(by, inside, "{function} of {args}");
            if *function == "SUM" {
                assert_eq!(by, *sum, "{args}");
            } else {
                assert_eq!(by, beside, "{function} of 1 + {args}");
            }
        }
    }
}

/// A mapping's source that is kept in a variable of the compiler's own (a
/// smooth, a lagged element picked as the model runs) is refused: the offsets
/// went over that variable, one value for each element of the equation, and
/// not over the one the person wrote. Vensim refuses any source that is not a
/// variable.
#[test]
fn a_mapping_of_a_value_kept_beside_the_equation_is_refused() {
    for (dims, equation) in [
        ("E", "VECTOR ELM MAP(PREVIOUS(y[INT(i)], 0), v[E])"),
        ("E", "VECTOR ELM MAP(INIT(y[INT(i)]), v[E])"),
        ("E", "VECTOR ELM MAP(PREVIOUS(y[E] + 0, 0), v[E])"),
        ("E", "VECTOR ELM MAP(SMTH1(y[E], 3), v[E])"),
        ("", "VECTOR ELM MAP(SMTH1(y[q], 3), 1)"),
    ] {
        assert_refused(
            &over_e_and_d(&aux_t(dims, equation)),
            "t",
            "has to be a variable",
        );
    }
    // Nor is one worked out in place mapped in a reduction, where each term would
    // be counted from the first value and not from its own.
    for equation in [
        "SUM(VECTOR ELM MAP(w[*] * 1, 0 * w[*]))",
        "MAX(VECTOR ELM MAP(w[*] + v[*], v[*]))",
        "SUM(1 + VECTOR ELM MAP(VECTOR ELM MAP(w[*], v[*]), 0 * w[*]))",
        "SUM(VECTOR ELM MAP(-w[*], 0))",
    ] {
        assert_refused(
            &over_e_and_d(&aux_t("", equation)),
            "t",
            "has to be a variable",
        );
    }
    // A lag of an element that is named is to the bytecode a read of the
    // variable's last step. A host takes no source but a variable.
    let why = "counts along a variable, and this is worked out";
    assert_the_bytecode_alone_computes(
        &over_e_and_d(&aux_t("E", "VECTOR ELM MAP(PREVIOUS(y[p], 0), v[E])")),
        why,
        &[("t[p]", &[0.0, 10.0, 10.0]), ("t[r]", &[0.0, 30.0, 30.0])],
    );
    let summed = "SUM(VECTOR ELM MAP(PREVIOUS(y[*]), 0 * v[*]))";
    let summed = over_e_and_d(&aux_t("", summed));
    assert_the_bytecode_alone_computes(&summed, why, &[("t", &[0.0, 60.0, 60.0])]);
}

/// Ranked within each region and summed, the ranks of five companies are 15 for
/// each region and their places in order 10, as they are where the ranks have a
/// variable of their own. The bytecode sums those of every region for each.
/// Neither has Vensim's word for it: no run checked in ranks inside a sum.
#[test]
fn a_rank_inside_a_sum_is_of_the_region_the_equation_is_at() {
    let project = mdl("Region: A, B, C ~~|\ncompany: c1, c2, c3, c4, c5 ~~|
revenue[Region, company] = 140, 5788, 5685, 4946, 5890; 8036, 3975, 1449, 9261, 8141; 8050, 6614, 927, 1263, 4399; ~~|
ranked[Region, company] = VECTOR RANK(revenue[Region, company], 1) ~~|
of ranked[Region] = SUM(ranked[Region, company!]) ~~|
at once[Region] = SUM(VECTOR RANK(revenue[Region, company!], 1)) ~~|
sorted at once[Region] = SUM(VECTOR SORT ORDER(revenue[Region, company!], 1)) ~~|");
    for region in ["a", "b", "c"] {
        let names = ["of_ranked", "at_once", "sorted_at_once"].map(|n| format!("{n}[{region}]"));
        let [of_ranked, at_once, sorted] = names.each_ref().map(|n| n.as_str());
        assert_computes(&project, &[(of_ranked, &[15.0; 3])]);
        assert_a_host_computes(&project, &[(at_once, &[15.0; 3]), (sorted, &[10.0; 3])]);
        let vm = vm_results_for_special(&project, "main");
        assert_holds("vm", &vm, &[(at_once, &[45.0; 3]), (sorted, &[30.0; 3])]);
    }
}

/// `RANK`, which is Vensim's `VECTOR RANK`, ranks along the last subscript, once
/// for each element of the others, and ascending for any direction above 0.
///
/// The numbers are Vensim's: the first time step of its run in
/// `test/test-models/tests/vector_order` (`revenue RANK2B` and its siblings in
/// `output.tab`), of the revenues in `input.xlsx`. That model reads them from the
/// spreadsheet, which the MDL reader does not, so they are written out here. Of a
/// direction that is neither 0 nor 1 no run is checked in; that it is by its sign
/// is Vensim's documentation of the function (GH #1026).
#[test]
fn a_rank_goes_along_the_last_dimension_as_vensims_does() {
    let project = mdl(
        "Region: A, B, C ~~|\ncompany: company1, company2, company3, company4, company5 ~~|
revenue2B[Region, company] = 140, 5788, 5685, 4946, 5890; 8036, 3975, 1449, 9261, 8141; 8050, 6614, 927, 1263, 4399; ~~|
revenue2A[company, Region] = 140, 8036, 8050; 5788, 3975, 6614; 5685, 1449, 927; 4946, 9261, 1263; 5890, 8141, 4399; ~~|
RANK2B[Region, company] = VECTOR RANK(revenue2B[Region, company], 1) ~~|
RANK neg2B[Region, company] = VECTOR RANK(revenue2B[Region, company], 0) ~~|
RANK2A[company, Region] = VECTOR RANK(revenue2A[company, Region], 1) ~~|
RANK neg2A[company, Region] = VECTOR RANK(revenue2A[company, Region], 0) ~~|
RANK by 2[Region, company] = VECTOR RANK(revenue2B[Region, company], 2) ~~|
RANK by half[Region, company] = VECTOR RANK(revenue2B[Region, company], 0.4) ~~|
RANK by less[Region, company] = VECTOR RANK(revenue2B[Region, company], -2) ~~|
RANK of one[company] = VECTOR RANK(revenue2B[B, company], 1) ~~|
all ranks = SUM(VECTOR RANK(revenue2B[Region!, company!], 1)) ~~|",
    );
    let regions = ["a", "b", "c"];
    let companies: Vec<String> = (1..=5).map(|i| format!("company{i}")).collect();
    let by_region: Vec<String> = regions
        .iter()
        .flat_map(|r| companies.iter().map(move |c| format!("[{r},{c}]")))
        .collect();
    let by_company: Vec<String> = companies
        .iter()
        .flat_map(|c| regions.iter().map(move |r| format!("[{c},{r}]")))
        .collect();
    let ascending: &[f64] = &[
        1.0, 4.0, 3.0, 2.0, 5.0, 3.0, 2.0, 1.0, 5.0, 4.0, 5.0, 4.0, 1.0, 2.0, 3.0,
    ];
    let descending: &[f64] = &[
        5.0, 2.0, 3.0, 4.0, 1.0, 3.0, 4.0, 5.0, 1.0, 2.0, 1.0, 2.0, 5.0, 4.0, 3.0,
    ];
    let turned: &[f64] = &[
        1.0, 2.0, 3.0, 2.0, 1.0, 3.0, 3.0, 2.0, 1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0,
    ];
    let turned_descending: &[f64] = &[
        3.0, 2.0, 1.0, 2.0, 3.0, 1.0, 1.0, 2.0, 3.0, 2.0, 1.0, 3.0, 2.0, 1.0, 3.0,
    ];
    let mut expected: Vec<(String, [f64; 3])> = Vec::new();
    for (name, elements, ranks) in [
        ("rank2b", &by_region, ascending),
        ("rank_neg2b", &by_region, descending),
        ("rank2a", &by_company, turned),
        ("rank_neg2a", &by_company, turned_descending),
        ("rank_by_2", &by_region, ascending),
        ("rank_by_half", &by_region, ascending),
        ("rank_by_less", &by_region, descending),
        (
            "rank_of_one",
            &companies.iter().map(|c| format!("[{c}]")).collect(),
            &ascending[5..10],
        ),
    ] {
        assert_eq!(elements.len(), ranks.len(), "{name}");
        for (element, rank) in elements.iter().zip(ranks) {
            expected.push((format!("{name}{element}"), [*rank; 3]));
        }
    }
    // The ranks of three rows of five.
    expected.push(("all_ranks".to_string(), [45.0; 3]));
    let expected: Vec<(&str, &[f64])> = expected
        .iter()
        .map(|(name, ranks)| (name.as_str(), &ranks[..]))
        .collect();
    assert_computes(&project, &expected);
}

/// One number given to a function of an array is an array of one: it ranks 1,
/// its sort order is 0, and an allocation shares among one, at each element of
/// the equation that asks and in one with no dimensions.
#[test]
fn a_function_of_an_array_given_one_number_has_one_answer() {
    // `i` is 1, 2, 3; `m[q, b]` is 22 and `y[q]` 20.
    for (equation, want) in [
        ("RANK(i, 1)", [1.0; 3]),
        ("RANK(y[q], 1)", [1.0; 3]),
        ("VECTOR SORT ORDER(i, 1) + 5", [5.0; 3]),
        ("VECTOR SORT ORDER(m[q, b], 0)", [0.0; 3]),
        ("ALLOCATE_BY_PRIORITY(y[q], i, 1, 1, 8)", [8.0; 3]),
        ("ALLOCATE_BY_PRIORITY(i, i, 1, 1, 40)", [1.0, 2.0, 3.0]),
        ("ALLOCATE_AVAILABLE(y[q], one[*], 8)", [8.0; 3]),
        // A value is weighed by its selection.
        ("VECTOR SELECT(i, i, 7, 0, 0)", [1.0, 4.0, 9.0]),
        ("VECTOR SELECT(i, y[q], 7, 0, 0)", [20.0, 40.0, 60.0]),
        ("VECTOR SELECT(1, k[*], 7, 0, 0)", [6.0; 3]),
        ("SUM(RANK(i, 1))", [1.0; 3]),
    ] {
        for (dims, elements) in [("E", vec!["t[p]", "t[q]", "t[r]"]), ("", vec!["t"])] {
            let project = over_e_and_d(&format!(
                r#"<aux name="one"><dimensions><dim name="P"/></dimensions><eqn>1</eqn></aux>{}"#,
                aux_t(dims, equation)
            ));
            let expected: Vec<(&str, &[f64])> =
                elements.iter().map(|name| (*name, &want[..])).collect();
            assert_computes(&project, &expected);
        }
    }
    // The bytecode compiler refuses a number that is no variable's where an array
    // belongs; in a host's run it is an array of one like any other.
    for (equation, want) in [
        ("VECTOR SELECT(0, y[q], 7, 0, 0)", 7.0),
        ("RANK(3, 1)", 1.0),
    ] {
        assert_a_host_alone_computes(
            &over_e_and_d(&aux_t("E", equation)),
            ("t", "an array operand here must be"),
            &[("t[p]", &[want; 3])],
        );
    }
    // One priority is not one for each request, nor three of them one's.
    for equation in [
        "ALLOCATE_BY_PRIORITY(y[*], i, 3, 1, 8)",
        "ALLOCATE_BY_PRIORITY(i, y[*], 3, 1, 8)",
    ] {
        assert_refused(
            &over_e_and_d(&aux_t("E", equation)),
            "t",
            "a priority for each request",
        );
    }
}

/// An index that is an array function's (`w[RANK(v[*], 0)]`), in the operand of
/// another, picks an element for each it gives, as an index that reads an array
/// does, in an equation for each element as in one with no dimensions.
#[test]
fn an_index_that_ranks_an_array_picks_an_element_for_each() {
    // `v` is 0, 1, 2 and `w` 1, 2, 3, so the ranks downwards are 3, 2, 1.
    for (equation, want) in [
        ("SUM(w[RANK(v[*], 0)] * w[*])", 10.0),
        ("SUM(w[RANK(v[*], 0)])", 6.0),
        ("SUM(w[1 + VECTOR SORT ORDER(v[*], 0)] * w[*])", 10.0),
        ("MAX(w[RANK(v[*], 0)] - w[*])", 2.0),
    ] {
        assert_computes(&over_e_and_d(&aux_t("", equation)), &[("t", &[want; 3])]);
        let want = [want; 3];
        assert_computes(
            &over_e_and_d(&aux_t("E", equation)),
            &[("t[p]", &want), ("t[r]", &want)],
        );
    }
    for (equation, want) in [
        ("VECTOR SORT ORDER(w[RANK(v[E], 0)], 1)", [2.0, 1.0, 0.0]),
        ("RANK(w[RANK(v[E], 0)], 1)", [3.0, 2.0, 1.0]),
        // Each asks for 20 by the priorities 3, 2, 1.
        (
            "ALLOCATE_BY_PRIORITY(0 * v[E] + 20, w[RANK(v[E], 0)], 3, 0.1, 30)",
            [20.0, 10.0, 0.0],
        ),
        // Outside another function the index is the element's own.
        ("w[RANK(v[E], 0)]", [3.0, 2.0, 1.0]),
        ("w[RANK(v[E], 0)] + SUM(w[*])", [9.0, 8.0, 7.0]),
    ] {
        assert_computes(
            &over_e_and_d(&aux_t("E", equation)),
            &[
                ("t[p]", &[want[0]; 3]),
                ("t[q]", &[want[1]; 3]),
                ("t[r]", &[want[2]; 3]),
            ],
        );
    }
}

/// An allocation gives out no more than there is: where the price is far past
/// every priority, and where equal priorities have no width between them.
#[test]
fn an_allocation_gives_out_no_more_than_there_is() {
    let of = |equation: &str| {
        over_e_and_d(&format!(
            r#"<aux name="asked"><dimensions><dim name="E"/></dimensions><eqn>100</eqn></aux>
<aux name="pull"><dimensions><dim name="E"/><dim name="P"/></dimensions><eqn>IF P = 1 THEN 5 ELSE 1</eqn></aux>
<aux name="same"><dimensions><dim name="E"/></dimensions><eqn>1</eqn></aux>{}"#,
            aux_t("E", equation)
        ))
    };
    for (equation, each) in [
        (
            "ALLOCATE_AVAILABLE(asked[E], pull[E, kind], 10)",
            10.0 / 3.0,
        ),
        (
            "ALLOCATE_BY_PRIORITY(asked[E], same[E], 3, 0, 10)",
            10.0 / 3.0,
        ),
        (
            "ALLOCATE_BY_PRIORITY(asked[E], same[E], 3, 1, 10)",
            10.0 / 3.0,
        ),
    ] {
        assert_computes(
            &of(equation),
            &[
                ("t[p]", &[each; 3]),
                ("t[q]", &[each; 3]),
                ("t[r]", &[each; 3]),
            ],
        );
    }
}
