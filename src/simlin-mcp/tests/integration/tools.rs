// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! The tools as a client uses them: over the protocol, on files. What each does with
//! a model is tested in `simlin-tools`; here it is what becomes of the file, and of
//! an agent's work from one call to the next.

use std::path::{Path, PathBuf};

use rmcp::model::{CallToolRequestParams, ErrorCode, JsonObject, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, RoleServer, ServiceError, ServiceExt};
use serde_json::{Value, json};
use simlin_base::datamodel::{Project, View};
use simlin_mcp::files::{self, Format};
use simlin_mcp::models::Models;
use simlin_mcp::server::SimlinMcpServer;
use simlin_mcp::tools::CREATE_MODEL;
use simlin_tools::{ToolEffect, ToolName};

/// A client and the server that it talks to over a stream in memory.
struct Client {
    client: RunningService<RoleClient, ()>,
    _server: RunningService<RoleServer, SimlinMcpServer>,
}

impl Client {
    async fn new() -> Client {
        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        let server = SimlinMcpServer::new(String::new(), vec![], "0".to_string());
        let server = tokio::spawn(server.serve(server_io));
        let client = ().serve(client_io).await.expect("a client");
        Client {
            client,
            _server: server.await.expect("no panic").expect("a server"),
        }
    }

    async fn call_raw(&self, tool: &str, arguments: Value) -> Result<(bool, Value), ServiceError> {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object");
        };
        let call = CallToolRequestParams::new(tool.to_string()).with_arguments(arguments);
        let result = self.client.peer().call_tool(call).await?;
        let value = result.structured_content.expect("every answer is JSON");
        // The text says the same to a client that has no use for the JSON.
        let text = &result.content[0].as_text().expect("text").text;
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), value);
        Ok((result.is_error == Some(true), value))
    }

    async fn call(&self, tool: &str, arguments: Value) -> Value {
        let (is_error, value) = self.call_raw(tool, arguments).await.expect("a tool");
        assert!(!is_error, "{tool} refused: {value}");
        value
    }

    /// Why the call is refused.
    async fn refused(&self, tool: &str, arguments: Value) -> String {
        let (is_error, value) = self.call_raw(tool, arguments).await.expect("a tool");
        assert!(is_error, "{tool} was to refuse: {value}");
        value["error"].as_str().expect("a reason").to_string()
    }

    async fn read(&self, path: &Path) -> Value {
        self.call("read_model", json!({ "projectPath": path }))
            .await
    }
}

/// An edit of the model in a file.
fn edit(path: &Path, operations: Value) -> Value {
    json!({ "projectPath": path, "summary": "an edit", "operations": operations })
}

/// A copy of a file of the repository.
fn copy(dir: &Path, file: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(file);
    let path = dir.join(source.file_name().unwrap());
    std::fs::copy(source, &path).unwrap();
    path
}

const LOGISTIC: &str = "test/logistic-growth.sd.json";
const TEACUP: &str = "test/test-models/samples/teacup/teacup.mdl";

/// The project in a file, read by itself and not by a server.
fn on_disk(path: &Path) -> (Project, Format) {
    let (text, _) = files::read(path).unwrap();
    let opened = files::parse(path, &text).unwrap();
    (opened.project, opened.format)
}

fn has(project: &Project, name: &str) -> bool {
    project.models[0].get_variable(name).is_some()
}

/// The names of what the first diagram draws.
fn drawn(project: &Project) -> Vec<String> {
    let Some(View::StockFlow(view)) = project.models[0].views.first() else {
        return vec![];
    };
    let names = view
        .elements
        .iter()
        .filter_map(|element| element.get_name());
    names
        .map(|n| simlin_base::canonicalize(n).into_owned())
        .collect()
}

fn warnings(answer: &Value) -> Vec<&str> {
    let warnings = answer.get("fileWarnings").and_then(Value::as_array);
    let texts = warnings.into_iter().flatten().map(|w| w.as_str().unwrap());
    texts.collect()
}

