// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! End-to-end test for `edit_model` against a filesystem-backed
//! `ProjectAccess` impl.  These tests exercise the validation gate
//! (post-edit diagnostics surface as `AccessError::Validation`) and the
//! saves into XMILE and Vensim files (which change only where they are edited,
//! what became of them otherwise surfaced as warnings).

use std::path::Path;

use simlin_base::datamodel;
use simlin_mcp_core::access::ProjectAccess;
use simlin_mcp_core::errors::AccessError;
use simlin_mcp_core::test_support::{TestFileSystemAccess, chain_scc_project_json};
use simlin_mcp_core::tools::edit_model::{
    EditModelInput, EditOperation, RemoveVariableInput, RenameVariableInput, SetLoopNameInput,
    UpsertAuxiliaryInput, UpsertFlowInput, UpsertStockInput, edit_model,
};
use simlin_mcp_core::types::SourceFormat;

fn broken_project_json() -> serde_json::Value {
    serde_json::json!({
        "name": "broken",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1",
            "saveStep": 1.0,
            "method": "euler",
            "timeUnits": ""
        },
        "models": [{
            "name": "main",
            "auxiliaries": [
                {"uid": 1, "name": "bad", "equation": "undefined_var + 1"}
            ]
        }]
    })
}

fn project_named(model_name: &str) -> serde_json::Value {
    serde_json::json!({
        "name": "test",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1",
            "saveStep": 1.0,
            "method": "euler",
            "timeUnits": ""
        },
        "models": [{ "name": model_name }]
    })
}

fn minimal_project_json() -> serde_json::Value {
    serde_json::json!({
        "name": "test",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 100.0,
            "dt": "1",
            "saveStep": 1.0,
            "method": "euler",
            "timeUnits": ""
        },
        "models": [{ "name": "main" }]
    })
}

fn write_model(dir: &Path, filename: &str, content: &serde_json::Value) -> std::path::PathBuf {
    let path = dir.join(filename);
    std::fs::write(&path, serde_json::to_string_pretty(content).unwrap()).unwrap();
    path
}

#[tokio::test]
async fn upsert_stock_writes_back_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "model.sd.json", &minimal_project_json());

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertStock(UpsertStockInput {
            name: "population".into(),
            initial_equation: "1000".into(),
            units: None,
            documentation: None,
            inflows: None,
            outflows: None,
            arrayed_equation: None,
        })]),
    };

    let output = edit_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(!output.dry_run);

    // The file on disk must reflect the new stock.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let stocks = saved["models"][0]["stocks"].as_array().unwrap();
    assert!(
        stocks.iter().any(|s| s["name"] == "population"),
        "saved file must contain the new stock: {stocks:?}"
    );
}

/// `EditModel` says as `ReadModel` does whether the loops it gives are all of
/// them, so a client that edits a model in a loop is not left guessing.
#[tokio::test]
async fn edit_says_whether_its_loops_are_all_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "model.sd.json", &minimal_project_json());

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![
            EditOperation::UpsertStock(UpsertStockInput {
                name: "population".into(),
                initial_equation: "100".into(),
                units: None,
                documentation: None,
                inflows: Some(vec!["births".into()]),
                outflows: None,
                arrayed_equation: None,
            }),
            EditOperation::UpsertFlow(UpsertFlowInput {
                name: "births".into(),
                equation: "population * 0.1".into(),
                units: None,
                documentation: None,
                graphical_function: None,
                arrayed_equation: None,
            }),
        ]),
    };

    let output = edit_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(
        !output.loops.loop_dominance.is_empty(),
        "the edited model has a reinforcing loop"
    );
    assert!(output.loops.complete, "a two-variable loop is all there is");
    assert_eq!(output.loops.total_loops, Some(1));

    let value = serde_json::to_value(&output).unwrap();
    assert_eq!(
        (&value["complete"], &value["totalLoops"]),
        (&serde_json::json!(true), &serde_json::json!(1))
    );
}

