// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::{BTreeSet, HashMap, HashSet};

use simlin_base::datamodel;

use super::*;
use crate::generate_layout;
use crate::layout_tests::{TEST_MODEL, make_aux, simple_model, test_project};

#[test]
fn test_compute_metadata_chains() {
    let project = test_project(simple_model());
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    // Should detect one chain: population + births + deaths
    assert_eq!(metadata.chains.len(), 1);
    assert_eq!(metadata.chains[0].stocks.len(), 1);
    assert!(
        metadata.chains[0]
            .stocks
            .contains(&"population".to_string())
    );
    assert_eq!(metadata.chains[0].flows.len(), 2);
}

#[test]
fn test_compute_metadata_dep_graph() {
    let project = test_project(simple_model());
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    // births depends on population and birth_rate
    let births_deps = metadata.dep_graph.get("births").unwrap();
    assert!(births_deps.contains("population"));
    assert!(births_deps.contains("birth_rate"));
}

#[test]
fn test_compute_metadata_reads_through_builtin_calls_and_tables() {
    // A variable's reads reach rendered variables by more routes than its
    // equation's direct heads, and a diagram must draw every one: the parse
    // turns a builtin module call (SMTH1, DELAY3, TREND, ...) into a
    // synthesized instance whose inputs are the call's arguments, hoists a
    // non-identifier argument into a helper, captures an expression under
    // PREVIOUS, and records a LOOKUP table as a referenced table rather than a
    // read. One row per route.
    let table = datamodel::Variable::Aux(datamodel::Aux {
        ident: "table".to_string(),
        equation: datamodel::Equation::Scalar(String::new()),
        documentation: String::new(),
        units: None,
        gf: Some(datamodel::GraphicalFunction {
            kind: datamodel::GraphicalFunctionKind::Continuous,
            x_points: Some(vec![0.0, 1.0, 2.0]),
            y_points: vec![4.0, 2.0, 0.0],
            x_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 2.0 },
            y_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 4.0 },
        }),
        ai_state: None,
        uid: None,
        compat: datamodel::Compat::default(),
    });
    let aux = |ident: &str, equation: &str| {
        datamodel::Variable::Aux(datamodel::Aux {
            ident: ident.to_string(),
            equation: datamodel::Equation::Scalar(equation.to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        })
    };
    let rows: &[(&str, &str, &[&str])] = &[
        ("direct reads", "a + b", &["a", "b"]),
        ("builtin module call", "SMTH1(a, b)", &["a", "b"]),
        (
            "hoisted module-call argument",
            "SMTH1(a * 2, b)",
            &["a", "b"],
        ),
        ("captured PREVIOUS argument", "PREVIOUS(a + b)", &["a", "b"]),
        ("lookup table", "LOOKUP(table, a)", &["a", "table"]),
        (
            "lookup table inside a module call",
            "SMTH1(LOOKUP(table, a), b)",
            &["a", "b", "table"],
        ),
    ];
    for &(route, equation, expected) in rows {
        let model = datamodel::Model {
            name: TEST_MODEL.to_string(),
            sim_specs: None,
            variables: vec![
                aux("a", "1"),
                aux("b", "2"),
                table.clone(),
                aux("out", equation),
            ]
            .into(),
            views: Vec::new(),
            loop_metadata: Vec::new(),
            groups: Vec::new(),
            macro_spec: None,
        };
        let metadata = compute_metadata(&test_project(model), TEST_MODEL, None).unwrap();
        let deps: Vec<&str> = metadata.dep_graph["out"]
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(deps, expected, "{route}: `out = {equation}`");
        for dep in expected {
            assert!(
                metadata.reverse_dep_graph[*dep].contains("out"),
                "{route}: {dep} must record out as a dependent"
            );
        }
        assert!(!metadata.is_constant("out"), "{route}: out reads variables");
    }
}