/// A call that every tool answers, on a model of one's own that has `population` for a
/// stock and `carrying_capacity` for a constant.
fn a_call_of(tool: ToolName) -> Value {
    match tool {
        ToolName::ReadModel | ToolName::ListRuns | ToolName::AnalyzeLoops => json!({}),
        ToolName::ReadVariables => json!({ "names": ["population"] }),
        ToolName::FindVariables => json!({ "phrase": "capacity" }),
        ToolName::RunExperiment => json!({
            "name": "crowded",
            "set": [{ "variable": "carrying_capacity", "multiply": 0.5 }],
        }),
        ToolName::ReadBehavior => json!({ "variables": ["population"], "runs": ["crowded"] }),
        ToolName::RunTests => json!({ "tests": ["units"] }),
        ToolName::EditModel => json!({
            "summary": "a smaller capacity",
            "operations": [
                { "op": "set_equation", "variable": "carrying_capacity", "equation": "900" },
            ],
        }),
        ToolName::VerifyFindings => json!({
            "findings": [{
                "kind": "observation",
                "claim": "The population grows.",
                "citations": [{ "cites": "variable", "variable": "population" }],
            }],
        }),
    }
}

/// Every tool of the catalog is there, by its name, with the file and the model it is
/// about before its own input, and so is the one that makes a file.
#[tokio::test]
async fn a_client_is_told_of_every_tool() {
    let client = Client::new().await;
    let tools = client.client.peer().list_all_tools().await.unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| &*tool.name).collect();
    let all = ToolName::ALL.iter().map(|tool| tool.name());
    assert_eq!(names, all.chain([CREATE_MODEL]).collect::<Vec<_>>());

    let properties = |tool: &Tool| -> Vec<String> {
        let schema: &JsonObject = &tool.input_schema;
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"][0], "projectPath");
        schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    };
    let catalog: Value = serde_json::from_str(simlin_tools::catalog_json()).unwrap();
    for (tool, entry) in tools.iter().zip(catalog["tools"].as_array().unwrap()) {
        let own = entry["inputSchema"]
            .get("properties")
            .and_then(Value::as_object);
        let own = own.into_iter().flat_map(|own| own.keys().cloned());
        let given = ["projectPath", "modelName"].map(str::to_string);
        assert_eq!(
            properties(tool),
            given.into_iter().chain(own).collect::<Vec<_>>()
        );
        let required = tool.input_schema["required"].as_array().unwrap();
        let own = entry["inputSchema"]
            .get("required")
            .and_then(Value::as_array);
        assert_eq!(required[1..], own.cloned().unwrap_or_default());

        let is_read = ToolName::from_name(&tool.name).unwrap().effect() == ToolEffect::Read;
        let hints = tool.annotations.as_ref().unwrap();
        assert_eq!(hints.read_only_hint, Some(is_read), "{}", tool.name);
        // What an edit deletes is gone from the file; a client asks before that.
        let destroys = (!is_read).then_some(true);
        assert_eq!(hints.destructive_hint, destroys, "{}", tool.name);
    }
    assert_eq!(
        properties(tools.last().unwrap()),
        [
            "projectPath",
            "start",
            "stop",
            "dt",
            "saveStep",
            "method",
            "timeUnits"
        ]
    );
}

/// Each tool of the catalog does its work on a file, and what one call makes the
/// next has: the run of an experiment is there to be read.
#[tokio::test]
async fn every_tool_answers_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), LOGISTIC);
    let client = Client::new().await;
    for tool in ToolName::ALL {
        let mut call = a_call_of(tool);
        call["projectPath"] = json!(path);
        let before = std::fs::read(&path).unwrap();
        client.call(tool.name(), call).await;
        let is_edited = std::fs::read(&path).unwrap() != before;
        assert_eq!(is_edited, tool.effect() == ToolEffect::Edit, "{tool:?}");
    }
    assert!(
        client
            .call_raw("ReadModel", json!({}))
            .await
            .is_err_and(|err| {
                matches!(err, ServiceError::McpError(err) if err.code == ErrorCode::INVALID_PARAMS)
            })
    );
}

