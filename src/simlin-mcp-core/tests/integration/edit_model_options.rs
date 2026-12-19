// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! What `edit_model` leaves of a variable that it has no field for: an upsert
//! replaces what a caller can say and keeps the rest. Each edit is the JSON an
//! agent sends, landed on a file and read back from it.

use std::path::{Path, PathBuf};

use simlin_base::datamodel::{self, Compat, Equation, Variable, Visibility};
use simlin_mcp_core::access::ProjectAccess;
use simlin_mcp_core::errors::AccessError;
use simlin_mcp_core::test_support::TestFileSystemAccess;
use simlin_mcp_core::tools::create_model::create_model;
use simlin_mcp_core::tools::edit_model::{EditModelOutput, edit_model};

/// A copy of the repository's `file`, to edit.
fn copy(dir: &Path, file: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(file);
    let to = dir.join(from.file_name().unwrap());
    std::fs::copy(&from, &to).unwrap_or_else(|err| panic!("{}: {err}", from.display()));
    to
}

async fn edit(path: &Path, input: serde_json::Value) -> Result<EditModelOutput, AccessError> {
    let mut input = input;
    input["projectPath"] = path.to_str().unwrap().into();
    let input = serde_json::from_value(input).expect("the tool's input");
    edit_model(&TestFileSystemAccess, input).await
}

async fn upsert(path: &Path, operation: serde_json::Value) -> EditModelOutput {
    edit(path, serde_json::json!({ "operations": [operation] }))
        .await
        .unwrap_or_else(|err| panic!("the edit lands: {err:?}"))
}

async fn read(path: &Path) -> datamodel::Project {
    TestFileSystemAccess
        .open(path)
        .await
        .expect("opens")
        .project
}

fn variable<'a>(project: &'a datamodel::Project, ident: &str) -> &'a Variable {
    project.models[0]
        .get_variable(ident)
        .unwrap_or_else(|| panic!("no variable {ident}"))
}

/// What an edit says of the upserts that could not keep all of a variable.
fn losses(output: &EditModelOutput) -> Vec<&str> {
    output
        .warnings
        .iter()
        .map(|warning| warning.message.as_str())
        .filter(|message| message.starts_with("upsert"))
        .collect()
}

const NONE: [&str; 0] = [];

/// The symptom: an agent changes where a conveyor starts, and the belt is an
/// ordinary stock.
#[tokio::test]
async fn a_conveyor_given_another_starting_value_is_still_a_conveyor() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), "test/conveyors/leaky_conveyor.xmile");
    let before = read(&path).await;
    let output = upsert(
        &path,
        serde_json::json!({ "upsertStock": {
            "name": "belt",
            "initialEquation": "40",
            "inflows": ["arriving"],
            "outflows": ["departing", "seepage", "spillage"],
        }}),
    )
    .await;
    assert_eq!(losses(&output), NONE);
    let after = read(&path).await;
    let belt = variable(&after, "belt");
    assert_eq!(
        belt.get_equation(),
        Some(&Equation::Scalar("40".to_string()))
    );
    assert_eq!(belt.compat(), variable(&before, "belt").compat());
    assert!(belt.compat().conveyor.is_some());

    // A leak's zone and fraction are the flow's own.
    upsert(
        &path,
        serde_json::json!({ "upsertFlow": { "name": "spillage", "equation": "0.2" } }),
    )
    .await;
    let after = read(&path).await;
    let spillage = variable(&after, "spillage");
    assert_eq!(spillage.compat(), variable(&before, "spillage").compat());
    assert!(spillage.compat().leakage.is_some());
}