#[test]
fn test_compute_metadata_constants() {
    let project = test_project(simple_model());
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    // birth_rate and death_rate are constants (scalar equations with no variable references)
    assert!(metadata.is_constant("birth_rate"));
    assert!(metadata.is_constant("death_rate"));
}

#[test]
fn test_detect_chains_multiple() {
    let mut stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();

    // Chain 1: A -> f1 -> B
    stock_to_inflows.insert("b".into(), vec!["f1".into()]);
    stock_to_outflows.insert("a".into(), vec!["f1".into()]);
    flow_to_stocks.insert("f1".into(), (Some("a".into()), Some("b".into())));
    all_flows.insert("f1".into());

    // Chain 2: C (isolated stock)
    stock_to_inflows.insert("c".into(), vec![]);
    stock_to_outflows.insert("c".into(), vec![]);

    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );
    assert_eq!(chains.len(), 2);
}

#[test]
fn test_contains_ident_word_boundary() {
    assert!(contains_ident("a + b * c", "b"));
    assert!(!contains_ident("abc", "b"));
    assert!(contains_ident("birth_rate * population", "birth_rate"));
    assert!(!contains_ident("high_birth_rate * x", "birth_rate"));
}

#[test]
fn test_extract_equation_deps_simple() {
    let var = make_aux("births", "population * birth_rate");
    let idents: HashSet<String> = ["population", "birth_rate", "births", "death_rate"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut deps = extract_equation_deps(&var, &idents);
    deps.sort();
    assert_eq!(deps, vec!["birth_rate", "population"]);
}

#[test]
fn test_extract_equation_deps_excludes_self() {
    let var = make_aux("x", "x + y");
    let idents: HashSet<String> = ["x", "y"].iter().map(|s| s.to_string()).collect();
    let deps = extract_equation_deps(&var, &idents);
    assert_eq!(deps, vec!["y"]);
}

#[test]
fn test_extract_equation_deps_builtin_function() {
    let var = make_aux("result", "MAX(a, b)");
    let idents: HashSet<String> = ["a", "b", "result"].iter().map(|s| s.to_string()).collect();
    let mut deps = extract_equation_deps(&var, &idents);
    deps.sort();
    assert_eq!(deps, vec!["a", "b"]);
}

#[test]
fn test_extract_equation_deps_if_then_else() {
    let var = make_aux("output", "IF THEN ELSE(flag > 0, alpha, beta)");
    let idents: HashSet<String> = ["flag", "alpha", "beta", "output"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut deps = extract_equation_deps(&var, &idents);
    deps.sort();
    assert_eq!(deps, vec!["alpha", "beta", "flag"]);
}

#[test]
fn test_extract_equation_deps_no_equation() {
    let var = datamodel::Variable::Stock(datamodel::Stock {
        ident: "stock".to_string(),
        equation: datamodel::Equation::Scalar(String::new()),
        documentation: String::new(),
        units: None,
        inflows: vec![],
        outflows: vec![],
        compat: datamodel::Compat {
            visibility: datamodel::Visibility::Public,
            ..datamodel::Compat::default()
        },
        ai_state: None,
        uid: None,
    });
    let idents: HashSet<String> = ["stock", "x"].iter().map(|s| s.to_string()).collect();
    let deps = extract_equation_deps(&var, &idents);
    assert!(deps.is_empty());
}

#[test]
fn test_extract_equation_deps_arrayed_uses_all_entries() {
    let var = datamodel::Variable::Aux(datamodel::Aux {
        ident: "arr".to_string(),
        equation: datamodel::Equation::Arrayed(
            vec!["dim".to_string()],
            vec![
                ("a".to_string(), "foo".to_string(), None, None),
                ("b".to_string(), "bar".to_string(), None, None),
            ],
            None,
            false,
        ),
        documentation: String::new(),
        units: None,
        gf: None,
        compat: datamodel::Compat {
            visibility: datamodel::Visibility::Public,
            ..datamodel::Compat::default()
        },
        ai_state: None,
        uid: None,
    });
    let idents: HashSet<String> = ["arr", "foo", "bar"]
        .iter()
        .map(|s| s.to_string())
        .collect();

    let mut deps = extract_equation_deps(&var, &idents);
    deps.sort();
    assert_eq!(deps, vec!["bar", "foo"]);
}

#[test]
fn test_compute_metadata_includes_isolated_flows_when_stocks_exist() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec!["connected_flow".to_string()],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "connected_flow".to_string(),
                equation: datamodel::Equation::Scalar("10".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(2),
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "isolated_flow".to_string(),
                equation: datamodel::Equation::Scalar("5".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(3),
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    assert!(
        metadata
            .chains
            .iter()
            .any(|chain| chain.flows.contains(&"isolated_flow".to_string())),
        "expected isolated_flow to be represented in some chain"
    );
}

#[test]
fn test_compute_metadata_populates_feedback_loops_from_model_metadata() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "x".to_string(),
                equation: datamodel::Equation::Scalar("y".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "y".to_string(),
                equation: datamodel::Equation::Scalar("x".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(2),
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: vec![datamodel::LoopMetadata {
            uids: vec![1, 2],
            deleted: false,
            name: "R1".to_string(),
            description: String::new(),
        }],
        groups: Vec::new(),
        macro_spec: None,
    };

    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();
    assert_eq!(metadata.feedback_loops.len(), 1);
    assert_eq!(metadata.feedback_loops[0].name, "R1");
    assert_eq!(
        metadata.feedback_loops[0].causal_chain(),
        &["x".to_string(), "y".to_string(), "x".to_string()]
    );
}

#[test]
fn test_chain_importance_formula() {
    let mut stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();

    // Chain: s1 -> f1 -> s2 -> f2 -> (none), f3 -> s2
    // 2 stocks + 3 flows = 2*10 + 3*5 = 35
    stock_to_outflows.insert("s1".into(), vec!["f1".into()]);
    stock_to_inflows.insert("s2".into(), vec!["f1".into(), "f3".into()]);
    stock_to_outflows.insert("s2".into(), vec!["f2".into()]);
    stock_to_inflows.insert("s1".into(), vec![]);
    flow_to_stocks.insert("f1".into(), (Some("s1".into()), Some("s2".into())));
    flow_to_stocks.insert("f2".into(), (Some("s2".into()), None));
    flow_to_stocks.insert("f3".into(), (None, Some("s2".into())));
    all_flows.extend(["f1".into(), "f2".into(), "f3".into()]);

    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );
    assert_eq!(chains.len(), 1);
    assert!((chains[0].importance - 35.0).abs() < f64::EPSILON);
}

#[test]
fn test_chains_sorted_descending() {
    let mut stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();

    // Chain 1: 1 stock + 1 flow = 15
    stock_to_outflows.insert("a".into(), vec!["fa".into()]);
    stock_to_inflows.insert("a".into(), vec![]);
    flow_to_stocks.insert("fa".into(), (Some("a".into()), None));
    all_flows.insert("fa".into());

    // Chain 2: 2 stocks + 1 flow = 25
    stock_to_outflows.insert("b".into(), vec!["fb".into()]);
    stock_to_inflows.insert("b".into(), vec![]);
    stock_to_inflows.insert("c".into(), vec!["fb".into()]);
    stock_to_outflows.insert("c".into(), vec![]);
    flow_to_stocks.insert("fb".into(), (Some("b".into()), Some("c".into())));
    all_flows.insert("fb".into());

    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );
    assert_eq!(chains.len(), 2);
    assert!(
        chains[0].importance >= chains[1].importance,
        "chains should be sorted descending by importance: {} vs {}",
        chains[0].importance,
        chains[1].importance
    );
    assert!((chains[0].importance - 25.0).abs() < f64::EPSILON);
    assert!((chains[1].importance - 15.0).abs() < f64::EPSILON);
}

#[test]
fn test_isolated_flow_importance_is_5() {
    let stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();
    all_flows.insert("lonely_flow".into());

    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );
    assert_eq!(chains.len(), 1);
    assert!((chains[0].importance - 5.0).abs() < f64::EPSILON);
}