/// An edit is in the file by the time it is answered, in the format that the file was
/// in, with what was drawn still there and what is new among it.
#[tokio::test]
async fn an_edit_is_written_to_the_file_in_its_format() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new().await;
    for (file, format) in [
        (
            "test/logistic_growth_ltm/logistic_growth.stmx",
            Format::Xmile,
        ),
        (TEACUP, Format::Mdl),
        (LOGISTIC, Format::NativeJson),
        ("test/sd-ai-simple.sd.json", Format::SdaiJson),
    ] {
        let path = copy(dir.path(), file);
        let (before, _) = on_disk(&path);
        client.read(&path).await;
        let add = json!([{ "op": "add_variable", "name": "an_extra", "equation": "2" }]);
        let answer = client.call("edit_model", edit(&path, add)).await;
        assert_eq!(answer["simulates"], true, "{file}: {answer}");
        assert_eq!(warnings(&answer), Vec::<&str>::new(), "{file}");

        let (after, is) = on_disk(&path);
        assert_eq!(is, format, "{file}");
        let count = |project: &Project| project.models[0].variables.len();
        assert_eq!(count(&after), count(&before) + 1, "{file}");
        assert!(has(&after, "an_extra"), "{file}");
        let now = drawn(&after);
        assert!(now.contains(&"an_extra".to_string()), "{file}: {now:?}");
        let kept = drawn(&before);
        assert!(
            kept.iter().all(|name| now.contains(name)),
            "{file}: {now:?}"
        );
    }
}

/// A model that is made can be edited at once, in the format its file's name says, and
/// a file that is there is left alone.
#[tokio::test]
async fn a_model_is_made_and_built_up() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new().await;
    for (name, format) in [
        ("new/a.sd.json", Format::NativeJson),
        ("a.stmx", Format::Xmile),
        ("a.mdl", Format::Mdl),
    ] {
        let path = dir.path().join(name);
        let call = json!({ "projectPath": path, "stop": 20, "timeUnits": "month" });
        let made = client.call(CREATE_MODEL, call.clone()).await;
        assert_eq!(made["specs"]["stop"], 20.0, "{made}");
        assert_eq!(made["specs"]["timeUnits"], "month", "{made}");
        let build = json!([
            { "op": "add_stock", "name": "Level", "initial": "10" },
            { "op": "add_flow", "name": "draining", "equation": "Level / 5", "from": "Level" },
        ]);
        client.call("edit_model", edit(&path, build)).await;
        let loops = client
            .call("analyze_loops", json!({ "projectPath": path }))
            .await;
        assert_eq!(loops["partitions"][0]["loops"][0]["polarity"], "balancing");
        let (project, is) = on_disk(&path);
        assert_eq!(is, format);
        assert!(has(&project, "level") && has(&project, "draining"));

        let text = std::fs::read(&path).unwrap();
        let refused = client.refused(CREATE_MODEL, call).await;
        assert!(refused.contains("already"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), text);
    }
}

/// An agent is told what of the file an edit leaves out before it makes one and as it
/// does, and then there is nothing left to tell.
#[tokio::test]
async fn what_simlin_does_not_keep_of_a_file_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.stmx");
    std::fs::write(
        &path,
        r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs method="gear"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<model><variables><aux name="a"><eqn>1</eqn></aux></variables>
<views><view><aux x="1" y="1" name="a"/><text_box>note</text_box></view></views></model></xmile>"#,
    )
    .unwrap();
    let told = [
        "1 integration method in the file is not one Simlin has, so the model runs by \
         Euler's method: 'gear'. 1 text box in this file is not kept",
    ];
    let client = Client::new().await;
    assert_eq!(warnings(&client.read(&path).await), told);
    // An edit that is not made leaves the file as it is, so there is nothing to tell.
    let set = |equation: &str| {
        edit(
            &path,
            json!([{ "op": "set_equation", "variable": "a", "equation": equation }]),
        )
    };
    let unchanged = client.call("edit_model", set("1")).await;
    assert_eq!(unchanged["unchanged"], true);
    assert_eq!(warnings(&unchanged), Vec::<&str>::new());
    assert_eq!(warnings(&client.call("edit_model", set("2")).await), told);
    assert_eq!(warnings(&client.read(&path).await), Vec::<&str>::new());
}

