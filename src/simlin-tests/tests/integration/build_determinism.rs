// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Everything the engine hands a host is a function of the file.
//!
//! A model file is opened twice in one process and every artifact is built
//! from each open. Two `HashMap`s of the same contents iterate in different
//! orders within a process (each takes its own `RandomState`), so an artifact
//! that differs between the two builds took its order from a map.
//!
//! The artifacts are the import warnings, the protobuf, JSON, XMILE and MDL
//! saves, the diagnostics as hosts format them, what each variable reads, the
//! results as TSV, and the links and the loops. One listed in [`artifacts`] is
//! covered; a surface added to the engine is not until it is listed there.

use std::collections::BTreeMap;
use std::fs;
use std::io::BufReader;

use simlin_base::datamodel::Project;
use simlin_engine::loops;
use simlin_engine::{Compilation, reads};
use simlin_formats::buffa::Message;

use crate::corpus::corpus;

/// Loop analysis runs the model and searches its loops, so only files up to this size
/// take it.
const LOOP_ANALYSIS_MAX_BYTES: usize = 20 * 1024;

fn open(path: &str, bytes: &[u8]) -> Option<(Project, Vec<String>)> {
    let (project, warnings) = if path.to_ascii_lowercase().ends_with(".mdl") {
        simlin_formats::open_vensim_with_warnings(std::str::from_utf8(bytes).ok()?).ok()?
    } else {
        simlin_formats::open_xmile_with_warnings(&mut BufReader::new(bytes)).ok()?
    };
    Some((project, warnings.into_iter().map(|w| w.message).collect()))
}

/// Every artifact built from one open of a file, each as bytes, by name.
/// `None` for a file that does not open.
fn artifacts(path: &str, bytes: &[u8]) -> Option<BTreeMap<&'static str, Vec<u8>>> {
    let (project, warnings) = open(path, bytes)?;
    let mut out: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
    out.insert("import warnings", warnings.join("\n").into_bytes());
    if let Ok(stored) = simlin_formats::serde::serialize(&project) {
        out.insert("protobuf", stored.encode_to_vec());
    }
    let json: simlin_formats::json::Project = project.clone().into();
    if let Ok(json) = serde_json::to_vec(&json) {
        out.insert("json", json);
    }
    if let Ok(text) = simlin_formats::to_xmile(&project) {
        out.insert("xmile", text.into_bytes());
    }
    if let Ok((text, warnings)) = simlin_formats::compat::to_mdl_with_warnings(&project) {
        out.insert("mdl", text.into_bytes());
        out.insert(
            "mdl export warnings",
            warnings
                .iter()
                .map(|w| format!("{w:?}"))
                .collect::<Vec<_>>()
                .join("\n")
                .into_bytes(),
        );
    }

    let main = if project.models.iter().any(|m| m.name == "main") {
        "main".to_string()
    } else {
        project.models.first().map(|m| m.name.clone())?
    };
    let lines = |lines: Vec<String>| lines.join("\n").into_bytes();
    let compilation = Compilation::new(&project, &main);
    let formatted = simlin_engine::errors::collect_formatted_errors(
        compilation.diagnostics(&project),
        &project,
    );
    out.insert(
        "diagnostics",
        lines(formatted.errors.iter().map(|e| format!("{e:?}")).collect()),
    );
    out.insert(
        "reads",
        format!("{:?}", reads(&project, &main)).into_bytes(),
    );

    if let Ok(simulation) = compilation.simulation()
        && let Ok(mut run) = simulation.run()
        && run.run_to_end().is_ok()
    {
        if bytes.len() <= LOOP_ANALYSIS_MAX_BYTES {
            let links = loops::links_of(&run.history()).map(|of| of.links);
            let links = links.unwrap_or_default();
            out.insert(
                "links",
                lines(links.iter().map(|l| format!("{l:?}")).collect()),
            );
            let found = loops::analyze(&compilation, None).list();
            let told = found.loops.iter().map(|l| format!("{l:?}")).collect();
            out.insert("loop analysis", lines(told));
        }
        let mut tsv = Vec::new();
        if run.into_results().write_tsv(&mut tsv, None).is_ok() {
            out.insert("results tsv", tsv);
        }
    }
    Some(out)
}

/// The artifacts that differ between two builds of `path`; `None` for a file
/// that does not open.
fn differing_artifacts(path: &str) -> Option<Vec<&'static str>> {
    let bytes = fs::read(format!("../../{path}")).ok()?;
    let first = artifacts(path, &bytes)?;
    let second = artifacts(path, &bytes)?;
    let mut names: Vec<&'static str> = first
        .iter()
        .filter(|(name, bytes)| second.get(*name) != Some(*bytes))
        .map(|(name, _)| *name)
        .collect();
    names.extend(second.keys().filter(|name| !first.contains_key(*name)));
    Some(names)
}

/// A scalar model, a model of modules and an arrayed one, each with enough
/// variables that two maps of them iterate in different orders.
#[test]
fn every_artifact_is_a_function_of_the_file() {
    for path in [
        "test/test-models/samples/SIR/SIR.xmile",
        "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
        "test/sdeverywhere/models/subscript/subscript.mdl",
    ] {
        let differing = differing_artifacts(path).expect("the corpus model opens");
        assert!(
            differing.is_empty(),
            "{path}: two builds differ in {differing:?}"
        );
    }
}

#[test]
#[ignore = "every corpus model built twice; run under the gates profile"]
fn every_artifact_of_every_corpus_model_is_a_function_of_the_file() {
    use rayon::prelude::*;

    let built: Vec<(String, Vec<&'static str>)> = corpus()
        .into_par_iter()
        .filter_map(|path| {
            let differing = differing_artifacts(&path)?;
            Some((path, differing))
        })
        .collect();
    assert!(built.len() >= 400, "only {} files open", built.len());

    let mut by_artifact: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (path, names) in &built {
        for name in names {
            by_artifact.entry(name).or_default().push(path);
        }
    }
    let report: Vec<String> = by_artifact
        .iter()
        .map(|(name, paths)| {
            format!(
                "{name}: differs between two builds of {} files, such as {}",
                paths.len(),
                paths.iter().take(3).copied().collect::<Vec<_>>().join(", ")
            )
        })
        .collect();
    assert!(report.is_empty(), "{report:#?}");
}
