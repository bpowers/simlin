// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::{HashMap, HashSet};

use simlin_base::datamodel::LoopMetadata;

use super::*;

/// A model of each format that the repository has.
const MODELS: [(Format, &str); 4] = [
    (
        Format::Xmile,
        "test/logistic_growth_ltm/logistic_growth.stmx",
    ),
    (Format::Mdl, "test/test-models/samples/teacup/teacup.mdl"),
    (Format::NativeJson, "test/logistic-growth.sd.json"),
    (Format::SdaiJson, "test/sd-ai-simple.sd.json"),
];

fn in_the_repository(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn open(path: &Path) -> (Opened, Version) {
    let (text, version) = read(path).unwrap();
    (parse(path, &text).unwrap(), version)
}

fn uids(project: &Project) -> Vec<Option<i32>> {
    let variables = project.models.iter().flat_map(|m| m.variables.iter());
    variables.map(Variable::get_uid).collect()
}

#[test]
fn an_extension_names_a_format_or_leaves_it_to_the_contents() {
    for (name, format) in [
        ("m.stmx", Some(Format::Xmile)),
        ("m.STMX", Some(Format::Xmile)),
        ("m.xmile", Some(Format::Xmile)),
        ("m.xml", Some(Format::Xmile)),
        ("m.mdl", Some(Format::Mdl)),
        ("m.MDL", Some(Format::Mdl)),
        ("m.sd.json", None),
        ("m.json", None),
        ("m", None),
    ] {
        assert_eq!(Format::named_by(Path::new(name)), format, "{name}");
    }
}

/// A file of each format is read as what it is, and what is written of it is read as
/// the same variables with the same uids, which is what a loop's name goes by.
#[test]
fn a_file_of_each_format_is_written_back_in_it() {
    let dir = tempfile::tempdir().unwrap();
    for (format, model) in MODELS {
        let source = in_the_repository(model);
        let path = dir.path().join(source.file_name().unwrap());
        std::fs::copy(&source, &path).unwrap();
        let (mut opened, version) = open(&path);
        assert_eq!(opened.format, format, "{model}");
        let before = uids(&opened.project);
        assert!(before.len() > 2 && before.iter().all(Option::is_some));
        // Not the first ones, whose uids are the first to be given out.
        let named = before[1..3].iter().flatten().copied().collect();
        opened.project.models[0].loop_metadata = vec![LoopMetadata {
            uids: named,
            deleted: false,
            name: "a loop".to_string(),
            description: String::new(),
        }];

        let degraded = save(&path, &opened.project, format, version).unwrap();
        let (again, _) = open(&path);
        assert_eq!(again.format, format, "{model}");
        assert_eq!(uids(&again.project).len(), before.len(), "{model}");
        // Vensim has no names of loops, and XMILE no uids: a loop is there by the names
        // of its variables.
        let loops = &again.project.models[0].loop_metadata;
        let through = |project: &Project| {
            let model = &project.models[0];
            let of = |uid: &i32| {
                let mut all = model.variables.iter();
                let variable = all.find(|v| v.get_uid() == Some(*uid)).unwrap();
                variable.get_ident().to_string()
            };
            let names = model.loop_metadata[0].uids.iter().map(of);
            names.collect::<HashSet<String>>()
        };
        if format == Format::Mdl {
            assert!(loops.is_empty());
            assert!(degraded[0].contains("loop name 'a loop'"), "{degraded:?}");
        } else {
            assert!(degraded.is_empty(), "{model}: {degraded:?}");
            assert_eq!(loops[0].name, "a loop", "{model}");
            assert_eq!(through(&again.project), through(&opened.project), "{model}");
        }
        if matches!(format, Format::NativeJson | Format::SdaiJson) {
            assert_eq!(uids(&again.project), before, "{model}");
            assert_eq!(*loops, opened.project.models[0].loop_metadata);
        }
    }
}

/// A variable that has a uid keeps it, and another one gets one that nothing in the
/// model has, a diagram's elements among them.
#[test]
fn a_variable_without_a_uid_gets_one_of_its_own() {
    let text = r#"{
        "name": "uids",
        "simSpecs": {"startTime": 0, "endTime": 10, "dt": "1", "method": "euler"},
        "models": [{
            "name": "main",
            "stocks": [{"uid": 7, "name": "population", "initialEquation": "100",
                        "inflows": ["births"], "outflows": []}],
            "flows": [{"name": "births", "equation": "population * 0.1"}],
            "auxiliaries": [{"name": "rate", "equation": "0.1"}],
            "views": [{"kind": "stock_flow", "elements": [
                {"type": "aux", "uid": 13, "name": "rate", "x": 0, "y": 0}
            ], "zoom": 1}]
        }]
    }"#;
    let opened = parse(Path::new("uids.sd.json"), text).unwrap();
    let variables = opened.project.models[0].variables.iter();
    let by_name: HashMap<&str, i32> = variables
        .map(|var| (var.get_ident(), var.get_uid().unwrap()))
        .collect();
    assert_eq!(by_name["population"], 7);
    assert!(by_name["births"] > 13 && by_name["rate"] > 13);
    let all: HashSet<&i32> = by_name.values().collect();
    assert_eq!(all.len(), 3);
}