/// A flow two stocks list on the same side (degenerate input) has one source
/// in the metadata (`flow_to_stocks`), so it belongs to that stock's chain
/// only; claiming it in both chains lays it out twice.
#[test]
fn test_detect_chains_claims_a_flow_only_for_its_metadata_stock() {
    let mut stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();

    for stock in ["a", "b"] {
        stock_to_outflows.insert(stock.into(), vec!["f".into()]);
        stock_to_inflows.insert(stock.into(), vec![]);
    }
    for stock in ["c", "d"] {
        stock_to_inflows.insert(stock.into(), vec!["g".into()]);
        stock_to_outflows.insert(stock.into(), vec![]);
    }
    flow_to_stocks.insert("f".into(), (Some("b".into()), None));
    flow_to_stocks.insert("g".into(), (None, Some("d".into())));
    all_flows.extend(["f".into(), "g".into()]);

    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );
    for (flow, stock) in [("f", "b"), ("g", "d")] {
        let claiming: Vec<&StockFlowChain> = chains
            .iter()
            .filter(|c| c.flows.iter().any(|x| x == flow))
            .collect();
        assert_eq!(claiming.len(), 1, "{flow} must be in exactly one chain");
        assert!(
            claiming[0].stocks.iter().any(|s| s == stock),
            "{flow} belongs to the chain of its metadata stock {stock}"
        );
    }
}