/// What a format cannot hold of an edit is told as the edit is written, and where it
/// cannot hold the model at all nothing is.
#[tokio::test]
async fn what_a_vensim_file_cannot_hold_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new().await;
    let path = copy(dir.path(), TEACUP);
    client.read(&path).await;
    let steps = json!([
        { "op": "add_variable", "name": "steps", "equation": "Teacup_Temperature" },
        { "op": "set_lookup", "variable": "steps", "points": [[0, 0], [100, 1]],
          "kind": "discrete" },
        { "op": "name_loop", "name": "Cooling",
          "variables": ["teacup_temperature", "heat_loss_to_room"] },
    ]);
    let answer = client.call("edit_model", edit(&path, steps)).await;
    let told = warnings(&answer);
    assert!(
        told.iter()
            .any(|w| w.contains("steps") && w.contains("discrete")),
        "{told:?}"
    );
    assert!(
        told.iter().any(|w| w.contains("loop name 'Cooling'")),
        "{told:?}"
    );
    assert!(has(&on_disk(&path).0, "steps"));
    // From then on the model is what the file has, and the agent is told how it differs
    // from what it wrote.
    let read = client.read(&path).await;
    let lookup = json!([{ "name": "steps", "fields": ["lookup"] }]);
    assert_eq!(read["changes"]["changed"], lookup, "{read}");

    // The macro here gives two values, one of them to `total`, and Vensim has no way to
    // write a call of it that leaves one out.
    let path = copy(
        dir.path(),
        "test/test-models/tests/macro_multi_output/test_macro_multi_output.mdl",
    );
    client.read(&path).await;
    let before = std::fs::read(&path).unwrap();
    let delete = edit(&path, json!([{ "op": "delete", "variable": "total" }]));
    let refused = client.refused("edit_model", delete.clone()).await;
    assert!(
        refused.contains("cannot be written as a Vensim file"),
        "{refused}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // The session goes on from the file as it is, once it is read again.
    assert!(
        client
            .refused("edit_model", delete)
            .await
            .contains("read_model again")
    );
    client.read(&path).await;
    let note = json!([{ "op": "set_notes", "variable": "total", "notes": "Both." }]);
    client.call("edit_model", edit(&path, note)).await;
}

/// An SD-AI file has no arrays and one kind of lookup: what an edit makes of those is
/// told, and from then on the model is what the file has.
#[tokio::test]
async fn what_an_sd_ai_file_cannot_hold_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new().await;
    let path = copy(dir.path(), "test/sd-ai-simple.sd.json");
    client.read(&path).await;
    let arrayed = json!([
        { "op": "add_dimension", "name": "Region", "elements": ["north", "south"] },
        { "op": "add_variable", "name": "by_region", "equation": "Population / 2" },
        { "op": "set_dimensions", "variable": "by_region", "dimensions": ["Region"] },
        { "op": "add_variable", "name": "steps", "equation": "Population" },
        { "op": "set_lookup", "variable": "steps", "points": [[0, 0], [100, 1]],
          "kind": "discrete" },
    ]);
    let answer = client.call("edit_model", edit(&path, arrayed)).await;
    let told = warnings(&answer);
    for name in ["by_region", "steps"] {
        assert!(told.iter().any(|w| w.contains(name)), "{name}: {told:?}");
    }
    let names = json!({ "projectPath": path, "names": ["by_region", "steps"] });
    let read = client.call("read_variables", names.clone()).await;
    let other = Client::new().await;
    other.read(&path).await;
    let fresh = other.call("read_variables", names).await;
    assert_eq!(read["variables"], fresh["variables"]);
    assert!(read["variables"][0].get("dimensions").is_none(), "{read}");
}