#[tokio::test]
async fn edit_with_compilation_error_surfaces_validation_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "broken.sd.json", &minimal_project_json());
    let original_contents = std::fs::read_to_string(&path).unwrap();

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "bad".into(),
            equation: "missing_dependency + 1".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let result = edit_model(&TestFileSystemAccess, input).await;
    match result {
        Err(AccessError::Validation { errors }) => {
            assert!(!errors.is_empty(), "validation must include error details");
            assert!(errors.iter().any(|e| !e.code.is_empty()));
        }
        Err(other) => panic!("expected AccessError::Validation, got: {other:?}"),
        Ok(_) => panic!("expected AccessError::Validation, got Ok"),
    }

    // The file on disk must be unchanged.
    let after_contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        original_contents, after_contents,
        "file must not be modified when edit introduces compilation errors"
    );
}

const TEACUP_MDL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test/test-models/samples/teacup/teacup.mdl"
);

fn copy_teacup_mdl(dir: &Path) -> std::path::PathBuf {
    let dest = dir.join("teacup.mdl");
    std::fs::copy(TEACUP_MDL, &dest).expect("copy teacup.mdl fixture");
    dest
}

fn variable_names(project: &datamodel::Project) -> Vec<String> {
    let mut names: Vec<String> = project.models[0]
        .variables
        .iter()
        .map(|v| v.get_ident().to_string())
        .collect();
    names.sort();
    names
}

fn view_element_names(project: &datamodel::Project) -> Vec<String> {
    let mut names: Vec<String> = project.models[0]
        .views
        .iter()
        .flat_map(|v| match v {
            datamodel::View::StockFlow(sf) => sf.elements.iter(),
        })
        .filter_map(|e| match e {
            datamodel::ViewElement::Aux(a) => Some(a.name.clone()),
            datamodel::ViewElement::Stock(st) => Some(st.name.clone()),
            datamodel::ViewElement::Flow(f) => Some(f.name.clone()),
            _ => None,
        })
        .collect();
    names.sort();
    names
}

fn upsert_aux(name: &str, equation: &str) -> EditOperation {
    EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
        name: name.into(),
        equation: equation.into(),
        units: None,
        documentation: None,
        graphical_function: None,
        arrayed_equation: None,
    })
}

/// A `.mdl` is a first-class read/write format: an edit is saved in the file
/// as Vensim text (no sidecar, no rejection) with the sketch
/// carried through, and reopening it yields the original variables plus the
/// new one, with the diagram elements -- including one for the new
/// variable -- intact.  This is the MCP counterpart of pysimlin's
/// `test_ac1_2_mdl_edit_rewrites_file_in_mdl_with_sketch`.
#[tokio::test]
async fn mdl_edit_is_saved_in_the_file_and_reopens_with_views_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_teacup_mdl(dir.path());

    let before = TestFileSystemAccess.open(&path).await.expect("open mdl");
    assert_eq!(before.source_format, SourceFormat::Mdl);
    let vars_before = variable_names(&before.project);
    let elements_before = view_element_names(&before.project);
    assert!(
        !elements_before.is_empty(),
        "fixture must carry a sketch, or this test cannot see it survive"
    );

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![upsert_aux("new aux", "room_temperature * 2")]),
    };
    let output = edit_model(&TestFileSystemAccess, input)
        .await
        .expect("edit mdl");
    assert!(!output.dry_run);
    assert!(
        !output
            .warnings
            .iter()
            .any(|w| w.message.starts_with("MDL export:")),
        "a Vensim-expressible edit must not report export lossiness: {:?}",
        output.warnings
    );

    // The bytes on disk are Vensim text, not JSON or XMILE: display names
    // and the sketch banner both appear.
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("{UTF-8}"),
        "file must be MDL text: {text:.60}"
    );
    assert!(
        text.lines().any(|l| l.trim_start().starts_with("new aux")),
        "new variable must be written under its Vensim display name"
    );
    assert!(
        text.contains("Sketch information"),
        "sketch must be preserved"
    );

    let after = TestFileSystemAccess.open(&path).await.expect("reopen mdl");
    assert_eq!(after.source_format, SourceFormat::Mdl);
    let mut expected_vars = vars_before.clone();
    expected_vars.push("new_aux".to_string());
    expected_vars.sort();
    assert_eq!(variable_names(&after.project), expected_vars);

    let elements_after = view_element_names(&after.project);
    for name in &elements_before {
        assert!(
            elements_after.contains(name),
            "view element '{name}' must survive the edit; got {elements_after:?}"
        );
    }
    assert!(
        elements_after
            .iter()
            .any(|n| n == "new_aux" || n == "new aux"),
        "the new variable must get a sketch element: {elements_after:?}"
    );
}

