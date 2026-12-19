// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What an edit by field stores, saved.

use simlin_base::common::ErrorCode;
use simlin_base::datamodel::{self, Equation};
use simlin_base::project_patch::{ModelOperation, ModelPatch, ProjectPatch};
use simlin_edit::apply_patch;
use simlin_engine::test_common::TestProject;
use simlin_save_check::{SaveFormat, check_save};

fn ages() -> TestProject {
    TestProject::new("fields")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("Age", &["Young", "Adult", "Old"])
        .named_dimension("Region", &["North", "South"])
        .array_with_ranges(
            "c[Age]",
            vec![("Young", "10"), ("Adult", "20"), ("Old", "30")],
        )
        .aux("inflow", "5", None)
}

fn edit(project: &datamodel::Project, op: ModelOperation) -> Result<datamodel::Project, ErrorCode> {
    let mut edited = project.clone();
    apply_patch(
        &mut edited,
        ProjectPatch {
            project_ops: vec![],
            models: vec![ModelPatch {
                name: "main".to_string(),
                ops: vec![op],
            }],
        },
    )
    .map(|()| edited)
    .map_err(|e| e.code)
}

fn equation(project: &datamodel::Project, ident: &str) -> Equation {
    project.models[0]
        .get_variable(ident)
        .unwrap()
        .get_equation()
        .unwrap()
        .clone()
}

fn strings(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

fn set_element(ident: &str, element: &[&str], text: Option<&str>) -> ModelOperation {
    ModelOperation::SetElementEquation {
        ident: ident.to_string(),
        element: strings(element),
        equation: text.map(str::to_string),
    }
}

/// An element given an empty equation has none of its own: it follows the
/// equation every element follows, and an MDL save keeps that.
#[test]
fn an_empty_element_equation_is_none() {
    let base = ages().array_aux("d[Age]", "c * 2").build_datamodel();
    for text in ["", "  "] {
        let edited = edit(&base, set_element("d", &["old"], Some(text))).unwrap();
        assert_eq!(equation(&edited, "d"), equation(&base, "d"), "{text:?}");
        assert!(check_save(&edited, SaveFormat::Mdl).unwrap().is_empty());
    }
}

/// What the field edits store -- one equation for every element, elements
/// with equations and lookups of their own, elements of two dimensions -- is
/// kept by a save in every format Simlin writes and reads back: the save
/// check reads each save back and finds the same definitions and, run, the
/// same results. (An equation for every element that no element follows is
/// the one thing an MDL save does not keep: `:EXCEPT:` cannot except every
/// element.)
#[test]
fn what_the_field_edits_store_round_trips_through_every_format() {
    let mut project = ages()
        .with_sim_time(0.0, 2.0, 1.0)
        .array_aux("d[Age]", "c * 2")
        .array_aux("p[Region, Age]", "c + 1")
        .build_datamodel();
    for op in [
        set_element("d", &["Old"], Some("inflow")),
        set_element("p", &["North", "Young"], Some("c[Adult] / 4")),
        set_element("p", &["South", "Adult"], Some("0")),
        ModelOperation::SetLookup {
            ident: "d".to_string(),
            element: Some(strings(&["Adult"])),
            lookup: Some(datamodel::GraphicalFunction {
                kind: datamodel::GraphicalFunctionKind::Continuous,
                x_points: Some(vec![0.0, 100.0]),
                y_points: vec![0.0, 1.0],
                x_scale: datamodel::GraphicalFunctionScale {
                    min: 0.0,
                    max: 100.0,
                },
                y_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
            }),
        },
    ] {
        project = edit(&project, op).unwrap();
    }
    assert!(matches!(
        equation(&project, "d"),
        Equation::Arrayed(_, _, Some(_), true)
    ));
    for format in [
        SaveFormat::Xmile,
        SaveFormat::Json,
        SaveFormat::Mdl,
        SaveFormat::Protobuf,
    ] {
        let changes = check_save(&project, format).expect("the save reads back");
        assert!(
            changes.is_empty(),
            "a {} save keeps the model: {:?}",
            format.name(),
            changes.iter().map(|c| c.reason.clone()).collect::<Vec<_>>()
        );
    }
}

/// A variable Vensim reads from a file (`GET DIRECT CONSTANTS`) is saved as
/// that reference, in place of the numbers read. Given an equation, whole or
/// for one element, or a lookup, it is what it was given and no longer what
/// the file says; an edit of anything else leaves it the file's.
#[test]
fn an_equation_given_for_a_variable_read_from_a_file_is_what_a_save_holds() {
    let dir = "../../test/sdeverywhere/models/directconst";
    let provider = simlin_formats::FilesystemDataProvider::new(dir);
    let open = |contents: &str| {
        simlin_formats::open_vensim_with_data(contents, Some(&provider)).expect("the file opens")
    };
    let project = open(&std::fs::read_to_string(format!("{dir}/directconst.mdl")).unwrap());
    let saved = |op: ModelOperation| -> (String, datamodel::Project) {
        let edited = edit(&project, op).expect("the edit lands");
        let text = simlin_formats::to_mdl(&edited).expect("the project saves");
        let reopened = open(&text);
        (text, reopened)
    };
    let references = |text: &str| text.matches("GET DIRECT").count();
    let before = references(&simlin_formats::to_mdl(&project).unwrap());

    let set = |ident: &str, equation: &str| ModelOperation::SetEquation {
        ident: ident.to_string(),
        equation: equation.to_string(),
    };
    let (text, reopened) = saved(set("a", "1234"));
    assert_eq!(
        equation(&reopened, "a"),
        Equation::Scalar("1234".to_string())
    );
    assert_eq!(references(&text), before - 1);

    let (_, reopened) = saved(set_element("b", &["B2"], Some("1234")));
    let Equation::Arrayed(_, elements, _, _) = equation(&reopened, "b") else {
        panic!("b keeps an equation for each element");
    };
    let Equation::Arrayed(_, were, _, _) = equation(&project, "b") else {
        unreachable!("b reads one number for each element");
    };
    let texts = |elements: &[(String, String, _, _)]| -> Vec<String> {
        elements.iter().map(|element| element.1.clone()).collect()
    };
    assert_eq!(
        texts(&elements),
        [&texts(&were)[0], "1234", &texts(&were)[2]]
    );

    let (text, _) = saved(ModelOperation::SetUnits {
        ident: "a".to_string(),
        units: Some("widget".to_string()),
    });
    assert_eq!(references(&text), before);
    let (text, _) = saved(set(
        "a",
        &match equation(&project, "a") {
            Equation::Scalar(text) => text,
            other => panic!("a is a scalar: {other:?}"),
        },
    ));
    assert_eq!(
        references(&text),
        before,
        "the equation it has changes nothing"
    );
}
