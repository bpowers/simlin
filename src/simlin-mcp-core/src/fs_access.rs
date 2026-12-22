// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell

//! Stateless filesystem-backed [`ProjectAccess`], used by the `simlin-mcp`
//! stdio binary and by this crate's own integration tests.
//!
//! Each tool call re-reads the file from disk — this preserves the wire-level semantics of the pre-rmcp
//! `@simlin/mcp` server, where there is no in-memory project cache and
//! every call sees the file's current bytes.
//!
//! It lives here rather than in the binary so the tests and the binary run
//! the SAME impl: `test_support::TestFileSystemAccess` is a type alias for
//! this struct, never a second implementation. A hand-maintained near-copy
//! drifts at exactly the points where this file is non-trivial (the MDL
//! lossiness-warning channel and the SD-AI `relationships` regeneration on
//! save), so a test saving through a copy proves something about a simpler
//! function than the one that ships.
//!
//! `expected_version` is ignored on `save` because there is no shared
//! state to lock against; we always return `0` (the same constant
//! [`ProjectAccess::open`] supplies).
//!
//! An XMILE or Vensim file is read again as it is saved, and changes only
//! where the project was edited (`save_into_xmile`, `save_into_mdl`).
//! Constructs Vensim cannot express are written in their closest
//! representable form.
//! What became of the file otherwise than an agent would take for granted is
//! in [`SaveOutcome::warnings`] and never fails the save.

use std::io;
use std::path::Path;

use simlin_base::datamodel;
use simlin_formats::json as ejson;
use simlin_formats::{Saved, save_into_mdl, save_into_xmile, to_mdl_with_warnings, to_xmile};

use crate::access::{OpenedProject, ProjectAccess, SaveOutcome};
use crate::errors::AccessError;
use crate::open::open_project_with_warnings;
use crate::relationships::generate_relationships;
use crate::types::{
    ErrorOutput, SourceFormat, export_output, export_warnings_to_outputs,
    mdl_export_error_to_output,
};

/// Stateless filesystem-backed `ProjectAccess`.
///
/// Holds no state — construction is free, cloning is free, and there are
/// no concurrency guarantees beyond what the operating system provides
/// for individual `read`/`write` syscalls.
#[derive(Debug, Default, Clone, Copy)]
pub struct FileSystemAccess;

impl FileSystemAccess {
    pub const fn new() -> Self {
        Self
    }
}

impl ProjectAccess for FileSystemAccess {
    async fn open(&self, abs_path: &Path) -> Result<OpenedProject, AccessError> {
        let contents = tokio::fs::read_to_string(abs_path).await.map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                AccessError::NotFound {
                    path: abs_path.to_path_buf(),
                }
            } else {
                AccessError::IoError(e)
            }
        })?;
        let (project, source_format, warning) = open_project_with_warnings(abs_path, &contents)?;
        Ok(OpenedProject {
            project,
            source_format,
            version: 0,
            warnings: warning.into_iter().collect(),
        })
    }

    async fn save(
        &self,
        abs_path: &Path,
        project: &datamodel::Project,
        format: SourceFormat,
        _expected_version: Option<u64>,
    ) -> Result<SaveOutcome, AccessError> {
        let (bytes, warnings) = saved_over(abs_path, project, format).await?;
        simlin_formats::io::atomic_write(abs_path, &bytes).map_err(AccessError::WriteError)?;
        Ok(SaveOutcome {
            version: 0,
            warnings,
        })
    }

    async fn preview(
        &self,
        abs_path: &Path,
        project: &datamodel::Project,
        format: SourceFormat,
    ) -> Result<Vec<ErrorOutput>, AccessError> {
        let (_, warnings) = saved_over(abs_path, project, format).await?;
        Ok(warnings)
    }

    async fn create(
        &self,
        abs_path: &Path,
        project: &datamodel::Project,
        format: SourceFormat,
    ) -> Result<(), AccessError> {
        // tokio::fs::try_exists distinguishes "file is missing" from
        // "permission denied", which a plain metadata() call cannot.
        let exists = tokio::fs::try_exists(abs_path)
            .await
            .map_err(AccessError::WriteError)?;
        if exists {
            return Err(AccessError::WriteError(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("file already exists: {}", abs_path.display()),
            )));
        }

        if let Some(parent) = abs_path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(AccessError::WriteError)?;
        }

        // `create` has no warnings channel: the only production caller
        // (`tools::create_model`) writes an empty project, which no writer
        // degrades. A caller that reaches `create` directly with a
        // populated project would lose MDL lossiness warnings here; use
        // `save` for that.
        let (bytes, _warnings) = serialize_project(project, format, None)?;
        simlin_formats::io::atomic_write(abs_path, &bytes).map_err(AccessError::WriteError)?;
        Ok(())
    }
}