/// The MDL writer's lossiness channel reaches the tool result: an edit that
/// introduces a construct Vensim cannot express (a discrete graphical
/// function, emitted continuous) still saves, and the result's `warnings`
/// names the degradation with the `MDL export:` prefix so the agent can
/// tell it apart from a model diagnostic.
#[tokio::test]
async fn mdl_edit_surfaces_export_lossiness_as_warnings_and_still_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_teacup_mdl(dir.path());

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "stepped".into(),
            equation: "teacup_temperature".into(),
            units: None,
            documentation: None,
            graphical_function: Some(simlin_formats::json::GraphicalFunction {
                points: vec![[0.0, 0.0], [100.0, 1.0], [200.0, 2.0]],
                y_points: vec![],
                kind: "discrete".into(),
                x_scale: None,
                y_scale: None,
            }),
            arrayed_equation: None,
        })]),
    };
    let output = edit_model(&TestFileSystemAccess, input)
        .await
        .expect("edit mdl");

    let export_warnings: Vec<_> = output
        .warnings
        .iter()
        .filter(|w| w.message.starts_with("MDL export:"))
        .collect();
    assert!(
        export_warnings
            .iter()
            .any(|w| w.message.contains("stepped") && w.message.contains("discrete")),
        "the discrete-GF degradation must be reported against its variable: {:?}",
        output.warnings
    );
    for w in &export_warnings {
        assert_eq!(w.code, "generic");
        assert_eq!(w.kind, "model");
        assert!(w.model_name.is_some(), "export warnings are model-scoped");
    }

    // The write went through despite the warning, and the file reparses.
    let after = TestFileSystemAccess.open(&path).await.expect("reopen mdl");
    assert!(variable_names(&after.project).contains(&"stepped".to_string()));
}

/// `SetLoopName` on a `.mdl` is the loudest kind of lossiness: the write
/// succeeds, nothing in the file changes for the loop, and without the
/// warning the agent would believe the name stuck. The MDL writer reports
/// the dropped loop metadata and it reaches the tool result.
#[tokio::test]
async fn mdl_set_loop_name_warns_that_the_name_was_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_teacup_mdl(dir.path());

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::SetLoopName(SetLoopNameInput {
            variables: vec!["Teacup Temperature".into(), "Heat Loss to Room".into()],
            name: "Cooling".into(),
            description: Some("balancing cooling loop".into()),
        })]),
    };
    let output = edit_model(&TestFileSystemAccess, input)
        .await
        .expect("edit mdl");
    assert!(
        output.warnings.iter().any(|w| {
            w.message.starts_with("MDL export:") && w.message.contains("loop name 'Cooling'")
        }),
        "the dropped loop name must be reported: {:?}",
        output.warnings
    );

    let after = TestFileSystemAccess.open(&path).await.expect("reopen mdl");
    assert!(
        after.project.models[0].loop_metadata.is_empty(),
        "the reopened .mdl carries no loop metadata -- which is exactly why the warning exists"
    );
}

/// Removing the binding aux of a multi-output macro invocation leaves a cluster
/// the MDL writer cannot reconstruct, which is one of its hard errors. The edit
/// comes back as a `Validation` error carrying the writer's verdict (`MDL
/// export:` prefix), on a dry run as on a real one, and the file is
/// byte-identical.
#[tokio::test]
async fn an_edit_an_mdl_file_cannot_hold_is_rejected_before_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("macro.mdl");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/test-models/tests/macro_multi_output/test_macro_multi_output.mdl"
        ),
        &path,
    )
    .expect("copy fixture");
    let original = std::fs::read(&path).unwrap();

    for dry_run in [true, false] {
        let input = EditModelInput {
            project_path: path.to_str().unwrap().to_string(),
            model_name: None,
            dry_run: Some(dry_run),
            sim_specs: None,
            operations: Some(vec![EditOperation::RemoveVariable(RemoveVariableInput {
                name: "total".into(),
            })]),
        };
        match edit_model(&TestFileSystemAccess, input).await {
            Err(AccessError::Validation { errors }) => {
                assert!(
                    errors
                        .iter()
                        .any(|e| e.message.starts_with("MDL export:") && e.code == "generic"),
                    "the writer's verdict must be the validation error: {errors:?}"
                );
            }
            Err(other) => panic!("expected Validation, got {other:?}"),
            Ok(_) => panic!("an unrepresentable .mdl edit must be rejected"),
        }
    }
    assert_eq!(
        std::fs::read(&path).unwrap(),
        original,
        "the rejected edit must not touch the file"
    );
}

