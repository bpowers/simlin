// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a save into a file gives ([`Saved`]).

use crate::ImportWarning;
use crate::mdl::ExportWarning;

/// A project written into the file it was opened from, which differs from what
/// it was only where the project was edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// The whole text of the file.
    pub text: String,
    /// What a person should know of the text.
    pub warnings: Vec<ExportWarning>,
    /// Why the text is not the file's with the edits made in it but one written
    /// from the project alone, and what that leaves out; None when it is.
    pub written_anew: Option<String>,
}

impl Saved {
    /// `text`, written from the project alone because of `why`, in the place of
    /// a file that held what `losses` say.
    pub(crate) fn anew(
        text: String,
        warnings: Vec<ExportWarning>,
        why: &str,
        losses: &[ImportWarning],
    ) -> Saved {
        let lost = ImportWarning::summary(losses).map_or(String::new(), |lost| format!("; {lost}"));
        Saved {
            text,
            warnings,
            written_anew: Some(format!("the file was written anew, because {why}{lost}")),
        }
    }
}