/// The bytes a save of `project` over the file at `abs_path` leaves there, and
/// what is to be said of them.
async fn saved_over(
    abs_path: &Path,
    project: &datamodel::Project,
    format: SourceFormat,
) -> Result<(Vec<u8>, Vec<ErrorOutput>), AccessError> {
    let original = match tokio::fs::read(abs_path).await {
        // A file that is no text is none the project can have been opened from.
        Ok(bytes) => Some(String::from_utf8(bytes).unwrap_or_default()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(AccessError::IoError(e)),
    };
    serialize_project(project, format, original.as_deref())
}

/// Serialise `project` to bytes in the requested `format`, and say what is to be
/// said of them. `original` is the file they replace, which an XMILE or a Vensim
/// project is saved into.
///
/// SdaiJson outputs include a derived `relationships` field computed
/// from the model's causal links and their polarities, and never what was on
/// disk.  Preserving
/// stale relationships from the source file would leave the SD-AI
/// conformance evaluator reading a causal graph that no longer matches
/// the model's equations.
fn serialize_project(
    project: &datamodel::Project,
    format: SourceFormat,
    original: Option<&str>,
) -> Result<(Vec<u8>, Vec<ErrorOutput>), AccessError> {
    match format {
        SourceFormat::Xmile | SourceFormat::Mdl => {
            let is_mdl = format == SourceFormat::Mdl;
            let what = if is_mdl { "MDL" } else { "XMILE" };
            let saved = saved_text(project, is_mdl, original).map_err(|e| match is_mdl {
                // The writer's structural impossibilities (more than one non-macro
                // model, an ordinary Module variable): the edit is refused, naming the
                // violated invariant, because the alternative is corrupt Vensim text.
                true => AccessError::Validation {
                    errors: vec![mdl_export_error_to_output(project, &e)],
                },
                false => AccessError::ParseError(anyhow::anyhow!(
                    "failed to serialize XMILE: {}",
                    crate::errors::engine_error_text(&e)
                )),
            })?;
            let anew = saved.written_anew.iter();
            let mut said: Vec<ErrorOutput> =
                anew.map(|why| export_output(project, what, why)).collect();
            said.extend(export_warnings_to_outputs(project, what, &saved.warnings));
            Ok((saved.text.into_bytes(), said))
        }
        SourceFormat::NativeJson => {
            let json_project = ejson::Project::from(project);
            let bytes = serde_json::to_vec_pretty(&json_project).map_err(|e| {
                AccessError::ParseError(anyhow::anyhow!("failed to serialize JSON: {e}"))
            })?;
            Ok((bytes, Vec::new()))
        }
        SourceFormat::SdaiJson => {
            let mut sdai_model = simlin_formats::json_sdai::SdaiModel::from(project);
            // Preserve the existing simlin-mcp semantic: relationships are
            // generated from the post-edit model's links, each with the sign it
            // has in a run of it, not preserved from whatever was in the source
            // file.  A project without a model has
            // none, which the SD-AI conformance evaluator expects to be
            // regenerated independently.
            if let Some(model) = project.models.first() {
                let links = simlin_engine::Compilation::new(project, &model.name)
                    .links(project)
                    .into_iter()
                    .map(|link| ((link.from, link.to), link.polarity))
                    .collect();
                sdai_model.relationships = Some(generate_relationships(&links, model));
            }
            let bytes = serde_json::to_vec_pretty(&sdai_model).map_err(|e| {
                AccessError::ParseError(anyhow::anyhow!("failed to serialize SD-AI JSON: {e}"))
            })?;
            Ok((bytes, Vec::new()))
        }
    }
}

/// `project` as the text of a Vensim or an XMILE file: `original` with the edits made in
/// it, or the project alone where no file is there. A Vensim file is opened without the
/// files it reads data from (`open_project`), and so is saved without them.
fn saved_text(
    project: &datamodel::Project,
    is_mdl: bool,
    original: Option<&str>,
) -> simlin_base::Result<Saved> {
    let (text, warnings) = match (is_mdl, original) {
        (true, Some(original)) => return save_into_mdl(original, project, None),
        (false, Some(original)) => return save_into_xmile(original, project),
        (true, None) => to_mdl_with_warnings(project)?,
        (false, None) => (to_xmile(project)?, Vec::new()),
    };
    Ok(Saved {
        text,
        warnings,
        written_anew: None,
    })
}