/// What someone else writes to the file is what the next call is about, and an edit of
/// what they changed is refused until the agent has read it.
#[tokio::test]
async fn a_file_that_someone_else_edits_is_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), LOGISTIC);
    let client = Client::new().await;
    let set = |variable: &str, equation: &str| {
        edit(
            &path,
            json!([{ "op": "set_equation", "variable": variable, "equation": equation }]),
        )
    };
    client.read(&path).await;
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("\"1000\"", "\"2000\"")).unwrap();

    let refused = client
        .refused("edit_model", set("carrying_capacity", "700"))
        .await;
    assert!(
        refused.contains("carrying_capacity changed since"),
        "{refused}"
    );
    // What they left alone is as the agent read it, and their change is kept.
    client
        .call("edit_model", set("maximum_growth_rate", "0.5"))
        .await;
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"2000\""));
    // The agent's own edits are no news to it.
    let read = client.read(&path).await;
    let changed = &read["changes"]["changed"];
    assert_eq!(
        *changed,
        json!([{ "name": "carrying_capacity", "fields": ["equation"] }])
    );
    client
        .call("edit_model", set("carrying_capacity", "700"))
        .await;
    assert!(client.read(&path).await.get("changes").is_none());
}

/// A Vensim file is written with some equations in other words, which is no news: what
/// was read of such an equation still is as it was read, and it can be edited.
#[tokio::test]
async fn an_equation_that_is_only_written_otherwise_did_not_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(
        dir.path(),
        "test/test-models/tests/delay_parentheses/test_delay_parentheses.mdl",
    );
    let client = Client::new().await;
    let equation = async || {
        let names = json!({ "projectPath": path, "names": ["delay_them"] });
        let read = client.call("read_variables", names).await;
        read["variables"][0]["equation"].clone()
    };
    client.read(&path).await;
    let read = equation().await;
    let add = json!([{ "op": "add_variable", "name": "an_extra", "equation": "2" }]);
    client.call("edit_model", edit(&path, add)).await;
    let set = json!([{ "op": "set_equation", "variable": "delay_them", "equation": "an_extra" }]);
    client.call("edit_model", edit(&path, set)).await;

    let path = copy(
        dir.path(),
        "test/test-models/tests/delay_parentheses/test_delay_parentheses.mdl",
    );
    client.read(&path).await;
    let add = json!([{ "op": "add_variable", "name": "an_extra", "equation": "2" }]);
    client.call("edit_model", edit(&path, add)).await;
    assert!(client.read(&path).await.get("changes").is_none());
    assert_ne!(equation().await, read);
}

/// A file is one file however a call names it, and its main model one model: what was
/// read by one name is edited by another. A link stays a link.
#[cfg(unix)]
#[tokio::test]
async fn a_file_has_one_session_by_all_its_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), LOGISTIC);
    let link = dir.path().join("link.sd.json");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let client = Client::new().await;
    client.read(&path).await;
    let around = dir.path().join(".").join("link.sd.json");
    for (name, model, equation) in [(link.clone(), None, "2"), (around, Some("main"), "3")] {
        let set = json!([{ "op": "set_equation", "variable": "carrying_capacity",
                           "equation": equation }]);
        let mut call = edit(&name, set);
        call["modelName"] = json!(model);
        client.call("edit_model", call).await;
    }
    assert!(link.is_symlink());
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"3\""));
}

