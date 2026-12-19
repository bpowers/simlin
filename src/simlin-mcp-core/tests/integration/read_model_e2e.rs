// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! End-to-end test for `read_model` against a filesystem-backed
//! `ProjectAccess` impl.

use simlin_mcp_core::errors::AccessError;
use simlin_mcp_core::test_support::{TestFileSystemAccess, chain_scc_project_json};
use simlin_mcp_core::tools::read_model::{ReadModelInput, read_model};

#[tokio::test]
async fn read_model_returns_clean_xmile_snapshot() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test/logistic_growth_ltm/logistic_growth.stmx"
    );
    let input = ReadModelInput {
        project_path: path.into(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(
        output.errors.is_empty(),
        "clean fixture must produce no errors: {:?}",
        output.errors
    );
    assert!(
        !output.loop_dominance.is_empty(),
        "logistic growth fixture must have at least one loop"
    );
    // GH #495: every loop carries a polarity_confidence ratio in [0, 1].
    for loop_summary in &output.loop_dominance {
        assert!(
            (0.0..=1.0).contains(&loop_summary.polarity_confidence),
            "polarity_confidence must be in [0, 1], got {}",
            loop_summary.polarity_confidence
        );
    }
    // The cross-agg reducer-loop recovery budget is a structural-completeness
    // signal; a small scalar fixture has no cross-agg loops to recover, so it
    // is false and (by the skip_serializing_if) elided from the wire shape,
    // keeping the JSON byte-identical for the common case.
    assert!(
        !output.agg_recovery_truncated,
        "logistic growth fixture must not report agg-recovery truncation"
    );
    let value = serde_json::to_value(&output).unwrap();
    assert!(
        value.get("aggRecoveryTruncated").is_none(),
        "a false agg_recovery_truncated must be elided from the wire shape"
    );
    // `truncated` follows the same rule: an unbudgeted read of a tiny model
    // completes candidate generation, so the flag is false and off the wire.
    assert!(!output.truncated, "tiny fixture must not report truncation");
    assert!(
        value.get("truncated").is_none(),
        "a false truncated must be elided from the wire shape"
    );
    // The completeness counters. `enumerationComplete` is ALWAYS on the wire
    // (unlike `aggRecoveryTruncated` above): its interesting value is `false`,
    // so a client that cannot see the field cannot tell an exact analysis from
    // a sampled one. On a fixture this small discovery is exact, so the
    // universe count is present too and nothing is capped away.
    assert!(output.enumeration_complete);
    assert_eq!(
        value.get("enumerationComplete"),
        Some(&serde_json::Value::Bool(true)),
        "enumerationComplete must always appear on the wire shape"
    );
    assert_eq!(output.retained_loops, output.loop_dominance.len());
    assert_eq!(
        value["retainedLoops"].as_u64(),
        Some(output.loop_dominance.len() as u64),
        "retainedLoops must always appear on the wire shape"
    );
    let universe = output
        .universe_loops
        .expect("an exact run names a universe");
    assert!(universe >= output.loop_dominance.len());
    assert_eq!(value["universeLoops"].as_u64(), Some(universe as u64));

    // The other arm of `universeLoops`: elided when discovery SAMPLED. Neither
    // MCP tool takes a discovery budget (both analyse user-opened models with
    // no time limit), so no fixture reachable from here can trip the fallback
    // -- the `None` is set on the output this call produced rather than
    // hand-built around it, and that it is the value production supplies on
    // the fallback path is pinned in the engine by
    // `ltm_finding_tests::the_fallback_reports_no_universe`.
    let mut sampled = output;
    sampled.universe_loops = None;
    sampled.enumeration_complete = false;
    let sampled_value = serde_json::to_value(&sampled).unwrap();
    assert!(
        sampled_value.get("universeLoops").is_none(),
        "a sampled analysis must not put a universe count on the wire"
    );
    assert_eq!(
        sampled_value.get("enumerationComplete"),
        Some(&serde_json::Value::Bool(false)),
        "a false enumerationComplete stays on the wire -- it is the whole signal"
    );
    // The polarityConfidence field is present on each loopDominance entry.
    let first_loop = &value["loopDominance"][0];
    assert!(
        first_loop.get("polarityConfidence").is_some(),
        "polarityConfidence must appear on the loopDominance wire shape"
    );
}

#[tokio::test]
async fn read_model_missing_file_returns_not_found() {
    let input = ReadModelInput {
        project_path: "/does/not/exist/model.sd.json".into(),
        model_name: None,
    };
    let result = read_model(&TestFileSystemAccess, input).await;
    match result {
        Err(AccessError::NotFound { .. }) => {}
        Err(other) => panic!("expected AccessError::NotFound, got: {other:?}"),
        Ok(_) => panic!("expected AccessError::NotFound, got Ok"),
    }
}

#[tokio::test]
async fn read_model_native_json_format() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test/logistic-growth.sd.json"
    );
    let input = ReadModelInput {
        project_path: path.into(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();
    // The output must include a model snapshot regardless of source format.
    let value = serde_json::to_value(&output).unwrap();
    assert!(value["model"].is_object());
    assert!(value["time"].is_array());
}

/// What is wrong with the project and not with a variable of the model is among
/// its errors: it does not run either way.
#[tokio::test]
async fn read_model_lists_a_fault_of_the_project() {
    let project = serde_json::json!({
        "name": "twice",
        "simSpecs": {"startTime": 0.0, "endTime": 10.0, "dt": "1", "method": "euler"},
        "dimensions": [
            {"name": "Region", "elements": ["north", "south"]},
            {"name": "region", "elements": ["east", "west"]}
        ],
        "models": [{"name": "main", "auxiliaries": [{"uid": 1, "name": "x", "equation": "1"}]}]
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("twice.sd.json");
    std::fs::write(&path, project.to_string()).unwrap();
    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();
    let errors = serde_json::to_value(&output).unwrap()["errors"].clone();
    assert_eq!(errors.as_array().unwrap().len(), 1, "{errors}");
    assert_eq!(errors[0]["code"], "duplicate_variable");
    let message = errors[0]["message"].as_str().unwrap();
    assert!(
        message.contains("error in the project: ")
            && message.contains("two dimensions have one name: 'Region' and 'region'"),
        "{message}"
    );
}

#[tokio::test]
async fn read_model_broken_equations_surface_errors() {
    let broken = serde_json::json!({
        "name": "broken",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1",
            "method": "euler"
        },
        "models": [{
            "name": "main",
            "auxiliaries": [
                {"uid": 1, "name": "bad", "equation": "missing_var + 1"}
            ]
        }]
    });

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.sd.json");
    std::fs::write(&path, broken.to_string()).unwrap();

    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();
    assert!(
        !output.errors.is_empty(),
        "broken model must surface errors"
    );
    let value = serde_json::to_value(&output).unwrap();
    let errors = value["errors"].as_array().unwrap();
    assert!(errors[0]["code"].is_string());
    assert!(errors[0]["kind"].is_string());
}

/// A two-independent-loop model must surface cycle-partition metadata on the
/// analyze output (GH #685): each `loopDominance` entry carries a `partition`
/// index and the top-level `partitions` list holds the partition stock sets.
#[tokio::test]
async fn read_model_surfaces_cycle_partitions() {
    const TWO_PARTITION_XMILE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><vendor>Test</vendor><product version="1.0">Test</product></header>
  <sim_specs method="euler"><start>0</start><stop>5</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <stock name="pop_a"><eqn>100</eqn><inflow>births_a</inflow></stock>
      <flow name="births_a"><eqn>pop_a * 0.02</eqn></flow>
      <stock name="pop_b"><eqn>50</eqn><inflow>births_b</inflow></stock>
      <flow name="births_b"><eqn>pop_b * 0.03</eqn></flow>
    </variables>
  </model>
</xmile>"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two_partition.stmx");
    std::fs::write(&path, TWO_PARTITION_XMILE).unwrap();

    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();
    assert_eq!(
        output.partitions.len(),
        2,
        "two disjoint stock loops must produce two partitions"
    );
    // Every loop summary carries a partition index into `partitions`.
    for ls in &output.loop_dominance {
        let idx = ls.partition.expect("loop must carry a partition");
        assert!(idx < output.partitions.len());
    }
    // The two partitions' stock sets are pop_a and pop_b.
    let stock_sets: Vec<std::collections::BTreeSet<&str>> = output
        .partitions
        .iter()
        .map(|p| p.stocks.iter().map(|s| s.as_str()).collect())
        .collect();
    assert!(
        stock_sets
            .iter()
            .any(|s| s.iter().any(|x| x.contains("pop_a")))
    );
    assert!(
        stock_sets
            .iter()
            .any(|s| s.iter().any(|x| x.contains("pop_b")))
    );

    // Wire-shape assertions: partition appears on loop summaries and the
    // partitions list appears in the serialized output.
    let value = serde_json::to_value(&output).unwrap();
    assert!(
        value.get("partitions").is_some(),
        "partitions must appear in the analyze output wire shape"
    );
    assert!(
        value["loopDominance"][0].get("partition").is_some(),
        "partition must appear on the loopDominance wire shape"
    );
}

/// An RK4 model with a stock in a loop is analyzed like any other: LTM runs
/// under every integration method (its scores dt-step ratios reported at the
/// saved steps), so `read_model` reports the loop and no `analysisError`.
#[tokio::test]
async fn read_model_rk4_loop_is_analyzed() {
    let rk4_model = serde_json::json!({
        "name": "rk4_loop",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1",
            "method": "rk4"
        },
        "models": [{
            "name": "main",
            "stocks": [
                {"uid": 1, "name": "population", "initialEquation": "100",
                 "inflows": ["births"], "outflows": []}
            ],
            "flows": [
                {"uid": 2, "name": "births", "equation": "population * 0.02"}
            ]
        }]
    });

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rk4_loop.sd.json");
    std::fs::write(&path, rk4_model.to_string()).unwrap();

    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();

    assert!(
        output.analysis_error.is_none(),
        "RK4 + LTM read_model analyzes the model: {:?}",
        output.analysis_error
    );
    assert!(
        !output.loop_dominance.is_empty(),
        "the reinforcing loop through births is reported under RK4"
    );

    // Nothing reaches the wire (serialized) shape either.
    let value = serde_json::to_value(&output).unwrap();
    assert!(
        value.get("analysisError").is_none(),
        "no analysisError is serialized for an analyzable model"
    );
}