#[test]
fn what_does_not_read_is_refused_with_the_reason() {
    for (name, text, reason) in [
        (
            "a.stmx",
            "<xmile",
            "does not read as XMILE: xml_deserialization",
        ),
        ("a.mdl", "x = {", "does not read as a Vensim model: generic"),
        ("a.json", "{", "does not read as JSON"),
        ("a.json", r#"{"foo": 1}"#, "'models' at its top level"),
        ("a.json", r#"{"models": 1}"#, "does not read as Simlin JSON"),
        (
            "a.json",
            r#"{"variables": 1}"#,
            "does not read as SD-AI JSON",
        ),
    ] {
        let refused = parse(Path::new(name), text).unwrap_err();
        assert!(refused.contains(reason), "{name}: {refused}");
        assert!(refused.contains(name), "{refused}");
    }
}

/// An edit is of what was read, so one that finds something else in the file writes
/// nothing.
#[test]
fn a_file_that_changed_since_it_was_read_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.sd.json");
    std::fs::copy(in_the_repository("test/logistic-growth.sd.json"), &path).unwrap();
    let (opened, version) = open(&path);
    let theirs = std::fs::read_to_string(&path).unwrap() + "\n";
    std::fs::write(&path, &theirs).unwrap();
    let refused = save(&path, &opened.project, opened.format, version).unwrap_err();
    assert!(refused.contains("changed while"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
}

/// A mark that some editors put before the text is no part of it.
#[test]
fn a_byte_order_mark_is_passed_over() {
    for (_, model) in MODELS {
        let path = in_the_repository(model);
        let text = read(&path).unwrap().0;
        let without = text.trim_start_matches('\u{feff}');
        let marked = parse(&path, &format!("\u{feff}{without}")).unwrap();
        assert_eq!(marked.project, parse(&path, without).unwrap().project);
    }
}

/// Of several calls that make one file at once, one makes it.
#[test]
fn one_file_is_made_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.sd.json");
    let project = open(&in_the_repository("test/logistic-growth.sd.json"))
        .0
        .project;
    let made: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| create(&path, &project)))
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect()
    });
    assert_eq!(made.iter().filter(|made| made.is_ok()).count(), 1);
    assert_eq!(
        open(&path).0.project.models[0].variables.len(),
        project.models[0].variables.len()
    );
}

#[test]
fn a_new_file_is_made_with_its_folders_and_over_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let project = open(&in_the_repository("test/logistic-growth.sd.json"))
        .0
        .project;
    let path = dir.path().join("some/folders/model.sd.json");
    create(&path, &project).unwrap();
    assert_eq!(
        open(&path).0.project.models[0].variables,
        project.models[0].variables
    );

    std::fs::write(&path, "{}").unwrap();
    let refused = create(&path, &project).unwrap_err();
    assert!(refused.contains("already"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
    let refused = create(&path.join("under/a/file.sd.json"), &project).unwrap_err();
    assert!(refused.starts_with("cannot make"), "{refused}");
}

/// The relationships of an SD-AI file are those of the equations it is written with,
/// each with its sign, and without those between a stock and its flows: the file here
/// had none.
#[test]
fn an_sd_ai_file_has_the_relationships_of_its_equations() {
    let source = in_the_repository("test/sd-ai-simple.sd.json");
    let (text, _) = read(&source).unwrap();
    assert!(!text.contains("relationships"));
    let opened = parse(&source, &text).unwrap();
    let (bytes, _) = written(&opened.project, opened.format).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let relationships = saved["relationships"].as_array().unwrap();
    let edge = |r: &serde_json::Value| {
        ["from", "to", "polarity"].map(|key| r[key].as_str().unwrap().to_string())
    };
    let edges: Vec<[String; 3]> = relationships.iter().map(edge).collect();
    for from in ["Population", "birth_rate"] {
        let is = [from, "births", "+"].map(str::to_string);
        assert!(edges.contains(&is), "{edges:?}");
    }
    assert!(
        !edges
            .iter()
            .any(|[from, to, _]| from == "births" && to == "Population")
    );
}