/// A project of one stock, one flow and one auxiliary, each with every option
/// a variable of its kind can have.
fn every_option() -> datamodel::Project {
    let json = serde_json::json!({
        "name": "options",
        "simSpecs": { "startTime": 0.0, "endTime": 4.0, "dt": "1" },
        "models": [{
            "name": "main",
            "stocks": [{
                "uid": 1, "name": "level", "initialEquation": "1",
                "inflows": ["filling"], "outflows": [],
                "compat": {
                    "nonNegative": true, "canBeModuleInput": true, "isPublic": true,
                    "conveyor": { "transitTime": "2", "capacity": "9" }, "queue": {},
                    "dataSource": { "kind": "constants", "file": "a.csv", "tabOrDelimiter": ",", "rowOrCol": "B2", "cell": "" },
                },
            }],
            "flows": [{
                "uid": 2, "name": "filling", "equation": "1",
                "compat": {
                    "activeInitial": "3", "nonNegative": true, "canBeModuleInput": true,
                    "isPublic": true, "leakage": { "fraction": "0.1" }, "spreadflow": { "type": "even" },
                    "overflow": true,
                },
            }],
            "auxiliaries": [{
                "uid": 3, "name": "rate", "equation": "1", "aiState": "F",
                "compat": { "activeInitial": "3", "canBeModuleInput": true, "isPublic": true },
            }],
        }],
    });
    let project: simlin_formats::json::Project = serde_json::from_value(json).unwrap();
    let project: datamodel::Project = project.into();
    // Every option is on some variable: a new one fails to compile here.
    let on_any = |has: fn(&Compat) -> bool| {
        assert!(project.models[0].variables.iter().any(|v| has(v.compat())))
    };
    let Compat {
        active_initial: _,
        non_negative: _,
        can_be_module_input: _,
        visibility: _,
        data_source: _,
        conveyor: _,
        leakage: _,
        spreadflow: _,
        queue: _,
        overflow: _,
    } = Compat::default();
    on_any(|c| c.active_initial.is_some());
    on_any(|c| c.non_negative);
    on_any(|c| c.can_be_module_input);
    on_any(|c| c.visibility == Visibility::Public);
    on_any(|c| c.data_source.is_some());
    on_any(|c| c.conveyor.is_some());
    on_any(|c| c.leakage.is_some());
    on_any(|c| c.spreadflow.is_some());
    on_any(|c| c.queue.is_some());
    on_any(|c| c.overflow);
    project
}

fn write(dir: &Path, project: &datamodel::Project) -> PathBuf {
    let path = dir.join("model.sd.json");
    let json: simlin_formats::json::Project = project.clone().into();
    std::fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
    path
}

#[tokio::test]
async fn an_upsert_keeps_every_option_it_has_no_field_for() {
    let dir = tempfile::tempdir().unwrap();
    let project = every_option();
    let path = write(dir.path(), &project);
    let output = edit(
        &path,
        serde_json::json!({ "operations": [
            { "upsertStock": { "name": "level", "initialEquation": "1", "units": "widgets", "inflows": ["filling"] } },
            { "upsertFlow": { "name": "filling", "equation": "2" } },
            { "upsertAuxiliary": { "name": "rate", "equation": "2" } },
        ]}),
    )
    .await
    .expect("the edit lands");
    assert_eq!(losses(&output), NONE);
    let after = read(&path).await;
    let mut level = variable(&project, "level").clone();
    level.set_units("widgets");
    assert_eq!(*variable(&after, "level"), level);
    for name in ["filling", "rate"] {
        let mut expected = variable(&project, name).clone();
        expected.set_scalar_equation("2");
        assert_eq!(*variable(&after, name), expected);
    }
}

/// The options are the variable's an operation finds, not the file's: an
/// earlier operation may have renamed or removed it.
#[tokio::test]
async fn an_upsert_keeps_the_options_of_the_variable_it_finds() {
    let dir = tempfile::tempdir().unwrap();
    let project = every_option();
    let path = write(dir.path(), &project);
    edit(
        &path,
        serde_json::json!({ "operations": [
            { "renameVariable": { "from": "rate", "to": "speed" } },
            { "upsertAuxiliary": { "name": "speed", "equation": "2" } },
            { "removeVariable": { "name": "filling" } },
            { "upsertFlow": { "name": "filling", "equation": "2" } },
        ]}),
    )
    .await
    .expect("the edit lands");
    let after = read(&path).await;
    assert_eq!(
        variable(&after, "speed").compat(),
        variable(&project, "rate").compat()
    );
    assert_eq!(*variable(&after, "filling").compat(), Compat::default());
}

