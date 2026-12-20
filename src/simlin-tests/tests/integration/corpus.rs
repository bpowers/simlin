// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The model files under `test/`, which other tools wrote and people made.

use std::path::PathBuf;

use simlin_base::datamodel::Project;
use simlin_formats::FilesystemDataProvider;

/// Model files that the corpus has had since the sweeps that break its models
/// made their lists. They come last: where a model is broken goes by its place, and
/// one more in the middle would have every other after it broken elsewhere. Add
/// one at the end.
const ADDED: [&str; 1] = ["test/conveyors/depreciate.stmx"];

/// Every model file under `test/`, sorted but for those that are [`ADDED`], by
/// its path from the checkout's root.
pub fn corpus() -> Vec<String> {
    let root = std::path::PathBuf::from("../..");
    let mut files = Vec::new();
    let mut dirs = vec![root.join("test")];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let model = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["mdl", "xmile", "stmx", "itmx"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            });
            if path.is_dir() {
                dirs.push(path);
            } else if model && let Ok(relative) = path.strip_prefix(&root) {
                files.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    files.sort();
    files.sort_by_key(|file| ADDED.iter().position(|added| file == added));
    files
}

/// A corpus model, with the data files beside it; `None` for a file no reader
/// reads.
pub fn open(path: &str) -> Option<Project> {
    let file = PathBuf::from("../..").join(path);
    let bytes = std::fs::read(&file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    if path.ends_with(".txt") {
        let model = simlin_formats::systems::parse(&text).ok()?;
        simlin_formats::systems::translate::translate(&model, 5).ok()
    } else if path.to_lowercase().ends_with(".mdl") {
        let provider = FilesystemDataProvider::new(file.parent()?);
        simlin_formats::open_vensim_with_data(&text, Some(&provider)).ok()
    } else {
        simlin_formats::open_xmile(&mut text.as_bytes()).ok()
    }
}
