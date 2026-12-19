// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which elements each of a variable's equations defines, by what the read
//! model computes. A stock's rate is read apart from its initial value (the
//! reader makes a net flow of a rate that is not plain flows), so every row
//! is asked of an auxiliary, a stock's initial value and a stock's rate.

use crate::mdl::parse_mdl;
use simlin_engine::Vm;
use simlin_engine::db::{
    LtmOverlay, SimlinDb, compile_project_incremental, sync_from_datamodel_incremental,
};

pub(super) const CONTROL: &str =
    "INITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n";

/// `name`'s elements and their values at `step`, in name order.
pub(super) fn values(source: &str, name: &str, step: usize) -> Vec<(String, f64)> {
    let project = parse_mdl(source).expect("the source reads");
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project, None);
    let compiled = compile_project_incremental(&db, sync.project, "main", LtmOverlay::Off)
        .unwrap_or_else(|err| panic!("{source}\ndoes not compile: {err}"));
    let mut vm = Vm::new(compiled).expect("the VM builds");
    vm.run_to_end().expect("the model runs");
    let series = simlin_engine::test_common::collect_results(&vm.into_results());
    let mut values: Vec<(String, f64)> = series
        .iter()
        .filter_map(|(key, series)| {
            let element = key
                .strip_prefix(name)?
                .strip_prefix('[')?
                .strip_suffix(']')?;
            Some((element.to_string(), series[step]))
        })
        .collect();
    values.sort_by(|a, b| a.0.cmp(&b.0));
    values
}

/// Each row: the dimensions, the left-hand sides of `x` with the number each
/// gives, and the elements `x` has with the number each takes. An `:EXCEPT:`
/// equation defines the elements it does not except and says nothing of the
/// others, so the order of an excepting equation and one that defines what it
/// excepts does not matter.
type Row = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static [(&'static str, f64)],
);
const ROWS: &[Row] = &[
    // The excepted elements' own equation, before and after the exception.
    (
        "Year: y1, y2, y3 ~~|\nPart: y1, y2 ~~|\n",
        &[("[Part]", "10"), ("[Year] :EXCEPT: [Part]", "1")],
        &[("y1", 10.0), ("y2", 10.0), ("y3", 1.0)],
    ),
    (
        "Year: y1, y2, y3 ~~|\nPart: y1, y2 ~~|\n",
        &[("[Year] :EXCEPT: [Part]", "1"), ("[Part]", "10")],
        &[("y1", 10.0), ("y2", 10.0), ("y3", 1.0)],
    ),
    // One element excepted, defined by its own equation.
    (
        "Year: y1, y2, y3 ~~|\n",
        &[("[y2]", "10"), ("[Year] :EXCEPT: [y2]", "1")],
        &[("y1", 1.0), ("y2", 10.0), ("y3", 1.0)],
    ),
    // Several excepted.
    (
        "Year: y1, y2, y3 ~~|\n",
        &[
            ("[y1]", "10"),
            ("[Year] :EXCEPT: [y1], [y3]", "1"),
            ("[y3]", "30"),
        ],
        &[("y1", 10.0), ("y2", 1.0), ("y3", 30.0)],
    ),
    // An exception alone leaves the excepted element undefined.
    (
        "Year: y1, y2, y3 ~~|\nPart: y1, y2 ~~|\n",
        &[("[Year] :EXCEPT: [y3]", "1")],
        &[("y1", 1.0), ("y2", 1.0)],
    ),
    // Over two dimensions, the exception a pair, and one side of a pair.
    (
        "Year: y1, y2 ~~|\nSex: f, m ~~|\n",
        &[("[y1, m]", "10"), ("[Year, Sex] :EXCEPT: [y1, m]", "1")],
        &[("y1,f", 1.0), ("y1,m", 10.0), ("y2,f", 1.0), ("y2,m", 1.0)],
    ),
    (
        "Year: y1, y2 ~~|\nSex: f, m ~~|\n",
        &[("[Year, m]", "10"), ("[Year, Sex] :EXCEPT: [Year, m]", "1")],
        &[("y1,f", 1.0), ("y1,m", 10.0), ("y2,f", 1.0), ("y2,m", 10.0)],
    ),
    // Vensim's names are the same whatever their case, and with a space or an
    // underscore, so an element is the one the dimension declares however an
    // equation spells it.
    (
        "Year: first yr, Y2, y3 ~~|\n",
        &[
            ("[First_Yr]", "10"),
            ("[Year] :EXCEPT: [First_Yr], [y2]", "1"),
            ("[y2]", "20"),
        ],
        &[("first_yr", 10.0), ("y2", 20.0), ("y3", 1.0)],
    ),
    // Without an exception a later equation takes the elements it names.
    (
        "Year: first yr, Y2, y3 ~~|\nPart: First yr, y2 ~~|\n",
        &[("[Year]", "1"), ("[Part]", "10"), ("[y2]", "20")],
        &[("first_yr", 10.0), ("y2", 20.0), ("y3", 1.0)],
    ),
];

#[test]
fn each_equation_defines_the_elements_its_left_hand_side_does_less_those_it_excepts() {
    for (dims, equations, expected) in ROWS {
        let model = |right: &dyn Fn(&str) -> String| -> String {
            let equations: String = equations
                .iter()
                .map(|(left, number)| format!("x{left} = {} ~~|\n", right(number)))
                .collect();
            format!("{dims}{equations}{CONTROL}")
        };
        let expected: Vec<(String, f64)> =
            expected.iter().map(|(e, v)| (e.to_string(), *v)).collect();

        let auxiliary = model(&|number| number.to_string());
        assert_eq!(values(&auxiliary, "x", 0), expected, "{auxiliary}");
        let initial = model(&|number| format!("INTEG(0, {number})"));
        assert_eq!(values(&initial, "x", 0), expected, "{initial}");
        let rate = model(&|number| format!("INTEG({number}, 0)"));
        assert_eq!(values(&rate, "x", 1), expected, "{rate}");
    }
}
