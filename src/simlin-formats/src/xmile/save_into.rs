// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project saved into the XMILE file it was opened from ([`save_into`]).

use simlin_base::common::Result;
use simlin_base::datamodel::Project;

use super::{merge, project_from_xml, project_to_xmile, unread};
use crate::mdl::ExportWarning;
use crate::renames::renames;
use crate::saved::Saved;

/// How often a result that does not read back as the project is edited again.
const PASSES: usize = 3;

/// `project` written into `original`, the text of the file it was opened from.
///
/// The text that is returned differs from `original` where the project was
/// edited, and nowhere else (`merge`); it is `original` when nothing was. It is
/// read back before it is returned, and holds what a file written from the
/// project alone would: when it does not, or `original` is no XMILE, the project
/// is written alone, and [`Saved::written_anew`] says so.
pub fn save_into(original: &str, project: &Project) -> Result<Saved> {
    let alone = project_to_xmile(project)?;
    let as_it_is = |text: String| Saved {
        text,
        warnings: Vec::new(),
        written_anew: None,
    };
    let anew = |why: &str| {
        let losses = unread::unread_content(original.as_bytes());
        Ok(Saved::anew(alone.clone(), Vec::new(), why, &losses))
    };

    let Ok(before) = project_from_xml(original.as_bytes()) else {
        return anew("what it held is not a model that Simlin reads");
    };
    let was = project_to_xmile(&before)?;
    if was == alone {
        return Ok(as_it_is(original.to_string()));
    }
    // The edited model as a file holds it, which is what the result is read back
    // as: a name as the reader spells it, the variables in its order.
    let Ok(after) = project_from_xml(alone.as_bytes()) else {
        return anew("the model it now holds does not read back");
    };
    let is = project_to_xmile(&after)?;
    if was == is {
        return Ok(as_it_is(original.to_string()));
    }
    // What an edit leaves as it was may read otherwise next to what it changed: a
    // pipe that ends in a stock's middle ends at its side, until the stock is
    // gone. So the result is read back, and what is not yet as it should be is
    // edited in its turn.
    let (mut text, mut was, mut before) = (original.to_string(), was, before);
    let mut said = Vec::new();
    if before.ai_information.is_some() {
        said.push(
            "the file's AI information is signed for the model as it was before this edit"
                .to_string(),
        );
    }
    for _ in 0..PASSES {
        let edited = merge::Edited {
            before: &before,
            after: project,
            renames: &renames(&before, &after),
        };
        let Some((merged, more)) = merge::merged(&text, &was, &is, &edited) else {
            break;
        };
        text = merged;
        said.extend(more);
        let Ok(read_back) = project_from_xml(text.as_bytes()) else {
            break;
        };
        before = read_back;
        was = project_to_xmile(&before)?;
        if says_the_same(&was, &is) {
            return Ok(Saved {
                text,
                warnings: said.into_iter().map(ExportWarning::new).collect(),
                written_anew: None,
            });
        }
    }
    anew("the edit could not be made in it as it stood")
}

/// Whether two of the writer's texts are one, but for the last digits of where
/// something is drawn. The file gives the corner of a box that it gives a size
/// (`merge`), and no corner may have its middle at exactly the place it was put.
fn says_the_same(was: &str, is: &str) -> bool {
    let was: Vec<&str> = was.split('"').collect();
    let is: Vec<&str> = is.split('"').collect();
    let is_near = |at: usize| {
        let is_place = at > 0 && [" x=", " y="].iter().any(|name| is[at - 1].ends_with(name));
        let numbers = (was[at].parse::<f64>(), is[at].parse::<f64>());
        is_place && matches!(numbers, (Ok(was), Ok(is)) if (was - is).abs() < 1e-9)
    };
    was.len() == is.len() && (0..is.len()).all(|at| was[at] == is[at] || is_near(at))
}