/// A dry run on a `.mdl` previews without writing, and still reports the
/// export warnings a real save would produce, so an agent can see the
/// lossiness before committing to it.
#[tokio::test]
async fn mdl_dry_run_leaves_the_file_alone_and_previews_export_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_teacup_mdl(dir.path());
    let original = std::fs::read(&path).unwrap();

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: Some(true),
        sim_specs: None,
        operations: Some(vec![EditOperation::SetLoopName(SetLoopNameInput {
            variables: vec!["Teacup Temperature".into(), "Heat Loss to Room".into()],
            name: "Cooling".into(),
            description: None,
        })]),
    };
    let output = edit_model(&TestFileSystemAccess, input)
        .await
        .expect("dry run");
    assert!(output.dry_run);
    assert!(
        output.warnings.iter().any(|w| {
            w.message.starts_with("MDL export:") && w.message.contains("loop name 'Cooling'")
        }),
        "dry run must preview the export warnings: {:?}",
        output.warnings
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        original,
        "dry run must not touch the .mdl"
    );
}

#[tokio::test]
async fn dry_run_does_not_write_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "model.sd.json", &minimal_project_json());
    let original_contents = std::fs::read_to_string(&path).unwrap();

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: Some(true),
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertFlow(UpsertFlowInput {
            name: "births".into(),
            equation: "0".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let output = edit_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(output.dry_run);

    let after_contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        original_contents, after_contents,
        "dry_run must not modify the file on disk"
    );
}

#[tokio::test]
async fn error_gate_allows_edit_on_already_broken_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "broken.sd.json", &broken_project_json());

    // The model already has `bad = undefined_var + 1`. Adding another
    // valid aux (the equation is "1" which has no dependencies) must
    // succeed because no NEW (code, variable_name) pair is introduced —
    // the pre-existing error on `bad` was already there.
    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "good".into(),
            equation: "1".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let result = edit_model(&TestFileSystemAccess, input).await;
    if let Err(ref e) = result {
        panic!("edit on already-broken model that adds no new errors must succeed; got: {e:?}");
    }
}

#[tokio::test]
async fn error_gate_rejects_edit_that_swaps_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "broken.sd.json", &broken_project_json());

    // Replace `bad = undefined_var + 1` with `bad = other_missing + 1`.
    // The old error key was (code, "bad") for `undefined_var`; after the
    // edit the error key is still (code, "bad") but for `other_missing`.
    // Depending on whether the error code is the same, this may or may not
    // be rejected — but *adding* `another_bad = also_missing` on top of
    // the existing error on `bad` introduces a new (code, "another_bad")
    // key and must be rejected.
    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "another_bad".into(),
            equation: "also_missing + 2".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let result = edit_model(&TestFileSystemAccess, input).await;
    match result {
        Err(AccessError::Validation { errors }) => {
            assert!(
                !errors.is_empty(),
                "rejection due to new error must include error details"
            );
        }
        Err(other) => panic!("expected AccessError::Validation, got: {other:?}"),
        Ok(_) => panic!("edit introducing new error on broken model must be rejected"),
    }
}

#[tokio::test]
async fn error_gate_rejects_edit_that_adds_new_error_on_broken_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "broken.sd.json", &broken_project_json());
    let original_contents = std::fs::read_to_string(&path).unwrap();

    // The model already has an error on "bad". Adding a new aux with a
    // broken equation adds a NEW (code, variable_name) pair and must be
    // rejected.
    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "new_bad".into(),
            equation: "yet_another_missing + 1".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let result = edit_model(&TestFileSystemAccess, input).await;
    assert!(
        result.is_err(),
        "edit introducing new error must be rejected"
    );

    let after_contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        original_contents, after_contents,
        "rejected edit must not modify file on disk"
    );
}

