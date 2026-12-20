// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! Async `ReadModel` library function.
//!
//! Loads a project via [`ProjectAccess`] and returns a snapshot enriched
//! with the engine's loop-dominance analysis.  All I/O is delegated to
//! the access impl.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use simlin_formats::json;

use crate::access::ProjectAccess;
use crate::errors::AccessError;
use crate::open::resolve_model_name;
use crate::types::{ErrorOutput, LoopsOutput, model_snapshot};

/// Input for the `ReadModel` tool.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadModelInput {
    /// Absolute or relative path to the model file (XMILE .stmx/.xmile,
    /// Vensim .mdl, or Simlin .simlin JSON).
    pub project_path: String,

    /// Name of the model within the project to analyse.
    /// Defaults to "main" when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
}

/// Output from the `ReadModel` tool.
///
/// `errors` is `Vec` rather than `Option<Vec>` so the field's presence in
/// memory is easy to test; the `skip_serializing_if = "Vec::is_empty"`
/// attribute keeps the wire shape identical to the pre-refactor binary.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadModelOutput {
    pub model: json::Model,
    #[serde(flatten)]
    pub loops: LoopsOutput,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorOutput>,
    /// Non-fatal diagnostics scoped to the requested model.  Before them, what
    /// the file holds that the project does not keep (the message carries an
    /// `import:` prefix).  Empty (and elided from JSON) when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ErrorOutput>,
}

/// Read a model and return its JSON snapshot.
///
/// Reads bytes via `access.open(...)`, parses, runs diagnostics, and
/// produces the same wire-shape output the existing binary emits.  When
/// the model has no errors, the `errors` field is empty (and serde
/// elides it from JSON output via `skip_serializing_if`).  Diagnostics
/// are scoped to the requested model so errors in sibling models in a
/// multi-model project do not bleed through.
pub async fn read_model<A: ProjectAccess>(
    access: &A,
    input: ReadModelInput,
) -> Result<ReadModelOutput, AccessError> {
    let path = Path::new(&input.project_path);
    let opened = access.open(path).await?;
    let project = opened.project;

    let requested_name = input.model_name.as_deref().unwrap_or("main");
    let model_name = resolve_model_name(&project, requested_name);

    // The loops of a run are a part of the answer, so where they have no scores (a
    // model with a conveyor or a queue) the warnings say so (GH #662).
    let mut diagnostics = simlin_engine::simulation::diagnostics(&project);
    diagnostics.extend(simlin_engine::simulation::loop_advice(&project));

    let (errors, model_warnings) = format_model_diagnostics(&diagnostics, &project, model_name);
    let mut warnings = opened.warnings;
    warnings.extend(model_warnings);

    let model = model_snapshot(&project, model_name)?;
    Ok(ReadModelOutput {
        model,
        loops: LoopsOutput::of(&project, model_name),
        errors,
        warnings,
    })
}

/// Partition the collected diagnostics into model-scoped `(errors, warnings)`.
///
/// Both lists keep only the diagnostics relevant to `model_name` (project-level
/// diagnostics with no model name still surface), so a client reading one model
/// of a multi-model project is not confused by sibling-model noise.  Splitting
/// by severity lets the caller present hard errors and advisory warnings (e.g.
/// the LTM auto-flip-to-discovery notice, GH #662) in distinct output fields.
///
/// pattern: Functional Core -- pure over its inputs (no I/O).
fn format_model_diagnostics(
    diagnostics: &[simlin_engine::db::Diagnostic],
    project: &simlin_base::datamodel::Project,
    model_name: &str,
) -> (Vec<ErrorOutput>, Vec<ErrorOutput>) {
    use simlin_engine::db::DiagnosticSeverity;
    let collect = |severity: DiagnosticSeverity| -> Vec<ErrorOutput> {
        let matching: Vec<&simlin_engine::db::Diagnostic> = diagnostics
            .iter()
            .filter(|d| d.severity == severity)
            .collect();
        if matching.is_empty() {
            return vec![];
        }
        simlin_engine::errors::collect_formatted_errors(matching, project)
            .errors
            .iter()
            .filter(|e| e.model_name.as_ref().is_none_or(|name| name == model_name))
            .map(ErrorOutput::from)
            .collect()
    };
    (
        collect(DiagnosticSeverity::Error),
        collect(DiagnosticSeverity::Warning),
    )
}
