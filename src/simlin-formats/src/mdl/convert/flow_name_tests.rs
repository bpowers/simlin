// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A stock names its flows as the flows are declared, whatever a name holds
//! that the engine reads one way in quotes and another without: a period, a
//! line break with spaces around it.

use crate::mdl::parse_mdl;
use simlin_base::datamodel::{Project, Variable};
use simlin_engine::Vm;
use simlin_engine::db::{
    LtmOverlay, SimlinDb, compile_project_incremental, sync_from_datamodel_incremental,
};

const CONTROL: &str =
    "INITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n";

const NAMES: &[&str] = &[
    "Plain name",
    "Bob's rate",
    "Café",
    "\"a, b - (c)\"",
    "\"Goal 1.5 for Temperature\"",
    "\"Name with \\n Newline Character\"",
    "\"no\\nspaces\"",
    "\"1.5 \\n 2.5\"",
];

/// Where the project's one stock is after a step of one.
fn stock_after_a_step(project: &Project, source: &str) -> f64 {
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let compiled = compile_project_incremental(&db, sync.project, "main", LtmOverlay::Off)
        .unwrap_or_else(|err| panic!("{source}\ndoes not compile: {err}"));
    let mut vm = Vm::new(compiled).expect("the VM builds");
    vm.run_to_end().expect("the model runs");
    let series = simlin_engine::test_common::collect_results(&vm.into_results());
    let mut stocks = project.models[0]
        .variables
        .iter()
        .filter_map(|var| match var {
            Variable::Stock(stock) => Some(simlin_base::canonicalize(&stock.ident)),
            _ => None,
        });
    let stock = stocks.next().expect("a stock");
    assert!(stocks.next().is_none());
    *series[stock.as_ref()]
        .last()
        .expect("the run saves its end")
}

#[test]
fn a_stock_names_its_flows_as_they_are_declared() {
    for name in NAMES {
        for (equations, end) in [
            // A rate that is no flow, for which the reader makes one named for
            // the stock.
            (format!("{name} = INTEG(1, 67) ~~|\n"), 68.0),
            (
                format!("Level = INTEG({name}, 67) ~~|\n{name} = 2 ~~|\n"),
                69.0,
            ),
            (
                format!("Level = INTEG(-{name}, 67) ~~|\n{name} = 2 ~~|\n"),
                65.0,
            ),
        ] {
            let source = format!("{equations}{CONTROL}");
            let project = parse_mdl(&source).unwrap_or_else(|err| panic!("{source}\n{err}"));
            assert_eq!(stock_after_a_step(&project, &source), end, "{source}");
        }
    }
}