/// GH #660: a model that cannot be compiled for LTM analysis -- here a flow
/// reading a variable that does not exist -- surfaces the actionable compile
/// error through `analysisError`, on the struct and on the wire under
/// camelCase, instead of an empty `loopDominance` that an agent asking "what
/// loops?" could not tell from "none".
#[tokio::test]
async fn read_model_uncompilable_loop_surfaces_analysis_error() {
    let broken_model = serde_json::json!({
        "name": "broken_loop",
        "simSpecs": {
            "startTime": 0.0,
            "endTime": 10.0,
            "dt": "1"
        },
        "models": [{
            "name": "main",
            "stocks": [
                {"uid": 1, "name": "population", "initialEquation": "100",
                 "inflows": ["births"], "outflows": []}
            ],
            "flows": [
                {"uid": 2, "name": "births",
                 "equation": "population * nonexistent_variable"}
            ]
        }]
    });

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken_loop.sd.json");
    std::fs::write(&path, broken_model.to_string()).unwrap();

    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();

    let msg = output
        .analysis_error
        .as_deref()
        .expect("an uncompilable model must surface an analysisError");
    // The message names the variable that failed to compile, never the
    // reference it could not resolve.
    assert!(
        msg.contains("births"),
        "analysisError must name the failing variable (births), got: {msg}"
    );
    assert!(
        output.loop_dominance.is_empty(),
        "loop_dominance must be empty when the model can't be compiled for LTM"
    );
    assert!(
        !output.model.stocks.is_empty() && !output.model.flows.is_empty(),
        "the model must still carry its stock and flow"
    );

    // It reaches the wire (serialized) shape under camelCase.
    let value = serde_json::to_value(&output).unwrap();
    assert!(
        value["analysisError"]
            .as_str()
            .is_some_and(|s| s.contains("births")),
        "serialized analysisError must carry the compile error, got: {}",
        value["analysisError"]
    );
}

