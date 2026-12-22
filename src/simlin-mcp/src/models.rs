// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! The files a client has asked about, and what each call of a tool does with one.
//!
//! The file is the model: each call looks at what is in it first, and an edit is
//! written to it before the call answers. What was read of it is kept for the next
//! call as long as the file has the same in it, which the whole of an agent's work
//! on it is of: the ids that its answers gave out, what it read last, its runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use simlin_base::datamodel::Project;
use simlin_tools::{Session, ToolName, Workspace};

use crate::create_model;
use crate::files::{self, Opened, Version};
use crate::tools::{CREATE_MODEL, FILE_WARNINGS, MODEL_NAME, PROJECT_PATH};

/// A tool's answer, or why there is none (`is_error`), for the agent to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub value: Value,
    pub is_error: bool,
}

impl Answer {
    /// In the one shape of every tool's refusal (the catalog's `refusalSchema`).
    fn refusal(reason: impl std::fmt::Display) -> Answer {
        Answer {
            value: json!({ "error": reason.to_string() }),
            is_error: true,
        }
    }
}

/// Every file that has been asked about, by its own path, whatever a call names it
/// by.
///
/// The calls of one file wait for each other, so an edit is made of what the call
/// read and no other edit is lost. Those of two files do not.
#[derive(Default)]
pub struct Models {
    files: Mutex<HashMap<PathBuf, Arc<Mutex<File>>>>,
}

/// What is known of one file.
#[derive(Default)]
struct File {
    opened: Option<(Version, Opened)>,
    /// How many times the file was parsed: what a session tells contents apart by.
    revision: u64,
    /// The agent's work on each of the project's models, by the model's name.
    sessions: HashMap<String, Session>,
}

// A lock that a panic left behind is not asked about: the release build ends where
// a panic is, and a test should.
const UNPOISONED: &str = "no call panicked";

impl Models {
    /// The answer to a call of `tool`, or `None` where there is no such tool.
    ///
    /// It reads files and works for as long as the tool does, so it is called where
    /// that holds nothing up. `cancelled` says that nobody waits for it any more.
    pub fn call(
        &self,
        tool: &str,
        arguments: Map<String, Value>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Option<Answer> {
        let answer = if tool == CREATE_MODEL {
            self.create(arguments, cancelled)
        } else {
            self.call_of_catalog(ToolName::from_name(tool)?, arguments, cancelled)
        };
        Some(answer.unwrap_or_else(Answer::refusal))
    }

    fn call_of_catalog(
        &self,
        tool: ToolName,
        mut arguments: Map<String, Value>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer, String> {
        let path = text(&mut arguments, PROJECT_PATH)?
            .ok_or_else(|| format!("give the path of the model's file as '{PROJECT_PATH}'"))?;
        let model = text(&mut arguments, MODEL_NAME)?;
        let input = Value::Object(arguments).to_string();
        self.work(Path::new(&path), model.as_deref(), tool, &input, cancelled)
    }

    /// Makes a file with an empty model in it and reads it, so the agent can go on
    /// to edit it.
    fn create(
        &self,
        arguments: Map<String, Value>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer, String> {
        let (path, project) = create_model::project_of(arguments)?;
        files::create(&path, &project)?;
        self.work(&path, None, ToolName::ReadModel, "{}", cancelled)
    }

    fn work(
        &self,
        path: &Path,
        model: Option<&str>,
        tool: ToolName,
        input: &str,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer, String> {
        let own = files::locate(path)?;
        let file = {
            let mut files = self.files.lock().expect(UNPOISONED);
            Arc::clone(files.entry(own.clone()).or_default())
        };
        let mut file = file.lock().expect(UNPOISONED);
        let (text, version) = files::read(&own)?;
        if file.opened.as_ref().is_none_or(|(had, _)| *had != version) {
            // By the name the call has for it, whose extension says its format.
            file.opened = Some((version, files::parse(path, &text)?));
            file.revision += 1;
        }
        file.call(&own, model, tool, input, cancelled)
    }
}

impl File {
    /// The answer of the session of `model`, with an edit it made written to the
    /// file at `path`, which has in it what was opened.
    fn call(
        &mut self,
        path: &Path,
        model: Option<&str>,
        tool: ToolName,
        input: &str,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer, String> {
        let (version, opened) = self.opened.as_ref().expect("the file was opened");
        let model = model_name(&opened.project, model);
        let session = self
            .sessions
            .entry(model.to_string())
            .or_insert_with(|| Session::new(model));
        let workspace = Workspace {
            project: &opened.project,
            revision: self.revision,
            waiting: None,
            cancelled: Some(cancelled),
        };
        let output = session
            .call(workspace, tool.name(), input)
            .expect("a tool of the catalog");

        let is_told_of_the_file = output.edited.is_some() || tool == ToolName::ReadModel;
        let mut warnings: Vec<String> = Vec::new();
        warnings.extend(opened.not_kept.clone().filter(|_| is_told_of_the_file));
        if let Some(project) = output.edited {
            let saved = files::save(path, &project, opened.format, *version);
            // The session holds what it changed as read by now, so an edit of the
            // same is refused until the model is read again.
            warnings.extend(saved.map_err(|why| {
                format!("the edit was not made, since {why}; read_model again before another")
            })?);
            // The model is what the file has now, which can be other than what was
            // given it: the next call reads it.
            self.opened = None;
        }

        let mut value: Value = serde_json::from_str(&output.json).expect("an answer is JSON");
        if let Some(answer) = value.as_object_mut()
            && !warnings.is_empty()
        {
            answer.insert(FILE_WARNINGS.to_string(), json!(warnings));
        }
        Ok(Answer {
            value,
            is_error: output.is_error,
        })
    }
}

/// The model that a call is about, by the name that the project has for it: a call
/// that names none and one that names the main model have one session.
fn model_name<'a>(project: &'a Project, asked: Option<&'a str>) -> &'a str {
    match asked {
        None | Some("main") => project.default_model_name(),
        Some(name) => project.get_model(name).map_or(name, |m| &m.name),
    }
}

/// Takes the text `name` out of a call's arguments, if it has one.
fn text(arguments: &mut Map<String, Value>, name: &str) -> Result<Option<String>, String> {
    match arguments.remove(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(format!("'{name}' has to be a text, and is {other}")),
    }
}