#[tokio::test]
async fn edit_model_defaults_to_first_model_when_no_main() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "custom.sd.json", &project_named("mymodel"));

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "x".into(),
            equation: "1".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let output = edit_model(&TestFileSystemAccess, input).await.unwrap();

    // The output model should be "mymodel" (first model), not "main".
    assert_eq!(
        output.project_path,
        path.to_str().unwrap(),
        "project_path in output must match input path"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let auxes = saved["models"][0]["auxiliaries"].as_array().unwrap();
    assert!(
        auxes.iter().any(|a| a["name"] == "x"),
        "edit must have applied to the first model ('mymodel'): {auxes:?}"
    );
}

fn edit_input(path: &Path, operations: Vec<EditOperation>) -> EditModelInput {
    EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(operations),
    }
}

/// `(uid, x, y)` of the aux element whose name is `name` canonically on the
/// saved diagram (the layout stores a display spelling).
fn aux_element(project: &datamodel::Project, name: &str) -> Option<(i32, f64, f64)> {
    project.models[0].views.iter().find_map(|v| match v {
        datamodel::View::StockFlow(sf) => sf.elements.iter().find_map(|e| match e {
            datamodel::ViewElement::Aux(a) if simlin_base::canonicalize(&a.name) == name => {
                Some((a.uid, a.x, a.y))
            }
            _ => None,
        }),
    })
}

/// The link from the element with uid `from` into the flow named `to`.
fn link_uid_into(project: &datamodel::Project, from: i32, to: &str) -> Option<i32> {
    let datamodel::View::StockFlow(sf) = &project.models[0].views[0];
    let to_uid = sf.elements.iter().find_map(|e| match e {
        datamodel::ViewElement::Flow(f) if simlin_base::canonicalize(&f.name) == to => Some(f.uid),
        _ => None,
    })?;
    sf.elements.iter().find_map(|e| match e {
        datamodel::ViewElement::Link(l) if l.from_uid == from && l.to_uid == to_uid => Some(l.uid),
        _ => None,
    })
}

/// `renameVariable` renames a variable the way the engine does: every
/// equation that reads it is rewritten, and the diagram keeps the variable's
/// element -- its uid, where it was drawn, and the link from it -- rather than
/// deleting the element and drawing a new one somewhere else, which is what
/// spelling a rename as a remove and an upsert does.
#[tokio::test]
async fn rename_variable_rewrites_readers_and_keeps_the_diagram() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "model.sd.json", &minimal_project_json());

    edit_model(
        &TestFileSystemAccess,
        edit_input(
            &path,
            vec![
                EditOperation::UpsertStock(UpsertStockInput {
                    name: "population".into(),
                    initial_equation: "100".into(),
                    units: None,
                    documentation: None,
                    inflows: Some(vec!["births".into()]),
                    outflows: None,
                    arrayed_equation: None,
                }),
                EditOperation::UpsertFlow(UpsertFlowInput {
                    name: "births".into(),
                    equation: "population * birth_rate".into(),
                    units: None,
                    documentation: None,
                    graphical_function: None,
                    arrayed_equation: None,
                }),
                upsert_aux("birth_rate", "0.03"),
            ],
        ),
    )
    .await
    .expect("build the model");
    let before = TestFileSystemAccess.open(&path).await.expect("open");
    let (uid, x, y) = aux_element(&before.project, "birth_rate").expect("birth_rate is drawn");
    let link = link_uid_into(&before.project, uid, "births").expect("birth_rate -> births drawn");

    edit_model(
        &TestFileSystemAccess,
        edit_input(
            &path,
            vec![EditOperation::RenameVariable(RenameVariableInput {
                from: "birth_rate".into(),
                to: "fertility".into(),
            })],
        ),
    )
    .await
    .expect("rename");

    let after = TestFileSystemAccess.open(&path).await.expect("reopen");
    assert_eq!(
        variable_names(&after.project),
        vec!["births", "fertility", "population"]
    );
    let births = after.project.models[0]
        .get_variable("births")
        .expect("births");
    assert_eq!(
        births.get_equation(),
        Some(&datamodel::Equation::Scalar(
            "population * fertility".into()
        )),
        "the reader's equation follows the rename"
    );
    assert_eq!(
        aux_element(&after.project, "fertility"),
        Some((uid, x, y)),
        "the renamed variable keeps its element and where it was drawn"
    );
    assert_eq!(
        link_uid_into(&after.project, uid, "births"),
        Some(link),
        "the link from it survives"
    );
}

