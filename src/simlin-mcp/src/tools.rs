// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! The tools as an MCP client is told of them: those of the catalog
//! (`simlin-tools`), each of which is about a model in a file here, and
//! `create_model`, which makes a file.

use std::sync::{Arc, LazyLock};

use rmcp::handler::server::common::schema_for_type;
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde_json::{Map, Value, json};
use simlin_tools::{ToolEffect, ToolName, catalog_json};

use crate::create_model::CreateModelInput;

pub const CREATE_MODEL: &str = "create_model";

/// What a call of the catalog's tools has besides the tool's own input.
pub const PROJECT_PATH: &str = "projectPath";
pub const MODEL_NAME: &str = "modelName";

/// What an answer has besides the tool's own where there is something to say of the
/// file.
pub const FILE_WARNINGS: &str = "fileWarnings";

/// Every tool, in the order a client lists them.
pub static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    let catalog: Value = serde_json::from_str(catalog_json()).expect("the catalog is JSON");
    let entries = catalog["tools"].as_array().expect("the catalog has tools");
    let of_catalog = entries.iter().map(of_catalog);
    of_catalog.chain([create_model()]).collect()
});

fn of_catalog(entry: &Value) -> Tool {
    let name = entry["name"].as_str().expect("a tool has a name");
    let tool = ToolName::from_name(name).expect("the catalog has the tools there are");
    let own = entry["description"]
        .as_str()
        .expect("and says what it does");
    let description = match of_the_file(tool) {
        Some(more) => format!("{own} {more}"),
        None => own.to_string(),
    };
    let input = entry["inputSchema"].as_object().expect("and what it takes");
    let is_read = tool.effect() == ToolEffect::Read;
    let hints = ToolAnnotations::new().read_only(is_read).open_world(false);
    // The answers' schemas are left out: they are three times as long as the inputs',
    // and a client that checks an answer by its schema would fail every refusal.
    Tool::new(tool.name(), description, Arc::new(in_a_file(input))).with_annotations(
        // An edit can delete, which is the one thing a hint is for.
        if is_read {
            hints
        } else {
            hints.destructive(true)
        },
    )
}

/// What a tool says of the file besides what the catalog says of the model.
fn of_the_file(tool: ToolName) -> Option<&'static str> {
    match tool {
        ToolName::ReadModel => Some(
            "`fileWarnings` is what the file has that changes how it runs or is drawn and that \
             Simlin does not keep: an edit writes the file without it. Comments, and what Simlin \
             does not know of the format, are not kept either, and are not listed.",
        ),
        ToolName::EditModel => Some(
            "A made edit is written to the file, in the file's own format, and there is no undo: \
             `fileWarnings` is what the file had that is gone from it, and what the format cannot \
             hold of the model.",
        ),
        ToolName::ReadVariables
        | ToolName::FindVariables
        | ToolName::RunExperiment
        | ToolName::ReadBehavior
        | ToolName::ListRuns
        | ToolName::AnalyzeLoops
        | ToolName::RunTests
        | ToolName::VerifyFindings => None,
    }
}

/// A tool's input with the file and the model that the call is about, which come
/// first.
fn in_a_file(input: &JsonObject) -> JsonObject {
    let mut properties = Map::new();
    properties.insert(
        PROJECT_PATH.to_string(),
        json!({
            "type": "string",
            "description": "The model's file: XMILE (.stmx, .xmile, .xml), Vensim (.mdl), or \
                            Simlin's or SD-AI's JSON (.sd.json, .json).",
        }),
    );
    properties.insert(
        MODEL_NAME.to_string(),
        json!({
            "type": "string",
            "description": "The model to work on, where the file has several: the main one, if \
                            left out.",
        }),
    );
    let mut required = vec![json!(PROJECT_PATH)];
    if let Some(own) = input.get("properties").and_then(Value::as_object) {
        properties.extend(own.clone());
    }
    if let Some(own) = input.get("required").and_then(Value::as_array) {
        required.extend(own.iter().cloned());
    }
    let mut input = input.clone();
    // They are the tool's own for its host, and the description is a tool's here.
    input.remove("title");
    input.remove("description");
    input.insert("properties".to_string(), properties.into());
    input.insert("required".to_string(), required.into());
    input
}

fn create_model() -> Tool {
    let description = "Makes a file with a model in it that is empty but for the times it runs \
                       from and to, and answers as read_model does, so edit_model can go on from \
                       there. A file that is there already is left alone.";
    let hints = ToolAnnotations::new().read_only(false);
    Tool::new(
        CREATE_MODEL,
        description,
        schema_for_type::<CreateModelInput>(),
    )
    .with_annotations(hints.destructive(false).open_world(false))
}