/// An element's own starting equation (ACTIVE INITIAL) has no field either.
#[tokio::test]
async fn an_upsert_of_an_arrayed_variable_keeps_its_elements_initial_equations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.mdl");
    std::fs::write(
        &path,
        "{UTF-8}\nDim: a, b ~~|\nx[a] = ACTIVE INITIAL(1, 10) ~~|\nx[b] = ACTIVE INITIAL(2, 20) ~~|\n\
         INITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n",
    )
    .unwrap();
    let output = upsert(
        &path,
        serde_json::json!({ "upsertAuxiliary": {
            "name": "x", "equation": "",
            "arrayedEquation": { "dimensions": ["Dim"], "elements": [
                { "subscript": "A", "equation": "3" }, { "subscript": "b", "equation": "4" },
            ]},
        }}),
    )
    .await;
    assert_eq!(losses(&output), NONE);
    let after = read(&path).await;
    let Some(Equation::Arrayed(_, elements, _, _)) = variable(&after, "x").get_equation() else {
        panic!("x has an equation for each element");
    };
    let said: Vec<(&str, Option<&str>)> = elements
        .iter()
        .map(|element| (element.1.as_str(), element.2.as_deref()))
        .collect();
    assert_eq!(said, [("3", Some("10")), ("4", Some("20"))]);

    // One equation for every element holds no equation of an element's own,
    // and the agent is told what went.
    let output = upsert(
        &path,
        serde_json::json!({ "upsertAuxiliary": {
            "name": "x", "equation": "",
            "arrayedEquation": { "dimensions": ["Dim"], "equation": "5" },
        }}),
    )
    .await;
    assert_eq!(
        losses(&output),
        ["upsert: 'x' lost what does not fit its new definition: activeInitial of its elements"]
    );
    assert_eq!(output.warnings[0].variable_name.as_deref(), Some("x"));
}

/// A variable of another kind has none of the old kind's options. The agent is
/// told.
#[tokio::test]
async fn an_upsert_says_what_does_not_fit_the_new_definition() {
    let dir = tempfile::tempdir().unwrap();
    let project = every_option();
    let path = write(dir.path(), &project);
    let output = upsert(
        &path,
        serde_json::json!({ "upsertAuxiliary": { "name": "level", "equation": "7" } }),
    )
    .await;
    assert_eq!(
        losses(&output),
        [
            "upsert: 'level' lost what does not fit its new definition: nonNegative, \
          dataSource, conveyor, queue"
        ]
    );
    let after = read(&path).await;
    assert_eq!(
        *variable(&after, "level").compat(),
        Compat {
            can_be_module_input: true,
            visibility: Visibility::Public,
            ..Compat::default()
        }
    );
}