/// The diagram sync redraws a model's first view; any other view the project
/// carries is the author's and survives an edit exactly as it was saved.
#[tokio::test]
async fn an_edit_keeps_every_view_but_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "model.sd.json", &minimal_project_json());
    edit_model(
        &TestFileSystemAccess,
        edit_input(&path, vec![upsert_aux("birth_rate", "0.03")]),
    )
    .await
    .expect("build the model");

    let opened = TestFileSystemAccess.open(&path).await.expect("open");
    let mut project = opened.project;
    let datamodel::View::StockFlow(first) = project.models[0].views[0].clone();
    let overview = datamodel::StockFlow { zoom: 0.5, ..first };
    project.models[0]
        .views
        .push(datamodel::View::StockFlow(overview));
    TestFileSystemAccess
        .save(&path, &project, opened.source_format, None)
        .await
        .expect("save the second view");
    let before = TestFileSystemAccess.open(&path).await.expect("reopen");
    assert_eq!(
        before.project.models[0].views.len(),
        2,
        "the file holds both views"
    );

    edit_model(
        &TestFileSystemAccess,
        edit_input(&path, vec![upsert_aux("death_rate", "0.01")]),
    )
    .await
    .expect("edit");

    let after = TestFileSystemAccess.open(&path).await.expect("reopen");
    assert_eq!(after.project.models[0].views.len(), 2, "no view is dropped");
    assert!(
        aux_element(&after.project, "death_rate").is_some(),
        "the first view is synced"
    );
    assert!(
        after.project.models[0].views[1] == before.project.models[0].views[1],
        "the second view comes back as it was saved"
    );
}

#[tokio::test]
async fn upsert_stock_is_full_replacement() {
    let dir = tempfile::tempdir().unwrap();
    // Build a project that already has "births" as a flow so the first
    // upsert can reference it in inflows without introducing an error.
    let project = serde_json::json!({
        "name": "test",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1",
            "saveStep": 1.0,
            "method": "euler",
            "timeUnits": ""
        },
        "models": [{
            "name": "main",
            "flows": [{"uid": 2, "name": "births", "equation": "0"}]
        }]
    });
    let path = write_model(dir.path(), "model.sd.json", &project);

    // First upsert: create a stock with explicit inflows and documentation.
    let input1 = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertStock(UpsertStockInput {
            name: "pop".into(),
            initial_equation: "100".into(),
            units: Some("people".into()),
            documentation: Some("original doc".into()),
            inflows: Some(vec!["births".into()]),
            outflows: None,
            arrayed_equation: None,
        })]),
    };
    edit_model(&TestFileSystemAccess, input1).await.unwrap();

    // Second upsert with the same name but different fields — must fully
    // replace, not merge.  The new upsert omits inflows (defaults to empty)
    // and changes the equation, so the inflows list must be cleared.
    let input2 = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: None,
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertStock(UpsertStockInput {
            name: "pop".into(),
            initial_equation: "200".into(),
            units: None,
            documentation: None,
            inflows: None,
            outflows: None,
            arrayed_equation: None,
        })]),
    };
    edit_model(&TestFileSystemAccess, input2).await.unwrap();

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let stocks = saved["models"][0]["stocks"].as_array().unwrap();
    let pop = stocks.iter().find(|s| s["name"] == "pop").unwrap();

    // Equation must be replaced.
    assert_eq!(
        pop["initialEquation"].as_str().unwrap_or(""),
        "200",
        "second upsert must replace initial equation: {pop}"
    );
    // Inflows must be empty after the second upsert because it omitted
    // them — upsert replaces the full variable definition.
    let inflows = pop["inflows"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        inflows, 0,
        "second upsert with no inflows must clear the inflows list: {pop}"
    );
}

/// An edit's answer has the loops of the model as the edit leaves it, a loop
/// through many variables among them.
#[tokio::test]
async fn edit_model_reports_a_loop_through_many_variables() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_model(dir.path(), "chain_scc.sd.json", &chain_scc_project_json(51));

    let input = EditModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
        dry_run: Some(true),
        sim_specs: None,
        operations: Some(vec![EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
            name: "unrelated".into(),
            equation: "1".into(),
            units: None,
            documentation: None,
            graphical_function: None,
            arrayed_equation: None,
        })]),
    };

    let output = edit_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    let longest = output
        .loops
        .loop_dominance
        .iter()
        .map(|l| l.variables.len())
        .max();
    assert!(longest >= Some(51), "{longest:?}");
}

