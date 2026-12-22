// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project saved into the Vensim file it was opened from ([`save_into`]).

use simlin_base::common::Result;
use simlin_base::datamodel::Project;

use super::convert::convert_mdl_reporting;
use super::merge::{Text, edits, edits_of_dimensions, has_unread_sketch};
use super::names::Names;
use super::source::Source;
use super::writer::ExportWarning;
use super::{parse_mdl_with_data, project_to_mdl_with_warnings};
use crate::data_provider::DataProvider;
use crate::edits::{Edit, with_edits};
use crate::renames::renames;
use crate::saved::Saved;

/// How often a result that does not read back as the project is edited again.
const PASSES: usize = 5;

/// What is said where the project is drawn otherwise than when the file was opened, and
/// the file's sketch is one that the reader passes over.
const UNREAD_SKETCH: &str = "the diagram in the file is of an old version of Vensim that Simlin \
                             does not read, and stays as it was; the diagram drawn here is not saved";

/// `project` written into `original`, the text of the file it was opened from.
///
/// The text that is returned differs from `original` where the project was edited,
/// and nowhere else; it is `original` when nothing was. It is read back before it is
/// returned, and holds what a file written from the project alone would: where that is
/// not so, or `original` is no Vensim file, the project is written alone, and
/// [`Saved::written_anew`] says so. `data` is what the file was opened with, for the
/// references it holds to other files.
pub fn save_into(
    original: &str,
    project: &Project,
    data: Option<&dyn DataProvider>,
) -> Result<Saved> {
    // What no Vensim file can hold is refused, whatever this one holds.
    let (alone, warnings) = project_to_mdl_with_warnings(project)?;
    let read = |text: &str| Read::of(text, data);
    let anew = |why: &str| {
        let losses = convert_mdl_reporting(original, data).map_or(Vec::new(), |read| read.1);
        Ok(Saved::anew(alone.clone(), warnings.clone(), why, &losses))
    };
    let Some(file) = read(original) else {
        return anew("what it held is not a model that Simlin reads");
    };
    // The edited model as a file holds it: a pipe ends at the side of a stock, and a flow
    // of no stock is an auxiliary.
    let Some(goal) = read(&alone) else {
        return anew("the model it now holds does not read back");
    };
    // What the writer says of the file as it was is known since it was opened.
    let known = &file.warnings;
    let mut said: Vec<ExportWarning> = Vec::new();
    let line_end = ["\r\n", "\n", "\r"]
        .into_iter()
        .find(|end| original.contains(end));
    let edited = |text: &str, mut edits: Vec<Edit>| {
        for (_, new) in &mut edits {
            *new = new
                .replace("\r\n", "\n")
                .replace('\n', line_end.unwrap_or("\n"));
        }
        with_edits(text, edits)
    };
    let mut text = original.to_string();
    if file.written.text != goal.written.text {
        let renames = renames(&file.project, project);
        let names = Names::between(&file.written.entries, &goal.written.entries, &renames);
        let Some(source) = Source::read(original) else {
            return anew("what it held is not a model that Simlin reads");
        };
        let (named, left) = names.in_file(&source);
        said.extend(left);
        // The dimensions go with the names where the file can be read so, and what else is
        // to be done is seen by what it says then. A name can be in one that is not written
        // out, as `(A1-A3)` has `A2`.
        let with_dimensions = |text: &str| {
            let (source, now) = (Source::read(text)?, read(text));
            let was = now.as_ref().unwrap_or(&file);
            let edits = edits_of_dimensions(&source, &was.written, &goal.written)?;
            Some(edited(text, edits))
        };
        let of_both = with_dimensions(&named);
        let tries = [of_both, Some(named), with_dimensions(original)];
        let mut tries = tries.into_iter().flatten();
        if let Some(first) = tries.find(|text| read(text).is_some()) {
            text = first;
        }
    }
    for pass in 0..=PASSES {
        let (Some(now), Some(source)) = (read(&text), Source::read(&text)) else {
            break;
        };
        let is_drawn = !has_unread_sketch(&source);
        if now.is_as(&goal, is_drawn) {
            said.extend(warnings.into_iter().filter(|new| !known.contains(new)));
            if !is_drawn && !file.written.draws_as(&goal.written) {
                said.push(ExportWarning::new(UNREAD_SKETCH.to_string()));
            }
            return Ok(Saved {
                text,
                warnings: said,
                written_anew: None,
            });
        }
        let Some((edits, more)) = edits(&source, &now.written, &goal.written, pass > 0) else {
            break;
        };
        said.extend(more);
        text = edited(&text, edits);
    }
    anew("the edit could not be made in it as it stood")
}

/// The project that a text holds, and what the writer makes of that and says of it.
struct Read {
    project: Project,
    written: Text,
    warnings: Vec<ExportWarning>,
}

impl Read {
    fn of(text: &str, data: Option<&dyn DataProvider>) -> Option<Read> {
        let project = parse_mdl_with_data(text, data).ok()?;
        let (written, warnings) = project_to_mdl_with_warnings(&project).ok()?;
        Some(Read {
            project,
            written: Text::of(written)?,
            warnings,
        })
    }

    /// Whether the two are the same model, and drawn the same where `is_drawn`.
    fn is_as(&self, other: &Read, is_drawn: bool) -> bool {
        // Which of two dimensions with the same elements comes first can be all that says
        // whose numbers they have.
        let dimensions = |read: &Read| {
            let mut all = read.project.dimensions.clone();
            all.sort_by(|a, b| a.name.cmp(&b.name));
            all
        };
        self.written.says(&other.written, is_drawn) && dimensions(self) == dimensions(other)
    }
}
