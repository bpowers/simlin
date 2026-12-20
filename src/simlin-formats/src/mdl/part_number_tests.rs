// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A dimension's name read as a number, where the dimension is a part of
//! another. Vensim gives an element the number it has in the dimension that
//! owns it (`test/test-models/tests/conditional_subscripts/output.tab`) and
//! XMILE the one it has in the dimension named (1.0, section 3.7.1), so an
//! XMILE model saved as MDL is written with the numbers it computes.

use crate::mdl::{parse_mdl, project_to_mdl_with_warnings};
use simlin_base::datamodel::Project;
use simlin_engine::test_common::TestProject;

/// `Late` is the last two of `Age`; the rest of `x`, `y` and `z` are what a
/// person writes over it.
fn project(parent: Option<&str>) -> TestProject {
    let mut late = simlin_base::datamodel::Dimension::named(
        "Late".to_string(),
        vec!["c".to_string(), "d".to_string()],
    );
    late.parent = parent.map(str::to_string);
    TestProject::new("parts")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("Age", &["a", "b", "c", "d"])
        .with_dimension(late)
        .array_aux("size[Age]", "Age * 10")
        .array_aux("x[Late]", "Late")
        .array_aux("y[Late]", "size[Late - 1] + Late")
        .array_aux("z[Late]", "size[Late] * 2")
        .array_with_default_and_overrides("w[Late]", "Late * 5", vec![("d", "7")])
}

/// Every array's series, printed, so that a value that is no number is one.
fn printed(project: &Project) -> Vec<String> {
    let series = run(project).into_iter();
    series
        .map(|(name, values)| format!("{name} {values:?}"))
        .collect()
}

fn run(project: &Project) -> Vec<(String, Vec<f64>)> {
    let mut series: Vec<(String, Vec<f64>)> = TestProject::from_datamodel(project.clone())
        .simulate()
        .expect("the model runs")
        .into_iter()
        .filter(|(name, _)| name.contains('['))
        .collect();
    series.sort_by(|a, b| a.0.cmp(&b.0));
    series
}

#[test]
fn a_part_of_a_dimension_keeps_its_numbers_in_a_save() {
    // As XMILE has it, and as a file read from Vensim does.
    let firsts = |parent| -> Vec<f64> {
        let series = run(&project(parent).build_datamodel());
        let first = |name: &str| series.iter().find(|(n, _)| n == name).unwrap().1[0];
        ["x[c]", "x[d]", "w[c]", "w[d]"].map(first).to_vec()
    };
    assert_eq!(firsts(None), [1.0, 2.0, 5.0, 7.0]);
    assert_eq!(firsts(Some("Age")), [3.0, 4.0, 15.0, 7.0]);

    for parent in [Some("Age"), None] {
        let project = project(parent).build_datamodel();
        let (save, _) = project_to_mdl_with_warnings(&project).expect("the model writes");
        let back = parse_mdl(&save).expect("the save reads");
        assert_eq!(printed(&back), printed(&project), "{parent:?}:\n{save}");
    }
}

#[test]
fn a_save_says_which_equations_it_writes_out_for_their_numbers() {
    let told = |parent| -> Vec<String> {
        let project = project(parent).build_datamodel();
        let (_, warnings) = project_to_mdl_with_warnings(&project).expect("the model writes");
        warnings.into_iter().map(|w| w.message).collect()
    };
    let numbered = |name: &str| {
        format!(
            "'{name}' reads the numbers of the elements of 'Late', which Vensim counts along \
             'Age', so its equation is written once per element, and the file opens with an \
             equation for each element"
        )
    };
    let told_of_xmile = told(None);
    for name in ["x", "w"] {
        assert!(told_of_xmile.contains(&numbered(name)), "{told_of_xmile:?}");
    }
    assert!(!told_of_xmile.iter().any(|m| m.contains("'z'")));
    // A model that numbers the part as Vensim does is written as it is, but
    // for the subscript that Vensim cannot compute.
    let told_of_vensims = told(Some("Age"));
    assert_eq!(told_of_vensims.len(), 1, "{told_of_vensims:?}");
    assert!(told_of_vensims[0].contains("'y' computes a subscript"));
}
