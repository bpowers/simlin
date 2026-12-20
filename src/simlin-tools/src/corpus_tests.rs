// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The corpus sweep: every model in the repository's test corpus through the
//! tools, each answer checked against the schema the catalog publishes for it
//! and against the answer budget, and each refusal against the refusal's
//! shape. The unit tests pin what a tool answers on fixtures made for it; the
//! corpus has what no fixture was made for -- a series that goes undefined, a
//! Vensim macro, a model too large to enumerate.
//!
//! Run with: scripts/gates.sh --nocapture tools::corpus_tests

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::test_support::Host;
use super::{OUTLINE_BUDGET, Session, ToolName, ToolOutput, catalog_json};
use simlin_base::datamodel;

/// Every model file under the repository's `test` directory, in order.
fn corpus() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test");
    let mut found = Vec::new();
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let extension = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase);
            if path.is_dir() {
                dirs.push(path);
            } else if matches!(
                extension.as_deref(),
                Some("xmile" | "stmx" | "mdl" | "itmx")
            ) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The project a corpus file holds, or `None` when the importer cannot read
/// it: the sweep is of the tools, not the importers.
fn open(path: &Path) -> Option<datamodel::Project> {
    let bytes = std::fs::read(path).ok()?;
    let is_mdl = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mdl"));
    std::panic::catch_unwind(|| {
        if is_mdl {
            simlin_formats::compat::open_vensim(&String::from_utf8_lossy(&bytes)).ok()
        } else {
            simlin_formats::compat::open_xmile(&mut std::io::BufReader::new(&bytes[..])).ok()
        }
    })
    .ok()
    .flatten()
}

/// The schemas answers are checked against, and what the checks found.
struct Sweep {
    outputs: HashMap<&'static str, jsonschema::Validator>,
    refusal: jsonschema::Validator,
    failures: Vec<String>,
    answers: usize,
}

