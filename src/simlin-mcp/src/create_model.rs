// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! What `create_model` makes a file of: a project with one empty model.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};
use simlin_base::datamodel::{Dt, Model, Project, SimMethod, SimSpecs};
use simlin_base::results::Specs;
use simlin_tools::IntegrationMethod;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateModelInput {
    /// Where to make the file. Its extension says the format: .stmx, .xmile and
    /// .xml are XMILE, .mdl is Vensim, and anything else (.sd.json, as a rule) is
    /// Simlin's own JSON.
    pub project_path: String,
    /// The time the run starts at: 0, if left out.
    #[serde(default)]
    pub start: Option<f64>,
    /// The time the run stops at: 100, if left out.
    #[serde(default)]
    pub stop: Option<f64>,
    /// The time step: 0.25, if left out.
    #[serde(default)]
    pub dt: Option<f64>,
    /// The time between the values that a run saves: 1, if left out.
    #[serde(default)]
    pub save_step: Option<f64>,
    /// Euler's method, if left out.
    #[serde(default)]
    pub method: Option<IntegrationMethod>,
    /// What time is measured in, such as `month`.
    #[serde(default)]
    pub time_units: Option<String>,
}

/// The project that a call of the tool asks for, and where its file is to be.
pub fn project_of(arguments: Map<String, Value>) -> Result<(PathBuf, Project), String> {
    let input: CreateModelInput =
        serde_json::from_value(Value::Object(arguments)).map_err(|err| err.to_string())?;
    let sim_specs = specs_of(&input)?;
    let path = PathBuf::from(input.project_path);
    let main = Model {
        name: "main".to_string(),
        sim_specs: None,
        variables: Default::default(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    };
    let project = Project {
        name: name_of(&path),
        sim_specs,
        models: vec![main],
        dimensions: vec![],
        units: vec![],
        source: None,
        ai_information: None,
    };
    Ok((path, project))
}

fn specs_of(input: &CreateModelInput) -> Result<SimSpecs, String> {
    let save_step = input.save_step.unwrap_or(1.0);
    if save_step <= 0.0 {
        return Err("saveStep must be greater than 0".to_string());
    }
    let time_units = input.time_units.as_deref().map(str::trim);
    let specs = SimSpecs {
        start: input.start.unwrap_or(0.0),
        stop: input.stop.unwrap_or(100.0),
        dt: Dt::Dt(input.dt.unwrap_or(0.25)),
        save_step: Some(Dt::Dt(save_step)),
        sim_method: match input.method {
            None | Some(IntegrationMethod::Euler) => SimMethod::Euler,
            Some(IntegrationMethod::Rk2) => SimMethod::RungeKutta2,
            Some(IntegrationMethod::Rk4) => SimMethod::RungeKutta4,
        },
        time_units: time_units.filter(|u| !u.is_empty()).map(str::to_string),
    };
    match simlin_tools::no_run(&Specs::from(&specs)) {
        Some(reason) => Err(reason),
        None => Ok(specs),
    }
}

/// The file's name without what says its format.
fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.strip_suffix(".sd.json").map(str::to_string);
    let stem = || path.file_stem().unwrap_or_default().to_string_lossy();
    name.unwrap_or_else(|| stem().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asked(arguments: Value) -> Result<Project, String> {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object");
        };
        project_of(arguments).map(|(_, project)| project)
    }

    #[test]
    fn a_project_is_named_for_its_file_without_what_says_the_format() {
        for (path, name) in [
            ("dir/pop.sd.json", "pop"),
            ("dir/pop.json", "pop"),
            ("dir/pop.stmx", "pop"),
            ("dir/pop.v2.mdl", "pop.v2"),
            ("dir/pop", "pop"),
        ] {
            assert_eq!(asked(json!({"projectPath": path})).unwrap().name, name);
        }
    }

    /// The defaults that the schema tells of are those of a project of which nothing
    /// was said, and what is said is had.
    #[test]
    fn the_specs_are_those_that_were_asked_for() {
        let specs = asked(json!({"projectPath": "a"})).unwrap().sim_specs;
        let or_else = SimSpecs {
            start: 0.0,
            stop: 100.0,
            dt: Dt::Dt(0.25),
            save_step: Some(Dt::Dt(1.0)),
            sim_method: SimMethod::Euler,
            time_units: None,
        };
        assert_eq!(specs, or_else);
        for (method, is) in [
            ("euler", SimMethod::Euler),
            ("rk2", SimMethod::RungeKutta2),
            ("rk4", SimMethod::RungeKutta4),
        ] {
            let all = json!({"projectPath": "a", "start": 2000, "stop": 2050, "dt": 0.5,
                "saveStep": 5, "method": method, "timeUnits": " year "});
            let specs = SimSpecs {
                start: 2000.0,
                stop: 2050.0,
                dt: Dt::Dt(0.5),
                save_step: Some(Dt::Dt(5.0)),
                sim_method: is,
                time_units: Some("year".to_string()),
            };
            assert_eq!(asked(all).unwrap().sim_specs, specs);
        }
    }

    #[test]
    fn what_no_run_can_be_made_of_is_refused_with_the_reason() {
        for (arguments, reason) in [
            (json!({}), "projectPath"),
            (json!({"projectPath": "a", "end": 5}), "end"),
            (json!({"projectPath": "a", "method": "gear"}), "gear"),
            (json!({"projectPath": "a", "dt": "1/4"}), "expected f64"),
            (json!({"projectPath": "a", "saveStep": 0}), "saveStep"),
            (json!({"projectPath": "a", "dt": 0}), "dt must be"),
            (
                json!({"projectPath": "a", "stop": -1}),
                "end time has to be",
            ),
            (
                json!({"projectPath": "a", "dt": 101}),
                "longer than the run",
            ),
        ] {
            let refused = asked(arguments.clone()).unwrap_err();
            assert!(refused.contains(reason), "{arguments}: {refused}");
        }
    }
}