/// Runs an edit of a file, given as an agent gives it, and returns what is said of
/// the file and the lines it lost and gained.
async fn edit_file(
    path: &Path,
    dry_run: bool,
    operation: serde_json::Value,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let before = std::fs::read_to_string(path).unwrap();
    let input = serde_json::json!({
        "projectPath": path,
        "dryRun": dry_run,
        "operations": [operation],
    });
    let input = serde_json::from_value(input).unwrap();
    let answer = edit_model(&TestFileSystemAccess, input).await.unwrap();
    let said = answer.warnings.into_iter().map(|w| w.message);
    let said = said.filter(|m| m.contains(" export: ") || m.starts_with("import:"));
    let after = std::fs::read_to_string(path).unwrap();
    let beyond = |a: &str, b: &str| {
        let others: std::collections::HashSet<&str> = b.lines().collect();
        let new = a.lines().filter(|line| !others.contains(line));
        new.map(|line| line.trim().to_string()).collect()
    };
    (
        said.collect(),
        beyond(&before, &after),
        beyond(&after, &before),
    )
}

/// An agent's edit of a Stella file with a page of controls changes what it edits,
/// and the agent is told of nothing but what it should look at: a graph of a
/// variable which is gone.
#[tokio::test]
async fn an_edit_of_a_stella_file_changes_only_what_it_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.stmx");
    let text = r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0" xmlns:isee="http://iseesystems.com/XMILE">
	<sim_specs method="Euler" isee:sim_duration="1.5"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
	<model>
		<variables>
			<aux name="baseline\ncontacts">
				<eqn>1 {what we guess}</eqn>
				<units>Per Day</units>
				<isee:range min="0" max="5"/>
			</aux>
			<aux name="all contacts">
				<eqn>baseline_contacts * 2</eqn>
			</aux>
		</variables>
		<views>
			<view type="stock_flow">
				<aux color="blue" x="50" y="50" name="baseline\ncontacts"/>
				<aux x="150" y="50" name="all contacts"/>
				<connector uid="1" angle="0">
					<from>baseline_contacts</from>
					<to>all_contacts</to>
				</connector>
			</view>
			<view type="interface">
				<slider x="1" y="1"><entity name="baseline_contacts"/></slider>
				<graph x="1" y="99"><plot index="0"><entity name="all_contacts"/></plot></graph>
			</view>
		</views>
	</model>
</xmile>
"#;
    std::fs::write(&path, text).unwrap();
    let none = Vec::<String>::new;

    let equation = |equation: &str| {
        let upsert = serde_json::json!({
            "name": "baseline\\ncontacts", "equation": equation, "units": "Per Day",
        });
        serde_json::json!({ "upsertAuxiliary": upsert })
    };
    // An edit to what it already says is none.
    let same = edit_file(&path, false, equation("1 {what we guess}")).await;
    assert_eq!(same, (none(), none(), none()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    let (said, lost, new) = edit_file(&path, false, equation("1.25 {what we know}")).await;
    assert_eq!(said, none());
    assert_eq!(lost, ["<eqn>1 {what we guess}</eqn>"]);
    assert_eq!(new, ["<eqn>1.25 {what we know}</eqn>"]);

    let remove = serde_json::json!({ "removeVariable": { "name": "all contacts" } });
    for dry_run in [true, false] {
        let (said, _, new) = edit_file(&path, dry_run, remove.clone()).await;
        let told = "XMILE export: the model has no 'all_contacts' any more, and 1 graph in the \
                    file still names it";
        assert_eq!(said, [told], "{dry_run}");
        assert_eq!(new, none());
    }
    let left = std::fs::read_to_string(&path).unwrap();
    assert!(!left.contains("<aux name=\"all contacts\""));
    assert!(left.contains("<slider ") && left.contains("<isee:range "));
}

/// Where an edit cannot be made in the file, the answer says that it was written
/// anew and what that leaves out, which a dry run says before.
#[tokio::test]
async fn an_edit_that_writes_a_file_anew_says_what_that_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.stmx");
    std::fs::write(
        &path,
        r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<macro name="twice"><parm>x</parm><eqn>x * 2</eqn></macro>
<model><variables><aux name="a"><eqn>twice(1)</eqn></aux></variables>
<views><view><aux x="1" y="1" name="a"/><text_box>note</text_box></view></views></model></xmile>"#,
    )
    .unwrap();
    for dry_run in [true, false] {
        let edit = serde_json::json!({
            "projectPath": path,
            "modelName": "twice",
            "dryRun": dry_run,
            "operations": [{ "upsertAuxiliary": { "name": "twice", "equation": "x + x" } }],
        });
        let edit = serde_json::from_value(edit).unwrap();
        let answer = edit_model(&TestFileSystemAccess, edit).await.unwrap();
        let said: Vec<&str> = answer.warnings.iter().map(|w| &w.message[..]).collect();
        assert_eq!(
            said,
            [
                "XMILE export: the file was written anew, because the edit could not be made in it \
                 as it stood; 1 text box in this file is not kept"
            ],
            "{dry_run}"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.contains("note"), dry_run);
    }
}