impl Sweep {
    fn new() -> Sweep {
        let catalog: Value = serde_json::from_str(catalog_json()).unwrap();
        let outputs = ToolName::ALL
            .iter()
            .map(|tool| {
                let schema = catalog["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|entry| entry["name"] == tool.name())
                    .unwrap()["outputSchema"]
                    .clone();
                (tool.name(), jsonschema::validator_for(&schema).unwrap())
            })
            .collect();
        let refusal = jsonschema::validator_for(&catalog["refusalSchema"]).unwrap();
        Sweep {
            outputs,
            refusal,
            failures: Vec::new(),
            answers: 0,
        }
    }

    /// Call `tool` with `input` and check the answer, which it returns
    /// parsed, `None` for a refusal.
    fn call(
        &mut self,
        model: &str,
        host: &mut Host,
        session: &mut Session,
        tool: ToolName,
        input: Value,
    ) -> Option<Value> {
        let output = host.call_raw(session, tool.name(), &input.to_string());
        self.check(model, tool, &output)
    }

    fn check(&mut self, model: &str, tool: ToolName, output: &ToolOutput) -> Option<Value> {
        self.answers += 1;
        let name = tool.name();
        if output.json.len() > OUTLINE_BUDGET {
            self.failures.push(format!(
                "{model}: {name} answered {} bytes, over the {OUTLINE_BUDGET}-byte budget",
                output.json.len()
            ));
        }
        let Ok(value) = serde_json::from_str::<Value>(&output.json) else {
            self.failures
                .push(format!("{model}: {name} answered text that is not JSON"));
            return None;
        };
        let validator = if output.is_error {
            &self.refusal
        } else {
            &self.outputs[name]
        };
        for error in validator.iter_errors(&value) {
            self.failures.push(format!(
                "{model}: {name}{} at {}: {error}",
                if output.is_error { "'s refusal" } else { "" },
                error.instance_path()
            ));
        }
        (!output.is_error).then_some(value)
    }
}

/// A loop whose chain is signed link by link has the polarity its negative
/// links make, an even number reinforcing and an odd one balancing; a chain
/// with a link its run never signed says nothing.
fn check_parity(sweep: &mut Sweep, model: &str, answer: &Value) {
    let loops = answer["partitions"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|partition| partition["loops"].as_array().into_iter().flatten());
    for report in loops {
        let (Some(chain), Some(polarity)) =
            (report["chain"].as_array(), report["polarity"].as_str())
        else {
            continue;
        };
        let signs: Option<Vec<bool>> = chain
            .iter()
            .map(|link| match link["polarity"].as_str() {
                Some("-") => Some(true),
                Some("+") => Some(false),
                _ => None,
            })
            .collect();
        let Some(signs) = signs else { continue };
        let negatives = signs.iter().filter(|&&negative| negative).count();
        let expected = if negatives % 2 == 0 {
            "reinforcing"
        } else {
            "balancing"
        };
        if polarity != "undetermined" && !polarity.ends_with(expected) {
            sweep.failures.push(format!(
                "{model}: {} is {polarity} with {negatives} negative links",
                report["id"]
            ));
        }
    }
}

/// The first constant of `model` an experiment can double: a scalar
/// auxiliary whose equation is a number.
fn first_constant(model: &datamodel::Model) -> Option<String> {
    model.variables.iter().find_map(|v| match v {
        datamodel::Variable::Aux(aux) if aux.gf.is_none() => match &aux.equation {
            datamodel::Equation::Scalar(text) if text.trim().parse::<f64>().is_ok() => {
                Some(aux.ident.clone())
            }
            _ => None,
        },
        _ => None,
    })
}

/// What each model is asked: an outline, every variable read twelve at a
/// time (up to four calls) and its behavior, a search, an experiment that
/// doubles a constant, the runs, the loops of the model as it is (each
/// loop's polarity checked against its chain's signs, and verified as a
/// citation), the battery, and an edit that sets the constant.
fn sweep_model(sweep: &mut Sweep, display: &str, project: datamodel::Project) {
    let model = project.models.iter().find(|m| m.macro_spec.is_none());
    let names: Vec<String> = model
        .map(|m| {
            m.variables
                .iter()
                .map(|v| v.get_ident().to_string())
                .collect()
        })
        .unwrap_or_default();
    let constant = model.and_then(first_constant);
    let most_read = model.and_then(most_read);
    let mut host = Host::new(project);
    let mut session = Session::new("main");
    if sweep
        .call(
            display,
            &mut host,
            &mut session,
            ToolName::ReadModel,
            json!({}),
        )
        .is_none()
    {
        return;
    }
    for chunk in names.chunks(12).take(4) {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::ReadVariables,
            json!({ "names": chunk }),
        );
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::ReadBehavior,
            json!({ "variables": chunk }),
        );
    }
    if let Some(constant) = &constant {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::RunExperiment,
            json!({"name": "doubled", "set": [{"variable": constant, "multiply": 2}]}),
        );
    }
    sweep.call(
        display,
        &mut host,
        &mut session,
        ToolName::ListRuns,
        json!({}),
    );
    if let Some(loops) = sweep.call(
        display,
        &mut host,
        &mut session,
        ToolName::AnalyzeLoops,
        json!({}),
    ) {
        check_parity(sweep, display, &loops);
        // Each listed loop's own polarity, cited, verifies.
        let listed = loops["partitions"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|partition| partition["loops"].as_array().into_iter().flatten());
        let listed: Vec<&Value> = listed.collect();
        // Every loop in one call, as many findings as a call takes, each
        // citing as many loops as a finding may: the longest verdict.
        let citations: Vec<Value> = listed
            .iter()
            .map(|report| json!({"cites": "loop", "id": report["id"], "polarity": "balancing"}))
            .collect();
        let findings: Vec<Value> = citations
            .chunks(super::verify::MAX_CITATIONS)
            .take(super::verify::MAX_FINDINGS)
            .map(|cited| json!({"kind": "observation", "claim": "loops", "citations": cited}))
            .collect();
        if !findings.is_empty() {
            sweep.call(
                display,
                &mut host,
                &mut session,
                ToolName::VerifyFindings,
                json!({ "findings": findings }),
            );
        }
        for report in listed {
            let citation =
                json!({"cites": "loop", "id": report["id"], "polarity": report["polarity"]});
            let verdict = sweep.call(
                display,
                &mut host,
                &mut session,
                ToolName::VerifyFindings,
                json!({"findings": [{"kind": "observation", "claim": "a loop", "citations": [citation]}]}),
            );
            if let Some(verdict) = verdict
                && verdict["findings"][0]["holds"] != true
            {
                sweep.failures.push(format!(
                    "{display}: {} does not verify: {}",
                    report["id"], verdict["findings"][0]["failures"]
                ));
            }
        }
    }
    sweep.call(
        display,
        &mut host,
        &mut session,
        ToolName::RunTests,
        json!({}),
    );
    if let Some(constant) = &constant {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::EditModel,
            json!({"summary": "a constant set to two", "operations": [
                {"op": "set_equation", "variable": constant, "equation": "2"}
            ]}),
        );
    }
    if let Some(first) = names.first() {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::FindVariables,
            json!({ "phrase": first }),
        );
    }
    // The longest answers an edit gives: units every reader disagrees with
    // (made or refused, with a diagnostic per variable), and a delete of
    // the variable most read, which each reader still names.
    let units: Vec<Value> = names
        .iter()
        .take(super::edit::MAX_OPERATIONS)
        .map(|name| json!({"op": "set_units", "variable": name, "units": "widget"}))
        .collect();
    if !units.is_empty() {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::EditModel,
            json!({"summary": "units", "operations": units}),
        );
    }
    if let Some(most_read) = most_read {
        sweep.call(
            display,
            &mut host,
            &mut session,
            ToolName::EditModel,
            json!({"summary": "delete", "operations": [{"op": "delete", "variable": most_read}]}),
        );
    }
    sweep.call(
        display,
        &mut host,
        &mut session,
        ToolName::FindVariables,
        json!({ "phrase": "a" }),
    );
}