/// A file's format is the one its name in the call says, whatever the name of the file
/// that a link leads to.
#[cfg(unix)]
#[tokio::test]
async fn the_name_in_the_call_says_the_format() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), TEACUP);
    let stored = dir.path().join("stored");
    std::fs::rename(&path, &stored).unwrap();
    std::os::unix::fs::symlink(&stored, &path).unwrap();
    let client = Client::new().await;
    client.read(&path).await;
    let add = json!([{ "op": "add_variable", "name": "an_extra", "equation": "2" }]);
    client.call("edit_model", edit(&path, add)).await;
    assert!(path.is_symlink());
    let text = std::fs::read_to_string(&stored).unwrap();
    assert!(
        text.contains("an extra = 2") || text.contains("an_extra="),
        "{text}"
    );
}

/// A loop keeps its name in each format that has names of loops, whatever is added to
/// the model before its variables, and the agent can name it again.
#[tokio::test]
async fn a_loop_keeps_its_name_through_edits() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new().await;
    for file in [
        "test/logistic_growth_ltm/logistic_growth.stmx",
        LOGISTIC,
        "test/sd-ai-simple.sd.json",
    ] {
        let path = copy(dir.path(), file);
        client.read(&path).await;
        let find = json!({ "projectPath": path });
        let named = async |id: &str| {
            let loops = client.call("analyze_loops", find.clone()).await;
            let partitions = loops["partitions"].as_array().unwrap();
            let mut all = partitions
                .iter()
                .flat_map(|p| p["loops"].as_array().unwrap());
            let the = all.find(|l| l["id"] == id).unwrap();
            let chain = the["chain"].as_array().unwrap().iter();
            let name =
                |v: &Value| simlin_base::canonicalize(v["variable"].as_str().unwrap()).into_owned();
            let through: Vec<String> = chain.map(name).collect();
            (the["name"].clone(), through)
        };
        let through = named("L1").await.1;
        assert!(through.len() > 1, "{file}: {through:?}");
        for name in ["growing", "growing still"] {
            let call = |operation: Value| edit(&path, json!([operation]));
            let set = json!({ "op": "name_loop", "loop": "L1", "name": name });
            client.call("edit_model", call(set)).await;
            assert_eq!(named("L1").await, (json!(name), through.clone()), "{file}");
            let add = json!({ "op": "add_variable", "equation": "1",
                              "name": format!("a_{}", name.len()) });
            client.call("edit_model", call(add)).await;
            assert_eq!(named("L1").await, (json!(name), through.clone()), "{file}");
        }
        // Another server knows it by the file alone.
        let model = &on_disk(&path).0.models[0];
        let is_through = |uid: &i32| {
            let mut all = model.variables.iter();
            let variable = all.find(|v| v.get_uid() == Some(*uid)).unwrap();
            through.contains(&simlin_base::canonicalize(variable.get_ident()).into_owned())
        };
        let [the] = &model.loop_metadata[..] else {
            panic!("{file}: {:?}", model.loop_metadata);
        };
        assert_eq!(the.name, "growing still", "{file}");
        assert_eq!(the.uids.len(), through.len(), "{file}");
        assert!(the.uids.iter().all(is_through), "{file}");
    }
}

/// The main model is asked for by no name, by its own, or as `main`, and is one model.
#[tokio::test]
async fn the_main_model_is_one_by_each_of_its_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("named.sd.json");
    let project = json!({
        "name": "named",
        "simSpecs": { "startTime": 0, "endTime": 5, "dt": "1", "method": "euler" },
        "models": [{ "name": "Climate", "auxiliaries": [{ "name": "a", "equation": "1" }] }],
    });
    std::fs::write(&path, project.to_string()).unwrap();
    let client = Client::new().await;
    client.read(&path).await;
    for (model, equation) in [(None, "2"), (Some("main"), "3"), (Some("Climate"), "4")] {
        let set = json!([{ "op": "set_equation", "variable": "a", "equation": equation }]);
        let mut call = edit(&path, set);
        call["modelName"] = json!(model);
        client.call("edit_model", call).await;
    }
}