/// An agent's edit of World3, which has 29 comments, 7 sliders, 3 graphs, an image and 9
/// custom graphs and reports that Simlin does not know, changes the one equation; and a
/// variable that a slider sets is renamed on it.
#[tokio::test]
async fn an_edit_of_a_vensim_file_changes_only_what_it_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wrld3-03.mdl");
    let world3 = "/../../test/metasd/WRLD3-03/wrld3-03.mdl";
    std::fs::copy([env!("CARGO_MANIFEST_DIR"), world3].concat(), &path).unwrap();
    let none = Vec::<String>::new;

    let opened = TestFileSystemAccess.open(&path).await.unwrap();
    assert_eq!(
        opened.warnings,
        [],
        "the file keeps what the model does not"
    );

    let factor = serde_json::json!({ "upsertAuxiliary": {
        "name": "land yield factor 1",
        "equation": "1.25",
        "units": "Dmnl",
        "documentation": "Land yield factor before policy year (LYF1#104.1).",
    } });
    let (said, lost, new) = edit_file(&path, false, factor).await;
    assert_eq!(said, none());
    assert_eq!(lost, ["land yield factor 1  = 1"]);
    assert_eq!(new, ["land yield factor 1  = 1.25"]);

    let rename = serde_json::json!({ "renameVariable": {
        "from": "technology development delay", "to": "years to develop",
    } });
    let (said, _, new) = edit_file(&path, false, rename).await;
    assert_eq!(said, none());
    assert!(
        new.contains(&"years to develop,1,40,1".to_string()),
        "{new:?}"
    );
    // Only what a person wrote of the variable still has the old name.
    let text = std::fs::read_to_string(&path).unwrap();
    let left = text
        .lines()
        .filter(|l| l.contains("technology development delay"));
    let note = "\t~\t  The technology development delay (TDD#--)";
    assert_eq!(left.collect::<Vec<_>>(), [note]);
}

/// What a macro takes is not edited in its Vensim file, which is written anew: the answer
/// says so and what that leaves out, and a dry run says it before.
#[tokio::test]
async fn an_edit_that_writes_a_vensim_file_anew_says_what_that_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.mdl");
    let text = r#"{UTF-8}
:MACRO: DOUBLE(given)
DOUBLE = given*2 ~~|
:END OF MACRO:
a = DOUBLE(1) ~~|
\\\---/// Sketch information - do not modify anything except names
V300  Do not put anything below this section - it will be ignored
*View 1
$192-192-192,0,Times New Roman|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|72,72,100,0
10,1,a,300,200,40,20,8,3,0,0,0,0,0,0
12,2,0,60,60,40,20,8,4,0,0,-1,0,0,0
why it is doubled
///---\\\
"#;
    std::fs::write(&path, text).unwrap();
    for dry_run in [true, false] {
        let edit = serde_json::json!({
            "projectPath": path,
            "modelName": "double",
            "dryRun": dry_run,
            "operations": [{ "renameVariable": { "from": "given", "to": "amount" } }],
        });
        let edit = serde_json::from_value(edit).unwrap();
        let answer = edit_model(&TestFileSystemAccess, edit).await.unwrap();
        let said: Vec<&str> = answer.warnings.iter().map(|w| &w.message[..]).collect();
        let anew = "MDL export: the file was written anew, because the edit could not be made in \
                    it as it stood; 1 comment in this file is not kept";
        assert_eq!(said, [anew], "{dry_run}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.contains("why it is doubled"), dry_run);
        assert_eq!(text.contains("amount"), !dry_run);
    }
}