/// The variable of `model` the most equations name.
fn most_read(model: &datamodel::Model) -> Option<String> {
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    for var in &model.variables {
        for (_, text) in var.expression_texts() {
            let references = simlin_edit::patch::text_references(text).unwrap_or_default();
            for (_, name) in references {
                *counts.entry(name.as_str().to_string()).or_default() += 1;
            }
        }
    }
    model
        .variables
        .iter()
        .max_by_key(|var| {
            counts
                .get(&*simlin_base::canonicalize(var.get_ident()))
                .copied()
                .unwrap_or(0)
        })
        .map(|var| var.get_ident().to_string())
}

#[test]
#[ignore = "every corpus model through every tool, each answer against its schema and the budget; run under the gates profile"]
fn every_corpus_answer_matches_its_schema_and_fits_the_budget() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../");
    let mut sweep = Sweep::new();
    let (mut swept, mut unread) = (0, 0);
    for path in corpus() {
        let display = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let Some(project) = open(&path) else {
            unread += 1;
            continue;
        };
        swept += 1;
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sweep_model(&mut sweep, &display, project)
        }))
        .is_err();
        if panicked {
            sweep.failures.push(format!("{display}: a tool panicked"));
        }
    }
    eprintln!(
        "{swept} models swept ({unread} the importers could not read), {} answers",
        sweep.answers
    );
    assert!(swept > 400, "the corpus is present: {swept} models");
    assert!(
        sweep.failures.is_empty(),
        "{} failures:\n{}",
        sweep.failures.len(),
        sweep.failures.join("\n")
    );
}
