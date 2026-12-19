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
