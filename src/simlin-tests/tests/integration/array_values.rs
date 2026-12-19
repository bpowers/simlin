// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What an array equation computes, on both backends.
//!
//! Each model is the text of a file a person could open, read by the XMILE or
//! the Vensim reader and run by the VM and by the generated wasm, and each
//! expected value is worked out by hand or read off Vensim's own output. Two
//! backends that agree prove nothing about either, since the wasm lowering
//! mirrors the VM opcode for opcode.

use std::io::BufReader;

use simlin_base::Results;
use simlin_base::common::{Canonical, Ident};
use simlin_base::datamodel::Project;
use simlin_engine::db::{
    DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
    sync_from_datamodel_incremental,
};

use crate::test_helpers::{vm_results_for_special, wasm_results_for_special};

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

fn series(results: &Results, name: &str) -> Vec<f64> {
    let offset = *results
        .offsets
        .get(&Ident::<Canonical>::new(name))
        .unwrap_or_else(|| panic!("no series {name}"));
    results.iter().map(|row| row[offset]).collect()
}

/// Run `project` on both backends and hold each named series to its values,
/// one per saved step. A not-a-number is expected as one.
fn assert_computes(project: &Project, expected: &[(&str, &[f64])]) {
    let vm = vm_results_for_special(project, "main");
    let wasm =
        wasm_results_for_special(project, "main").expect("the wasm backend lowers the model");
    for (backend, results) in [("vm", &vm), ("wasm", &wasm)] {
        for (name, want) in expected {
            let got = series(results, name);
            let same = got.len() == want.len()
                && got.iter().zip(*want).all(|(got, want)| {
                    (got.is_nan() && want.is_nan()) || (got - want).abs() < 1e-9
                });
            assert!(same, "{backend}: {name} is {got:?}, not {want:?}");
        }
    }
}

/// Hold `project` to being refused, with an error on `variable` whose message
/// holds `why`.
fn assert_refused(project: &Project, variable: &str, why: &str) {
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

const D: &str = r#"<dim name="D"><elem name="a"/><elem name="b"/><elem name="c"/></dim>"#;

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

const E: &str = r#"<dim name="E"><elem name="p"/><elem name="q"/><elem name="r"/></dim>"#;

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
    // equation works out has nothing to turn.
    assert_computes(&of("MAX(m[*,*] - n')"), &[("t", &[-66.0; 3])]);
    assert_refused(&of("SUM((m[*,*] * 2)')"), "t", "transpose");
}