/// read_model's diagnostic-collection pass harvests with the LTM overlay on
/// (GH #662), since read_model always runs LTM loop analysis via
/// `analyze_model`: the LTM auto-flip-to-discovery advisory (a Warning that
/// only accumulates under the overlay) surfaces in the output's `warnings`
/// field rather than never reaching MCP callers.
#[tokio::test]
async fn read_model_surfaces_ltm_auto_flip_warning() {
    // A 51-node SCC trips the engine's MAX_LTM_SCC_NODES = 50 auto-flip gate.
    let project = chain_scc_project_json(51);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chain_scc.sd.json");
    std::fs::write(&path, project.to_string()).unwrap();

    let input = ReadModelInput {
        project_path: path.to_str().unwrap().to_string(),
        model_name: None,
    };
    let output = read_model(&TestFileSystemAccess, input).await.unwrap();

    // The model compiles cleanly without LTM, so there must be no errors.
    assert!(
        output.errors.is_empty(),
        "auto-flip model compiles without LTM, so it must have no errors: {:?}",
        output.errors
    );

    let has_auto_flip = output
        .warnings
        .iter()
        .any(|w| w.message.contains("discovery mode"));
    assert!(
        has_auto_flip,
        "the LTM auto-flip advisory must surface as a warning; got: {:?}",
        output.warnings
    );

    // It must also reach the serialized wire shape.
    let value = serde_json::to_value(&output).unwrap();
    let warnings = value["warnings"]
        .as_array()
        .expect("warnings must serialize as an array");
    assert!(
        warnings.iter().any(|w| w["message"]
            .as_str()
            .is_some_and(|m| m.contains("discovery mode"))),
        "serialized warnings must carry the auto-flip advisory"
    );
}

