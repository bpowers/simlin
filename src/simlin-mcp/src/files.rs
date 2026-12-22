// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! The file a project is in: read, written back in its own format, and made.
//!
//! Every failure is a sentence for the agent that made the call.

use std::hash::Hasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use simlin_base::datamodel::{Project, Variable, View};
use simlin_formats::ImportWarning;
use simlin_save_check::SaveFormat;

use crate::relationships::generate_relationships;

/// How a project is written in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Xmile,
    Mdl,
    /// Simlin's own JSON, which has `models` at its top level.
    NativeJson,
    /// The JSON of SD-AI, which has `variables`.
    SdaiJson,
}

impl Format {
    /// The format that the extension of `path` names, or `None` where the
    /// contents say which JSON it is. A new file is written by it too, so a file
    /// holds what its extension says.
    pub fn named_by(path: &Path) -> Option<Format> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "stmx" | "xmile" | "xml" => Some(Format::Xmile),
            "mdl" => Some(Format::Mdl),
            _ => None,
        }
    }
}

/// What a file had in it, as a number: the same for the same text, and for any
/// other text another one as far as 64 bits of a hash can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version(u64);

impl Version {
    fn of(bytes: &[u8]) -> Version {
        let mut hasher = std::hash::DefaultHasher::new();
        hasher.write(bytes);
        Version(hasher.finish())
    }
}

/// A project as its file has it.
#[derive(Debug)]
pub struct Opened {
    pub project: Project,
    pub format: Format,
    /// What the file has that the project does not keep, which is gone from the
    /// file once the project is written to it.
    pub not_kept: Option<String>,
}

/// The one path of the file that `path` names, by whatever links and however it is
/// written. An edit is written there, and not over a link to it.
pub fn locate(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|err| cannot_read(path, &err))
}

/// The text of a file, and its version.
pub fn read(path: &Path) -> Result<(String, Version), String> {
    let text = std::fs::read_to_string(path).map_err(|err| cannot_read(path, &err))?;
    let version = Version::of(text.as_bytes());
    Ok((text, version))
}

fn cannot_read(path: &Path, err: &io::Error) -> String {
    let path = path.display();
    match err.kind() {
        io::ErrorKind::NotFound => {
            format!("there is no file at '{path}'; create_model makes one")
        }
        _ => format!("cannot read '{path}': {err}"),
    }
}

/// The project that is in `text`, the contents of the file at `path`.
pub fn parse(path: &Path, text: &str) -> Result<Opened, String> {
    // Some editors of Windows put one before the text, which is no part of any format.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let unreadable = |what: &str, err: &dyn std::fmt::Display| {
        format!("'{}' does not read as {what}: {err}", path.display())
    };
    let mut losses = Vec::new();
    let (mut project, format) = match Format::named_by(path) {
        Some(Format::Xmile) => {
            let (project, warnings) =
                simlin_formats::open_xmile_with_warnings(&mut text.as_bytes())
                    .map_err(|err| unreadable("XMILE", &engine_error(&err)))?;
            losses = warnings;
            (project, Format::Xmile)
        }
        Some(Format::Mdl) => {
            let (project, warnings) = simlin_formats::open_vensim_with_warnings(text)
                .map_err(|err| unreadable("a Vensim model", &engine_error(&err)))?;
            losses = warnings;
            (project, Format::Mdl)
        }
        Some(Format::NativeJson | Format::SdaiJson) | None => {
            let value: serde_json::Value =
                serde_json::from_str(text).map_err(|err| unreadable("JSON", &err))?;
            if value.get("models").is_some() {
                let json: simlin_formats::json::Project =
                    serde_json::from_value(value).map_err(|err| unreadable("Simlin JSON", &err))?;
                (json.into(), Format::NativeJson)
            } else if value.get("variables").is_some() {
                let json: simlin_formats::json_sdai::SdaiModel =
                    serde_json::from_value(value).map_err(|err| unreadable("SD-AI JSON", &err))?;
                (json.into(), Format::SdaiJson)
            } else {
                return Err(format!(
                    "'{}' has no model: JSON has 'models' at its top level (Simlin's own) or \
                     'variables' (SD-AI's)",
                    path.display()
                ));
            }
        }
    };
    ensure_variable_uids(&mut project);
    Ok(Opened {
        project,
        format,
        not_kept: ImportWarning::summary(&losses),
    })
}