/// A variable given another equation is no longer read from its data file, or
/// the file would go on deciding its value, and the agent is told; one given
/// the equation it has is.
#[tokio::test]
async fn an_upsert_with_another_equation_releases_a_variable_from_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = serde_json::json!({
        "kind": "constants", "file": "a.csv", "tabOrDelimiter": ",", "rowOrCol": "B2", "cell": ""
    });
    let json = serde_json::json!({
        "name": "read",
        "simSpecs": { "startTime": 0.0, "endTime": 4.0, "dt": "1" },
        "models": [{ "name": "main", "auxiliaries": [
            { "name": "k", "equation": "3", "compat": { "dataSource": source } }
        ] }],
    });
    let project: simlin_formats::json::Project = serde_json::from_value(json).unwrap();
    let path = write(dir.path(), &project.into());
    let stored = variable(&read(&path).await, "k").compat().clone();
    assert!(stored.data_source.is_some());

    let units = serde_json::json!({
        "upsertAuxiliary": { "name": "k", "equation": "3", "units": "widgets" }
    });
    let output = upsert(&path, units).await;
    assert_eq!(losses(&output), [""; 0]);
    let after = read(&path).await;
    assert_eq!(*variable(&after, "k").compat(), stored);
    assert_eq!(
        variable(&after, "k").get_units().map(String::as_str),
        Some("widgets")
    );

    let equation = serde_json::json!({ "upsertAuxiliary": { "name": "k", "equation": "5" } });
    let output = upsert(&path, equation).await;
    assert_eq!(
        losses(&output),
        ["upsert: 'k' lost what does not fit its new definition: dataSource"]
    );
    let after = read(&path).await;
    assert_eq!(*variable(&after, "k").compat(), Compat::default());
    let equation = variable(&after, "k").get_equation();
    assert_eq!(equation, Some(&Equation::Scalar("5".to_string())));
}

/// A variable upserted under a module's name takes its place, and the agent is
/// told that it was one.
#[tokio::test]
async fn an_upsert_that_replaces_a_module_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "name": "modular",
        "simSpecs": { "startTime": 0.0, "endTime": 4.0, "dt": "1" },
        "models": [
            { "name": "main", "modules": [
                { "name": "part", "modelName": "child", "compat": { "isPublic": true } }
            ] },
            { "name": "child", "auxiliaries": [{ "name": "x", "equation": "1" }] },
        ],
    });
    let project: simlin_formats::json::Project = serde_json::from_value(json).unwrap();
    let path = write(dir.path(), &project.into());
    let replace = serde_json::json!({ "upsertAuxiliary": { "name": "part", "equation": "7" } });
    let output = upsert(&path, replace).await;
    assert_eq!(
        losses(&output),
        [
            "upsert: 'part' lost what does not fit its new definition: the model it is an \
             instance of"
        ]
    );
    let after = read(&path).await;
    assert!(matches!(variable(&after, "part"), Variable::Aux(_)));
}

/// `simSpecs` are changes too: what the caller leaves out stays the model's.
#[tokio::test]
async fn simulation_settings_the_caller_leaves_out_stay_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = every_option();
    project.sim_specs = datamodel::SimSpecs {
        start: 0.0,
        stop: 4.0,
        dt: datamodel::Dt::Reciprocal(3.0),
        save_step: Some(datamodel::Dt::Dt(1.0)),
        sim_method: datamodel::SimMethod::RungeKutta4,
        time_units: Some("weeks".to_string()),
    };
    let path = write(dir.path(), &project);
    let settings = |specs: serde_json::Value| edit(&path, serde_json::json!({ "simSpecs": specs }));
    settings(serde_json::json!({ "startTime": 0.0, "endTime": 8.0 }))
        .await
        .expect("the edit lands");
    let mut expected = project.sim_specs.clone();
    expected.stop = 8.0;
    assert_eq!(read(&path).await.sim_specs, expected);

    // Each setting alone changes that one and no other.
    let alone = [
        ("endTime", serde_json::json!(12.0)),
        ("startTime", serde_json::json!(2.0)),
        ("dt", serde_json::json!("0.25")),
        ("saveStep", serde_json::json!(0.5)),
        ("method", serde_json::json!("rk2")),
        ("timeUnits", serde_json::json!("months")),
    ];
    for (setting, value) in alone {
        settings(serde_json::json!({ setting: value }))
            .await
            .unwrap_or_else(|err| panic!("{setting} alone lands: {err:?}"));
        match setting {
            "endTime" => expected.stop = 12.0,
            "startTime" => expected.start = 2.0,
            "dt" => expected.dt = datamodel::Dt::Dt(0.25),
            "saveStep" => expected.save_step = Some(datamodel::Dt::Dt(0.5)),
            "method" => expected.sim_method = datamodel::SimMethod::RungeKutta2,
            "timeUnits" => expected.time_units = Some("months".to_string()),
            _ => unreachable!("a setting of the list"),
        }
        assert_eq!(read(&path).await.sim_specs, expected, "{setting}");
    }

    settings(serde_json::json!({
        "startTime": 1.0, "endTime": 9.0, "dt": "0.5", "saveStep": 2.0, "method": "Euler", "timeUnits": "days",
    }))
    .await
    .expect("the edit lands");
    let given = datamodel::SimSpecs {
        start: 1.0,
        stop: 9.0,
        dt: datamodel::Dt::Dt(0.5),
        save_step: Some(datamodel::Dt::Dt(2.0)),
        sim_method: datamodel::SimMethod::Euler,
        time_units: Some("days".to_string()),
    };
    assert_eq!(read(&path).await.sim_specs, given);
}