#[test]
fn test_ast_deps_exclude_builtins() {
    // A variable referencing TIME (a builtin) should not produce a connector
    // to TIME since TIME is not a model variable.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "rate".to_string(),
                equation: datamodel::Equation::Scalar("0.1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "output".to_string(),
                equation: datamodel::Equation::Scalar("rate * TIME".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    let output_deps = metadata.dep_graph.get("output").unwrap();
    assert!(output_deps.contains("rate"), "output should depend on rate");
    assert!(
        !output_deps.contains("time"),
        "output should NOT depend on builtin TIME"
    );
}

#[test]
fn test_ast_deps_no_false_positives() {
    // String heuristic would falsely match "birth" inside "birthday".
    // AST-based extraction should not.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "birth".to_string(),
                equation: datamodel::Equation::Scalar("10".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "birthday".to_string(),
                equation: datamodel::Equation::Scalar("365".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "output".to_string(),
                equation: datamodel::Equation::Scalar("birthday + 1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(3),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    let output_deps = metadata.dep_graph.get("output").unwrap();
    assert!(
        output_deps.contains("birthday"),
        "output should depend on birthday"
    );
    assert!(
        !output_deps.contains("birth"),
        "output should NOT falsely depend on birth (substring match)"
    );
}

#[test]
fn test_deps_fallback_on_compile_error() {
    // A model with a module referencing a nonexistent submodel should
    // gracefully fall back to string heuristic for dep extraction.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "x".to_string(),
                equation: datamodel::Equation::Scalar("1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Module(datamodel::Module {
                ident: "m".to_string(),
                model_name: "nonexistent_model".to_string(),
                documentation: String::new(),
                units: None,
                references: Vec::new(),
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "y".to_string(),
                equation: datamodel::Equation::Scalar("x + 1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(3),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let result = generate_layout(&project, TEST_MODEL, None);
    assert!(
        result.is_ok(),
        "layout should succeed despite compile error, via fallback"
    );
}

#[test]
fn test_ltm_fallback_on_sim_error() {
    // A model with loop_metadata but that can't be simulated should
    // fall back to persisted loop_metadata UIDs for feedback loops.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "x".to_string(),
                equation: datamodel::Equation::Scalar("y".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "y".to_string(),
                equation: datamodel::Equation::Scalar("x".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: vec![datamodel::LoopMetadata {
            uids: vec![1, 2],
            deleted: false,
            name: "R1".to_string(),
            description: String::new(),
        }],
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    // Should have fallen back to persisted metadata since this minimal
    // model doesn't have sim_specs and can't simulate.
    assert_eq!(metadata.feedback_loops.len(), 1);
    assert_eq!(metadata.feedback_loops[0].name, "R1");
}

#[test]
fn test_compute_metadata_returns_none_for_unknown_model() {
    let project = test_project(simple_model());
    assert!(compute_metadata(&project, "nonexistent", None).is_none());
}

#[test]
fn test_compute_metadata_falls_back_for_invalid_equation() {
    // A variable with an unparseable equation should still get
    // string-heuristic dependencies rather than being treated as a
    // constant.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "population".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec!["births".to_string()],
                outflows: vec![],
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "births".to_string(),
                equation: datamodel::Equation::Scalar(
                    "population *** totally_broken_syntax".to_string(),
                ),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    let births_deps = metadata.dep_graph.get("births").unwrap();
    assert!(
        births_deps.contains("population"),
        "births should depend on population via string-heuristic fallback, got: {:?}",
        births_deps,
    );
    assert!(
        !metadata.constants.contains("births"),
        "births should not be classified as a constant",
    );

    // population should also depend on births via structural inflows
    let pop_deps = metadata.dep_graph.get("population").unwrap();
    assert!(
        pop_deps.contains("births"),
        "population should depend on births via structural inflows, got: {:?}",
        pop_deps,
    );
}

#[test]
fn test_compute_metadata_excludes_non_model_deps() {
    // Equation text that mentions an identifier not in the model
    // (simulating a module output reference like "m·out" that
    // resolve_non_private_dependencies might pass through).
    // The dep graph should only contain identifiers for actual
    // rendered model variables.
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "x".to_string(),
                equation: datamodel::Equation::Scalar("phantom + 1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "y".to_string(),
                equation: datamodel::Equation::Scalar("x * 2".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(2),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let metadata = compute_metadata(&project, TEST_MODEL, None).unwrap();

    // "phantom" is not a model variable so should not appear in the dep graph
    let all_graph_nodes: BTreeSet<&String> = metadata
        .dep_graph
        .keys()
        .chain(metadata.dep_graph.values().flat_map(|deps| deps.iter()))
        .collect();
    assert!(
        !all_graph_nodes.contains(&"phantom".to_string()),
        "dep graph should not contain non-model identifiers, got: {:?}",
        all_graph_nodes,
    );

    // y should still depend on x (a real model variable)
    let y_deps = metadata.dep_graph.get("y").unwrap();
    assert!(
        y_deps.contains("x"),
        "y should depend on x, got: {:?}",
        y_deps,
    );

    // x should be a constant since its only dep (phantom) was filtered
    assert!(
        metadata.constants.contains("x"),
        "x should be a constant after filtering non-model deps",
    );
}

#[test]
fn test_resolve_model_name_returns_actual_name_for_main_alias() {
    let model = datamodel::Model {
        name: String::new(),
        sim_specs: None,
        variables: Vec::new().into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    // "main" should resolve to the empty string (the actual model name)
    assert_eq!(resolve_model_name(&project, "main"), "");
}

#[test]
fn test_resolve_model_name_passthrough_for_named_model() {
    let project = test_project(simple_model());
    assert_eq!(resolve_model_name(&project, TEST_MODEL), TEST_MODEL);
}

#[test]
fn test_resolve_model_name_passthrough_for_unknown_model() {
    let project = test_project(simple_model());
    assert_eq!(resolve_model_name(&project, "nonexistent"), "nonexistent");
}

#[test]
fn test_compute_metadata_with_main_alias() {
    let mut model = simple_model();
    model.name = String::new();
    let project = test_project(model);
    let metadata = compute_metadata(&project, "main", None);
    assert!(
        metadata.is_some(),
        "compute_metadata should work with 'main' alias for unnamed models"
    );
    let metadata = metadata.unwrap();
    assert!(!metadata.dep_graph.is_empty());
}

#[test]
fn test_module_root_and_output_refs_map_to_rendered_dependencies() {
    let all_idents: HashSet<String> = ["area", "hares", "lynxes"]
        .into_iter()
        .map(str::to_string)
        .collect();

    assert_eq!(
        rendered_dependency_ident("·area", "hares", &all_idents).as_deref(),
        Some("area"),
        "a leading module-root ref should map to the top-level variable",
    );
    assert_eq!(
        rendered_dependency_ident("lynxes·lynxes", "hares", &all_idents).as_deref(),
        Some("lynxes"),
        "a module output ref should map to the rendered module element",
    );
    assert_eq!(
        rendered_dependency_ident("hares·hare_density", "hares", &all_idents),
        None,
        "a module output ref that maps back to the dependent is a self-edge",
    );
}

/// When an aux references a module output via a dotted name
/// (e.g., `my_module.the_output` which canonicalizes to `my_module·the_output`),
/// the salsa AST path produces a dependency on the dotted form. The dep_graph
/// filter must map that back to the module name so the layout edge is preserved.
#[test]
fn test_module_output_dep_preserved_with_db_state() {
    use simlin_engine::db::{SimlinDb, sync_from_datamodel};

    // Submodel: has an output variable named "the_output"
    let submodel = datamodel::Model {
        name: "sub".to_string(),
        sim_specs: None,
        variables: vec![datamodel::Variable::Aux(datamodel::Aux {
            ident: "the_output".to_string(),
            equation: datamodel::Equation::Scalar("42".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: datamodel::Compat {
                visibility: datamodel::Visibility::Public,
                ..Default::default()
            },
            ai_state: None,
            uid: Some(10),
        })]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    // Main model: a module instance and an aux that references
    // my_module.the_output (canonicalized as my_module·the_output).
    let main_model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Module(datamodel::Module {
                ident: "my_module".to_string(),
                model_name: "sub".to_string(),
                documentation: String::new(),
                units: None,
                references: Vec::new(),
                ai_state: None,
                uid: Some(1),
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "consumer".to_string(),
                equation: datamodel::Equation::Scalar("my_module.the_output + 1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..Default::default()
                },
                ai_state: None,
                uid: Some(2),
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    let project = datamodel::Project {
        name: TEST_MODEL.to_string(),
        sim_specs: datamodel::SimSpecs::default(),
        dimensions: Vec::new(),
        units: Vec::new(),
        models: vec![main_model, submodel],
        source: None,
        ai_information: None,
    };

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel(&db, &project);
    let source_project = sync.project;

    let metadata = compute_metadata(&project, TEST_MODEL, Some((&mut db, source_project))).unwrap();

    // "consumer" should depend on "my_module" (the module variable),
    // not the unresolvable "my_module·the_output".
    let consumer_deps = metadata
        .dep_graph
        .get("consumer")
        .expect("consumer should be in the dep graph");
    assert!(
        consumer_deps.contains("my_module"),
        "consumer should depend on my_module via module output ref, got: {:?}",
        consumer_deps,
    );

    // The reverse dep_graph should also reflect this edge.
    let my_module_rdeps = metadata
        .reverse_dep_graph
        .get("my_module")
        .expect("my_module should be in the reverse dep graph");
    assert!(
        my_module_rdeps.contains("consumer"),
        "my_module reverse deps should include consumer, got: {:?}",
        my_module_rdeps,
    );

    // consumer should NOT be classified as a constant.
    assert!(
        !metadata.constants.contains("consumer"),
        "consumer has a dependency and should not be a constant",
    );
}