/// Each model of a file has its own session, and an edit of one is no news to it.
#[tokio::test]
async fn each_model_of_a_file_is_read_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two.sd.json");
    let model = |name: &str, constant: &str| json!({ "name": name, "auxiliaries": [{ "name": constant, "equation": "1" }] });
    let project = json!({
        "name": "two",
        "simSpecs": { "startTime": 0, "endTime": 5, "dt": "1", "method": "euler" },
        "models": [model("main", "a"), model("other", "b")],
    });
    std::fs::write(&path, project.to_string()).unwrap();
    let client = Client::new().await;
    client.read(&path).await;
    let mut set = edit(
        &path,
        json!([{ "op": "set_equation", "variable": "b", "equation": "2" }]),
    );
    set["modelName"] = json!("other");
    let refused = client.refused("edit_model", set.clone()).await;
    assert!(refused.contains("read_model first"), "{refused}");
    client
        .call(
            "read_model",
            json!({ "projectPath": path, "modelName": "other" }),
        )
        .await;
    client.call("edit_model", set).await;
    let missing = json!({ "projectPath": path, "modelName": "another" });
    let refused = client.refused("read_model", missing).await;
    assert!(refused.contains("another"), "{refused}");
}

#[tokio::test]
async fn a_call_that_names_no_file_with_a_model_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.json");
    std::fs::write(&text, "not JSON").unwrap();
    let client = Client::new().await;
    for (call, reason) in [
        (json!({}), "'projectPath'"),
        (
            json!({ "projectPath": 5 }),
            "'projectPath' has to be a text",
        ),
        (
            json!({ "projectPath": text, "modelName": 5 }),
            "'modelName' has to be a text",
        ),
        (
            json!({ "projectPath": dir.path().join("no.stmx") }),
            "there is no file at",
        ),
        (json!({ "projectPath": dir.path() }), "cannot read"),
        (json!({ "projectPath": text }), "does not read as JSON"),
    ] {
        let refused = client.refused("read_model", call).await;
        assert!(refused.contains(reason), "{refused}");
    }
    let path = copy(dir.path(), LOGISTIC);
    let unknown = json!({ "projectPath": path, "dryRun": true });
    let refused = client.refused("read_model", unknown).await;
    assert!(refused.contains("dryRun"), "{refused}");
}

/// Edits that are asked for at once are made one after another, and all are kept.
#[tokio::test(flavor = "multi_thread")]
async fn edits_made_at_once_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), LOGISTIC);
    let client = Client::new().await;
    client.read(&path).await;
    let names: Vec<String> = (0..8).map(|i| format!("extra_{i}")).collect();
    let calls = names.iter().map(|name| {
        let add = json!([{ "op": "add_variable", "name": name, "equation": "1" }]);
        CallToolRequestParams::new("edit_model")
            .with_arguments(edit(&path, add).as_object().unwrap().clone())
    });
    let peer = client.client.peer();
    let calls: Vec<_> = calls
        .map(|call| {
            let peer = peer.clone();
            tokio::spawn(async move { peer.call_tool(call).await })
        })
        .collect();
    for call in calls {
        let answer = call.await.unwrap().unwrap();
        assert_eq!(answer.is_error, Some(false), "{answer:?}");
    }
    let (project, _) = on_disk(&path);
    assert!(names.iter().all(|name| has(&project, name)));
}

/// A call that the client gave up stops, and an edit among them is not made.
#[test]
fn a_call_that_was_given_up_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy(dir.path(), LOGISTIC);
    let models = Models::default();
    let call = |tool: ToolName, is_cancelled: bool| {
        let mut call = a_call_of(tool);
        call["projectPath"] = json!(path);
        let arguments = call.as_object().unwrap().clone();
        models
            .call(tool.name(), arguments, &|| is_cancelled)
            .unwrap()
    };
    assert!(!call(ToolName::ReadModel, false).is_error);
    let before = std::fs::read(&path).unwrap();
    for tool in ToolName::ALL {
        let answer = call(tool, true);
        assert_eq!(
            answer.value["cancelled"], true,
            "{tool:?}: {}",
            answer.value
        );
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