/// A setting that says nothing Simlin runs is refused, and nothing is written:
/// a method or time step it does not have (the JSON reader would take it as
/// Euler's, or a step of 1), a time no run can be made by, and a setting there
/// is not.
#[tokio::test]
async fn simulation_settings_that_say_nothing_simlin_runs_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), &every_option());
    let before = std::fs::read(&path).unwrap();
    let refused = [
        (serde_json::json!({ "method": "gear" }), "gear"),
        (serde_json::json!({ "dt": "1/four" }), "1/four"),
        (serde_json::json!({ "dt": "a quarter" }), "a quarter"),
        (serde_json::json!({ "dt": "0" }), "dt"),
        (serde_json::json!({ "dt": "-1" }), "dt"),
        (serde_json::json!({ "dt": "NaN" }), "dt"),
        (serde_json::json!({ "dt": "inf" }), "dt"),
        (serde_json::json!({ "dt": "1/0" }), "dt"),
        (serde_json::json!({ "dt": "1/inf" }), "dt"),
        (serde_json::json!({ "dt": "1/-4" }), "dt"),
        (serde_json::json!({ "saveStep": -1.0 }), "saveStep"),
        (
            serde_json::json!({ "startTime": 9.0, "endTime": 3.0 }),
            "end time",
        ),
    ];
    for (given, says) in refused {
        let mut specs = serde_json::json!({ "startTime": 0.0, "endTime": 8.0 });
        for (setting, value) in given.as_object().unwrap() {
            specs[setting] = value.clone();
        }
        let answer = edit(&path, serde_json::json!({ "simSpecs": specs })).await;
        let Err(AccessError::ParseError(reason)) = answer else {
            panic!("{given} is refused");
        };
        assert!(reason.to_string().contains(says), "{given}: {reason}");
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let created = dir.path().join("new.sd.json");
        let input = serde_json::json!({ "projectPath": created, "simSpecs": specs });
        let input = serde_json::from_value(input).expect("the tool's input");
        assert!(
            create_model(&TestFileSystemAccess, input).await.is_err(),
            "{given}"
        );
        assert!(!created.exists());
    }

    // Given alone: a start is refused by the end the model has, and a save step
    // of 0, which for a new model is one not given.
    let end = read(&path).await.sim_specs.stop;
    for alone in [
        serde_json::json!({ "startTime": end + 1.0 }),
        serde_json::json!({ "saveStep": 0.0 }),
    ] {
        let answer = edit(&path, serde_json::json!({ "simSpecs": alone })).await;
        assert!(matches!(answer, Err(AccessError::ParseError(_))), "{alone}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    // A name that is no setting's would otherwise change nothing, unsaid.
    let mistaken = serde_json::json!({ "projectPath": path, "simSpecs": { "stopTime": 5.0 } });
    let input: Result<simlin_mcp_core::tools::edit_model::EditModelInput, _> =
        serde_json::from_value(mistaken);
    assert!(input.is_err_and(|err| err.to_string().contains("stopTime")));
}