/// What the file holds that the model does not keep reaches the agent in the
/// answer: first what changes the run, whole, then what an edit's rewrite of
/// the file would leave out. An edit says it as it rewrites the file, and the
/// file as rewritten has nothing left to say.
#[tokio::test]
async fn what_the_model_does_not_keep_of_the_file_is_in_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.stmx");
    std::fs::write(
        &path,
        r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs method="gear"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<model><variables><aux name="a"><eqn>1</eqn></aux></variables>
<views><view><aux x="1" y="1" name="a"/><text_box>note</text_box></view></views></model></xmile>"#,
    )
    .unwrap();
    let told = [
        "import: 1 integration method in the file is not one Simlin has, so the model runs by \
         Euler's method: 'gear'. 1 text box in this file is not kept",
    ];
    let path = path.to_str().unwrap();
    let read = || async {
        let input = serde_json::from_value(serde_json::json!({ "projectPath": path })).unwrap();
        let answer = read_model(&TestFileSystemAccess, input).await.unwrap();
        let said: Vec<String> = answer.warnings.into_iter().map(|w| w.message).collect();
        said
    };
    assert_eq!(read().await, told);

    let edit = serde_json::json!({
        "projectPath": path,
        "operations": [{ "upsertAuxiliary": { "name": "a", "equation": "2" } }],
    });
    let answer = simlin_mcp_core::tools::edit_model::edit_model(
        &TestFileSystemAccess,
        serde_json::from_value(edit).unwrap(),
    )
    .await
    .unwrap();
    let said: Vec<&str> = answer.warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(said, told);
    assert_eq!(read().await, Vec::<String>::new());
}
