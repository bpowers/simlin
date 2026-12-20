// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A save that would not open again is refused, by the function every host's
//! save goes through (`project_to_mdl_with_warnings`).

use crate::mdl::{parse_mdl, project_to_mdl_with_warnings};
use simlin_base::datamodel::Project;
use simlin_engine::test_common::TestProject;

fn project(equation: &str) -> Project {
    TestProject::new("saved")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("Region", &["north", "south", "west"])
        .named_dimension("Tail", &["south", "west"])
        .array_aux("demand[Region]", "Region * 10")
        .aux("scalar", "3", None)
        .aux("total", equation, None)
        .build_datamodel()
}

#[test]
fn a_save_that_would_not_open_again_is_refused_by_its_equation() {
    for (equation, named) in [
        ("SUM(demand[1:2])", "'total = SUM(demand[1:2])'"),
        ("SUM(gone[*, 1])", "'total = SUM(gone[*, 1])'"),
        ("???", "'total = ???'"),
        ("1 +", "'total = 1 +'"),
        // Vensim has no transpose.
        (
            "SUM((demand + demand)')",
            "'total = SUM((demand + demand)')'",
        ),
    ] {
        let refused = project_to_mdl_with_warnings(&project(equation));
        let why = refused.expect_err("the save is refused").to_string();
        assert!(why.contains("the model is not saved"), "{why}");
        assert!(why.contains(named), "{why}");
    }
}

/// The units of a variable are read with its equation.
#[test]
fn a_save_whose_units_would_not_open_again_is_refused() {
    let mut project = project("7");
    let total = project.models[0].get_variable_mut("total").unwrap();
    total.set_units("2");
    let refused = project_to_mdl_with_warnings(&project);
    let why = refused.expect_err("the save is refused").to_string();
    assert!(why.contains("'total = 7 ~ 2'"), "{why}");
}

/// What the file refers to outside itself is not there to read, and that
/// refuses nothing.
#[test]
fn a_save_that_refers_to_a_data_file_is_not_refused() {
    let equation = "{GET DIRECT CONSTANTS('data.csv', ',', 'B2')}";
    let (save, _) = project_to_mdl_with_warnings(&project(equation)).expect("it saves");
    assert!(save.contains("GET DIRECT CONSTANTS"), "{save}");
    assert!(parse_mdl(&save).is_err(), "it needs its data to open");
}

#[test]
fn an_equation_of_a_variable_that_is_gone_or_of_a_run_of_elements_is_saved() {
    let rows = [
        // The variable was deleted; what read all of it still names it.
        ("SUM(gone[*])", "total = SUM(gone)"),
        ("SUM(gone[*, *])", "total = SUM(gone)"),
        ("SUM(scalar[*])", "total = SUM(scalar)"),
        // A run of elements by number or by name, where a dimension is the run.
        ("SUM(demand[2:3])", "total = SUM(demand[Tail!])"),
        ("SUM(demand[south:west])", "total = SUM(demand[Tail!])"),
        ("SUM(demand[1:3])", "total = SUM(demand[Region!])"),
    ];
    for (equation, written) in rows {
        let project = project(equation);
        let (save, warnings) = project_to_mdl_with_warnings(&project).expect("it saves");
        assert!(
            save.replace("\r\n", "\n")
                .contains(&format!("\n{written}\n")),
            "{save}"
        );
        let back = parse_mdl(&save).expect("it opens");
        let run = |project: &Project| TestProject::from_datamodel(project.clone()).simulate();
        match (run(&project), run(&back)) {
            (Ok(was), Ok(is)) => assert_eq!(was["total"], is["total"]),
            // A model that reads all of what is no array did not run, and the
            // save says which name it could not subscript.
            (Err(_), _) => assert!(warnings.iter().any(|w| w.message.contains("'total'"))),
            (Ok(_), Err(is)) => panic!("{equation}: ran, and then {is}"),
        }
    }
}