/// Write `project` to the file at `path`, which has `version` in it: what of the
/// project its format could not hold.
///
/// A file that someone wrote to in the meantime is left as they wrote it, but for
/// one written in the moment between the look at it and the write.
pub fn save(
    path: &Path,
    project: &Project,
    format: Format,
    version: Version,
) -> Result<Vec<String>, String> {
    let (bytes, degraded) = written(project, format)?;
    if read(path)?.1 != version {
        return Err(format!(
            "'{}' changed while the edit was being made",
            path.display()
        ));
    }
    simlin_formats::io::atomic_write(path, &bytes)
        .map_err(|err| format!("cannot write '{}': {err}", path.display()))?;
    Ok(degraded)
}

/// Make a file at `path` with `project` in it, in the format that its extension
/// names, and the folders it is in. What is there is never written over.
pub fn create(path: &Path, project: &Project) -> Result<(), String> {
    let cannot = |err: io::Error| match err.kind() {
        io::ErrorKind::AlreadyExists if path.exists() => format!(
            "there is a file at '{}' already; edit_model edits it",
            path.display()
        ),
        _ => format!("cannot make '{}': {err}", path.display()),
    };
    let format = Format::named_by(path).unwrap_or(Format::NativeJson);
    let (bytes, _) = written(project, format)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(cannot)?;
    }
    // Of two calls that make one file at once, one is told that it is there.
    let mut file = std::fs::File::create_new(path).map_err(cannot)?;
    file.write_all(&bytes).map_err(|err| {
        let _ = std::fs::remove_file(path);
        cannot(err)
    })
}

/// The text of `project` in `format`, and what the format cannot hold of it: that
/// is in the text as close as the format comes, or left out of it.
fn written(project: &Project, format: Format) -> Result<(Vec<u8>, Vec<String>), String> {
    match format {
        Format::Xmile => {
            let text = simlin_formats::to_xmile(project)
                .map_err(|err| format!("the model cannot be written as XMILE: {err}"))?;
            Ok((text.into_bytes(), Vec::new()))
        }
        Format::Mdl => {
            let (text, warnings) = simlin_formats::to_mdl_with_warnings(project)
                .map_err(|err| format!("the model cannot be written as a Vensim file: {err}"))?;
            let degraded = warnings.into_iter().map(|warning| warning.message);
            Ok((text.into_bytes(), degraded.collect()))
        }
        Format::NativeJson => {
            let project = simlin_formats::json::Project::from(project);
            Ok((json(&project)?, Vec::new()))
        }
        Format::SdaiJson => {
            let mut model = simlin_formats::json_sdai::SdaiModel::from(project);
            // Never those that the file had: they would be of the equations as they
            // were, and an SD-AI evaluator reads the causal graph from them.
            model.relationships = project.models.first().map(|of| {
                let links = simlin_engine::Compilation::new(project, &of.name).links(project);
                let signs = links.into_iter().map(|l| ((l.from, l.to), l.polarity));
                generate_relationships(&signs.collect(), of)
            });
            let changes = simlin_save_check::check_save(project, SaveFormat::SdaiJson)
                .map_err(|err| format!("the model cannot be written as SD-AI JSON: {err}"))?;
            let degraded = changes.into_iter().map(|change| {
                format!("SD-AI JSON cannot hold all of the model: {}", change.reason)
            });
            Ok((json(&model)?, degraded.collect()))
        }
    }
}

fn json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(value)
        .map_err(|err| format!("the model cannot be written as JSON: {err}"))
}

/// An error of a reader, with the name of its code, which a program can match on.
fn engine_error(err: &simlin_base::Error) -> String {
    format!("{} -- {}", err.code, err.reason())
}

/// Give a uid to every variable that has none, as those of SD-AI's files and of
/// old JSON: a loop is named by the uids of its variables. New ones come after
/// those of the model's variables and of all that its diagrams draw.
fn ensure_variable_uids(project: &mut Project) {
    for model in &mut project.models {
        let drawn = model.views.iter().flat_map(|View::StockFlow(view)| {
            view.elements.iter().map(|element| element.get_uid())
        });
        let of_variables = model.variables.iter().filter_map(Variable::get_uid);
        let mut last = drawn.chain(of_variables).max().unwrap_or(0).max(0);
        model.variables.edit_where(
            |var| var.get_uid().is_none(),
            |var| {
                last += 1;
                *var.uid_mut() = Some(last);
            },
        );
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
