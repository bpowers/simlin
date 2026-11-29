// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::*;
use crate::incremental::{build_stock_flow_from_state, diff_clouds, diff_connectors};
use crate::metadata::ComputedMetadata;
use crate::state::LayoutState;
use crate::text::default_wrapping;
use crate::uid::UidManager;
use simlin_base::datamodel;
use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::{self, FlowPoint, LabelSide, LinkShape};

pub(crate) fn test_project(model: datamodel::Model) -> datamodel::Project {
    let name = model.name.clone();
    datamodel::Project {
        name: name.clone(),
        sim_specs: datamodel::SimSpecs::default(),
        dimensions: Vec::new(),
        units: Vec::new(),
        models: vec![model],
        source: None,
        ai_information: None,
    }
}

/// Name used for test models -- matches the name in `simple_model()` and
/// inline test models so that `project.get_model(TEST_MODEL)` finds them.
pub(crate) const TEST_MODEL: &str = "test";

pub(crate) fn simple_model() -> datamodel::Model {
    datamodel::Model {
        name: "test".to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "population".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec!["births".to_string()],
                outflows: vec!["deaths".to_string()],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "births".to_string(),
                equation: datamodel::Equation::Scalar("population * birth_rate".to_string()),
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
                ident: "deaths".to_string(),
                equation: datamodel::Equation::Scalar("population * death_rate".to_string()),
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
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "birth_rate".to_string(),
                equation: datamodel::Equation::Scalar("0.03".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(4),
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "death_rate".to_string(),
                equation: datamodel::Equation::Scalar("0.01".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(5),
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    }
}

#[test]
fn test_generate_layout_empty() {
    let project = test_project(datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: Vec::new().into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    });
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    assert!(result.elements.is_empty());
    assert_eq!(result.zoom, 1.0);
}

#[test]
fn test_generate_layout_single_chain() {
    let project = test_project(simple_model());
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    assert!(!result.elements.is_empty());
    assert_eq!(result.zoom, 1.0);

    // Should have stocks, flows, auxes, clouds, and links
    let stock_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Stock(_)))
        .count();
    let flow_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Flow(_)))
        .count();
    let aux_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Aux(_)))
        .count();

    assert_eq!(stock_count, 1); // population
    assert_eq!(flow_count, 2); // births, deaths
    assert_eq!(aux_count, 2); // birth_rate, death_rate
}

#[test]
fn test_generate_layout_completeness() {
    let project = test_project(simple_model());
    let model = project.get_model(TEST_MODEL).unwrap();
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    // Every model variable should have a view element
    let element_names: HashSet<String> = result
        .elements
        .iter()
        .filter_map(|e| e.get_name().map(|n| canonicalize(n).into_owned()))
        .collect();

    for var in &model.variables {
        let ident = canonicalize(var.get_ident()).into_owned();
        assert!(
            element_names.contains(&ident),
            "missing view element for {}",
            ident
        );
    }
}

#[test]
fn test_coordinates_positive() {
    let project = test_project(simple_model());
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    for elem in &result.elements {
        match elem {
            ViewElement::Stock(s) => {
                assert!(s.x >= 0.0, "stock {} has negative x: {}", s.name, s.x);
                assert!(s.y >= 0.0, "stock {} has negative y: {}", s.name, s.y);
            }
            ViewElement::Flow(f) => {
                assert!(f.x >= 0.0, "flow {} has negative x: {}", f.name, f.x);
                assert!(f.y >= 0.0, "flow {} has negative y: {}", f.name, f.y);
            }
            ViewElement::Aux(a) => {
                assert!(a.x >= 0.0, "aux {} has negative x: {}", a.name, a.x);
                assert!(a.y >= 0.0, "aux {} has negative y: {}", a.name, a.y);
            }
            ViewElement::Cloud(c) => {
                assert!(c.x >= 0.0, "cloud {} has negative x: {}", c.uid, c.x);
                assert!(c.y >= 0.0, "cloud {} has negative y: {}", c.uid, c.y);
            }
            _ => {}
        }
    }
}

#[test]
fn test_no_duplicate_uids() {
    let project = test_project(simple_model());
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    let mut uids: HashSet<i32> = HashSet::new();
    for elem in &result.elements {
        let uid = elem.get_uid();
        assert!(uids.insert(uid), "duplicate UID: {}", uid);
    }
}

#[test]
fn test_viewbox_encompasses_elements() {
    let project = test_project(simple_model());
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    let vb = &result.view_box;
    assert!(vb.width > 0.0);
    assert!(vb.height > 0.0);

    for elem in &result.elements {
        match elem {
            ViewElement::Stock(s) => {
                assert!(
                    s.x <= vb.x + vb.width,
                    "stock x {} exceeds viewbox width {}",
                    s.x,
                    vb.width
                );
                assert!(
                    s.y <= vb.y + vb.height,
                    "stock y {} exceeds viewbox height {}",
                    s.y,
                    vb.height
                );
            }
            ViewElement::Flow(f) => {
                assert!(f.x <= vb.x + vb.width);
                assert!(f.y <= vb.y + vb.height);
            }
            ViewElement::Aux(a) => {
                assert!(a.x <= vb.x + vb.width);
                assert!(a.y <= vb.y + vb.height);
            }
            _ => {}
        }
    }
}

#[test]
fn test_flow_points_attached() {
    let project = test_project(simple_model());
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    for elem in &result.elements {
        if let ViewElement::Flow(flow) = elem {
            assert!(
                flow.points.len() >= 2,
                "flow {} has too few points",
                flow.name
            );
            // At least one endpoint should be attached
            let has_attachment = flow.points.iter().any(|p| p.attached_to_uid.is_some());
            assert!(
                has_attachment,
                "flow {} has no attached endpoints",
                flow.name
            );
        }
    }
}

#[test]
fn test_generate_layout_links_builtin_call_inputs_and_tables() {
    // The drawn counterpart of the metadata rows above: each name typed into
    // a builtin call or a LOOKUP gets its arrow, so none of them is parked as
    // an isolated variable.
    let table = datamodel::Variable::Aux(datamodel::Aux {
        ident: "effect_table".to_string(),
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
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            aux("ratio", "1"),
            aux("smoothing_time", "3"),
            table,
            aux("effect", "LOOKUP(effect_table, ratio)"),
            aux("perceived_effect", "SMTH1(effect, smoothing_time)"),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let view = generate_layout(&test_project(model), TEST_MODEL, None).unwrap();
    let uid_of = |name: &str| {
        view.elements
            .iter()
            .find(|e| e.get_name().is_some_and(|n| canonicalize(n) == name))
            .map(ViewElement::get_uid)
            .unwrap_or_else(|| panic!("{name} is drawn"))
    };
    let links: BTreeSet<(i32, i32)> = view
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Link(l) => Some((l.from_uid, l.to_uid)),
            _ => None,
        })
        .collect();
    for (from, to) in [
        ("effect_table", "effect"),
        ("ratio", "effect"),
        ("effect", "perceived_effect"),
        ("smoothing_time", "perceived_effect"),
    ] {
        assert!(
            links.contains(&(uid_of(from), uid_of(to))),
            "missing link {from} -> {to}"
        );
    }
}

pub(crate) fn make_aux(ident: &str, equation: &str) -> datamodel::Variable {
    datamodel::Variable::Aux(datamodel::Aux {
        ident: ident.to_string(),
        equation: datamodel::Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        compat: datamodel::Compat {
            visibility: datamodel::Visibility::Public,
            ..datamodel::Compat::default()
        },
        ai_state: None,
        uid: None,
    })
}

#[test]
fn test_generate_layout_aux_only() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "rate".to_string(),
                equation: datamodel::Equation::Scalar("0.5".to_string()),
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
                ident: "factor".to_string(),
                equation: datamodel::Equation::Scalar("rate * 2".to_string()),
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
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    assert_eq!(
        result
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Aux(_)))
            .count(),
        2
    );
}

#[test]
fn test_generate_layout_single_aux() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![datamodel::Variable::Aux(datamodel::Aux {
            ident: "x".to_string(),
            equation: datamodel::Equation::Scalar("42".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: datamodel::Compat {
                visibility: datamodel::Visibility::Public,
                ..datamodel::Compat::default()
            },
            ai_state: None,
            uid: Some(1),
        })]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    assert_eq!(result.elements.len(), 1);
}

#[test]
fn test_generate_layout_disconnected_stocks() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_a".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_b".to_string(),
                equation: datamodel::Equation::Scalar("200".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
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
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    let stocks: Vec<_> = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Stock(_)))
        .collect();
    assert_eq!(stocks.len(), 2);
}

#[test]
fn test_generate_layout_disconnected_chains_do_not_explode_apart() {
    let model = datamodel::Model {
        name: TEST_MODEL.to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_a".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_b".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(2),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_c".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(3),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "stock_d".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(4),
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };
    let project = test_project(model);
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    let stock_positions: Vec<(f64, f64)> = result
        .elements
        .iter()
        .filter_map(|e| {
            if let ViewElement::Stock(s) = e {
                Some((s.x, s.y))
            } else {
                None
            }
        })
        .collect();

    assert_eq!(stock_positions.len(), 4);

    let min_x = stock_positions
        .iter()
        .map(|(x, _)| *x)
        .fold(f64::INFINITY, f64::min);
    let max_x = stock_positions
        .iter()
        .map(|(x, _)| *x)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = stock_positions
        .iter()
        .map(|(_, y)| *y)
        .fold(f64::INFINITY, f64::min);
    let max_y = stock_positions
        .iter()
        .map(|(_, y)| *y)
        .fold(f64::NEG_INFINITY, f64::max);

    // Disconnected chains should remain in a reasonable neighborhood, not
    // be flung thousands of units apart by force configuration.
    assert!(
        max_x - min_x < 10_000.0,
        "x span too large: {}",
        max_x - min_x
    );
    assert!(
        max_y - min_y < 10_000.0,
        "y span too large: {}",
        max_y - min_y
    );
}

#[test]
fn test_connector_direction_dependency_to_dependent() {
    let project = test_project(simple_model());
    let model = project.get_model(TEST_MODEL).unwrap();
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();

    let uid_to_ident: HashMap<i32, String> = model
        .variables
        .iter()
        .filter_map(|var| match var {
            datamodel::Variable::Stock(s) => {
                s.uid.map(|uid| (uid, canonicalize(&s.ident).into_owned()))
            }
            datamodel::Variable::Flow(f) => {
                f.uid.map(|uid| (uid, canonicalize(&f.ident).into_owned()))
            }
            datamodel::Variable::Aux(a) => {
                a.uid.map(|uid| (uid, canonicalize(&a.ident).into_owned()))
            }
            datamodel::Variable::Module(_) => None,
        })
        .collect();

    let link_pairs: HashSet<(String, String)> = result
        .elements
        .iter()
        .filter_map(|elem| {
            if let ViewElement::Link(link) = elem {
                let from = uid_to_ident.get(&link.from_uid)?.clone();
                let to = uid_to_ident.get(&link.to_uid)?.clone();
                Some((from, to))
            } else {
                None
            }
        })
        .collect();

    assert!(
        link_pairs.contains(&("birth_rate".to_string(), "births".to_string())),
        "expected dependency link birth_rate -> births"
    );
    assert!(
        !link_pairs.contains(&("births".to_string(), "birth_rate".to_string())),
        "did not expect reversed dependency link births -> birth_rate"
    );
}

#[test]
fn test_generate_layout_includes_isolated_flows_when_stocks_exist() {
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
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    let flow_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Flow(_)))
        .count();
    assert_eq!(flow_count, 2, "expected both flows to be laid out");
}

#[test]
fn test_generate_layout_includes_module_elements_and_connectors() {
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
                compat: datamodel::Compat {
                    visibility: datamodel::Visibility::Public,
                    ..datamodel::Compat::default()
                },
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Module(datamodel::Module {
                ident: "m".to_string(),
                model_name: "submodel".to_string(),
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
                equation: datamodel::Equation::Scalar("x + m".to_string()),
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
    let result = generate_layout(&project, TEST_MODEL, None).unwrap();
    let element_uids: HashSet<i32> = result.elements.iter().map(|e| e.get_uid()).collect();

    // All link endpoints should reference rendered elements
    for elem in &result.elements {
        if let ViewElement::Link(link) = elem {
            assert!(
                element_uids.contains(&link.from_uid),
                "link from_uid {} should reference a rendered element",
                link.from_uid
            );
            assert!(
                element_uids.contains(&link.to_uid),
                "link to_uid {} should reference a rendered element",
                link.to_uid
            );
        }
    }

    // Module should produce a ViewElement::Module
    let module_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Module(_)))
        .count();
    assert_eq!(module_count, 1, "module 'm' should be rendered");

    // Auxiliaries should still be present
    let aux_count = result
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Aux(_)))
        .count();
    assert_eq!(aux_count, 2, "both auxiliaries should be rendered");

    // Module should have finite coordinates
    for elem in &result.elements {
        if let ViewElement::Module(m) = elem {
            assert!(
                m.x.is_finite() && m.y.is_finite(),
                "module '{}' should have finite coordinates",
                m.name
            );
        }
    }
}

/// sdCloud's `test_non_negative_all1.xmile` lists `OutFlow` as an outflow of
/// both `TestStock0` and `TestStock1`, and `if_else` of two others. The layout
/// emits each flow once, attached, and never a second detached copy.
#[test]
fn test_layout_emits_a_flow_listed_by_two_stocks_once() {
    const NON_NEGATIVE: &str = include_str!(
        "../../../test/test-models/tests/non_negative_all/test_non_negative_all1.xmile"
    );
    let project =
        simlin_formats::compat::open_xmile(&mut std::io::BufReader::new(NON_NEGATIVE.as_bytes()))
            .expect("fixture imports");
    let view = generate_layout(&project, "default", None).expect("layout");
    for name in ["outflow", "if_else"] {
        let count = view
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Flow(f) if canonicalize(&f.name) == name))
            .count();
        assert_eq!(count, 1, "flow {name} must be laid out once");
    }
    assert_eq!(
        simlin_diagram::flow_geometry::flow_invariant_violations(&view.elements.to_vec()),
        Vec::<String>::new()
    );
}

/// Build a LayoutState with known elements for deletion tests.
/// Layout: stock(uid=1) --flow(uid=2)--> with aux(uid=3) feeding
/// into the flow via a link, plus clouds on the flow endpoints,
/// and a link from aux to flow.
fn make_deletion_state() -> LayoutState {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    // Register named elements
    state.uid_manager.add(1, "population");
    state.uid_manager.add(2, "births");
    state.uid_manager.add(3, "birth_rate");
    // Unnamed elements (clouds and links) get sequential UIDs
    state.uid_manager.add(10, "");
    state.uid_manager.add(11, "");
    state.uid_manager.add(20, "");

    state
        .display_names
        .insert("population".into(), "population".into());
    state.display_names.insert("births".into(), "births".into());
    state
        .display_names
        .insert("birth_rate".into(), "birth_rate".into());

    // Stock
    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "population".into(),
        uid: 1,
        x: 100.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Flow
    state.elements.push(ViewElement::Flow(view_element::Flow {
        name: "births".into(),
        uid: 2,
        x: 50.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        points: vec![
            FlowPoint {
                x: 0.0,
                y: 100.0,
                attached_to_uid: Some(10),
            },
            FlowPoint {
                x: 100.0,
                y: 100.0,
                attached_to_uid: Some(1),
            },
        ],
        compat: None,
        label_compat: None,
    }));

    // Aux
    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "birth_rate".into(),
        uid: 3,
        x: 50.0,
        y: 50.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Source cloud for the flow
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: 10,
        flow_uid: 2,
        x: 0.0,
        y: 100.0,
        compat: None,
    }));

    // Sink cloud for the flow
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: 11,
        flow_uid: 2,
        x: 100.0,
        y: 100.0,
        compat: None,
    }));

    // Link from birth_rate(3) to births(2)
    state.elements.push(ViewElement::Link(view_element::Link {
        uid: 20,
        from_uid: 3,
        to_uid: 2,
        shape: LinkShape::Straight,
        polarity: None,
    }));

    state
}

#[test]
fn test_apply_deletion_removes_aux_element() {
    let mut state = make_deletion_state();

    let had_aux = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Aux(a) if a.uid == 3));
    assert!(had_aux, "precondition: aux should exist before deletion");

    state.apply_deletion("birth_rate");

    let has_aux = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Aux(a) if a.uid == 3));
    assert!(!has_aux, "aux element should be removed after deletion");
}

#[test]
fn test_apply_deletion_removes_links_referencing_deleted_uid() {
    let mut state = make_deletion_state();

    let link_count_before = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .count();
    assert_eq!(link_count_before, 1, "precondition: one link");

    // Delete the aux that is the source of the link
    state.apply_deletion("birth_rate");

    let link_count_after = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .count();
    assert_eq!(
        link_count_after, 0,
        "link from deleted element should be removed"
    );
}

#[test]
fn test_apply_deletion_removes_links_to_deleted_uid() {
    let mut state = make_deletion_state();

    // Delete the flow that is the target of the link
    state.apply_deletion("births");

    let link_count = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .count();
    assert_eq!(link_count, 0, "link to deleted element should be removed");
}

#[test]
fn test_apply_deletion_removes_clouds_for_deleted_flow() {
    let mut state = make_deletion_state();

    let cloud_count_before = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Cloud(_)))
        .count();
    assert_eq!(cloud_count_before, 2, "precondition: two clouds");

    state.apply_deletion("births");

    let cloud_count_after = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Cloud(_)))
        .count();
    assert_eq!(
        cloud_count_after, 0,
        "clouds for deleted flow should be removed"
    );
}

#[test]
fn test_apply_deletion_noop_for_unknown_ident() {
    let mut state = make_deletion_state();
    let elem_count_before = state.elements.len();

    state.apply_deletion("nonexistent_var");

    assert_eq!(
        state.elements.len(),
        elem_count_before,
        "deleting unknown ident should be a no-op"
    );
}

#[test]
fn test_apply_deletion_all_chain_elements() {
    let mut state = make_deletion_state();

    // Delete everything: aux, flow, stock -- order matters for
    // verifying cascading cleanup
    state.apply_deletion("birth_rate");
    state.apply_deletion("births");
    state.apply_deletion("population");

    assert!(
        state.elements.is_empty(),
        "all elements should be removed after deleting entire chain; remaining: {:?}",
        state
            .elements
            .iter()
            .map(|e| e.get_uid())
            .collect::<Vec<_>>()
    );
}

fn make_rename_state() -> LayoutState {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(5, "old_name");
    state
        .display_names
        .insert("old_name".into(), "Old Name".into());

    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "Old Name".into(),
        uid: 5,
        x: 150.0,
        y: 200.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    state
}

#[test]
fn test_apply_rename_updates_element_name() {
    let mut state = make_rename_state();

    state.apply_rename("old_name", "new_name", "New Name");

    let aux = state
        .elements
        .iter()
        .find(|e| e.get_uid() == 5)
        .expect("element should still exist");
    assert_eq!(aux.get_name(), Some(default_wrapping("New Name").as_str()));
}

#[test]
fn test_apply_rename_preserves_position_and_uid() {
    let mut state = make_rename_state();

    state.apply_rename("old_name", "new_name", "New Name");

    let elem = state.elements.iter().find(|e| e.get_uid() == 5);
    assert!(
        elem.is_some(),
        "element with original UID should still exist"
    );
}

#[test]
fn test_apply_rename_updates_uid_manager() {
    let mut state = make_rename_state();

    state.apply_rename("old_name", "new_name", "New Name");

    assert_eq!(state.uid_manager.get_uid("new_name"), Some(5));
    assert_eq!(state.uid_manager.get_uid("old_name"), None);
}

#[test]
fn test_apply_rename_updates_display_names() {
    let mut state = make_rename_state();

    state.apply_rename("old_name", "new_name", "New Name");

    assert_eq!(
        state.display_names.get("new_name"),
        Some(&"New Name".to_string())
    );
    assert_eq!(state.display_names.get("old_name"), None);
}

#[test]
fn test_apply_rename_noop_for_unknown_ident() {
    let mut state = make_rename_state();
    let elem_count_before = state.elements.len();

    state.apply_rename("nonexistent", "something", "Something");

    assert_eq!(state.elements.len(), elem_count_before);
    // Original element should be unchanged
    let aux = state
        .elements
        .iter()
        .find(|e| e.get_uid() == 5)
        .expect("original element should still exist");
    assert_eq!(aux.get_name(), Some("Old Name"));
}

#[test]
fn test_apply_rename_stock() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(1, "population");
    state
        .display_names
        .insert("population".into(), "Population".into());
    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "Population".into(),
        uid: 1,
        x: 100.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    state.apply_rename("population", "people", "People");

    let stock = state
        .elements
        .iter()
        .find(|e| e.get_uid() == 1)
        .expect("stock should still exist");
    assert_eq!(stock.get_name(), Some("People"));
    assert_eq!(state.uid_manager.get_uid("people"), Some(1));
    assert_eq!(state.uid_manager.get_uid("population"), None);
}

#[test]
fn test_apply_rename_flow() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(2, "births");
    state.display_names.insert("births".into(), "Births".into());
    state.elements.push(ViewElement::Flow(view_element::Flow {
        name: "Births".into(),
        uid: 2,
        x: 50.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        points: vec![],
        compat: None,
        label_compat: None,
    }));

    state.apply_rename("births", "arrivals", "Arrivals");

    let flow = state
        .elements
        .iter()
        .find(|e| e.get_uid() == 2)
        .expect("flow should still exist");
    assert_eq!(flow.get_name(), Some("Arrivals"));
    assert_eq!(state.uid_manager.get_uid("arrivals"), Some(2));
    assert_eq!(state.uid_manager.get_uid("births"), None);
}

// --- diff_connectors tests ---

/// Build a LayoutState and ComputedMetadata for connector diff tests.
///
/// Model:  birth_rate(3) -> births(2) -> population(1)
///                          death_rate(5) -> deaths(4) -> population(1)
///
/// Links: birth_rate->births (uid=20, Arc(45.0)),
///        death_rate->deaths (uid=21, Straight)
///
/// Stock-flow structural edges (population<->births, population<->deaths)
/// are NOT represented as links.
fn make_connector_diff_state() -> (LayoutState, ComputedMetadata) {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(1, "population");
    state.uid_manager.add(2, "births");
    state.uid_manager.add(3, "birth_rate");
    state.uid_manager.add(4, "deaths");
    state.uid_manager.add(5, "death_rate");
    state.uid_manager.add(20, "");
    state.uid_manager.add(21, "");

    state
        .display_names
        .insert("population".into(), "population".into());
    state.display_names.insert("births".into(), "births".into());
    state
        .display_names
        .insert("birth_rate".into(), "birth_rate".into());
    state.display_names.insert("deaths".into(), "deaths".into());
    state
        .display_names
        .insert("death_rate".into(), "death_rate".into());

    // Stock
    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "population".into(),
        uid: 1,
        x: 200.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Flow births
    state.elements.push(ViewElement::Flow(view_element::Flow {
        name: "births".into(),
        uid: 2,
        x: 100.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        points: vec![
            FlowPoint {
                x: 50.0,
                y: 100.0,
                attached_to_uid: None,
            },
            FlowPoint {
                x: 200.0,
                y: 100.0,
                attached_to_uid: Some(1),
            },
        ],
        compat: None,
        label_compat: None,
    }));

    // Aux birth_rate
    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "birth_rate".into(),
        uid: 3,
        x: 100.0,
        y: 50.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Flow deaths
    state.elements.push(ViewElement::Flow(view_element::Flow {
        name: "deaths".into(),
        uid: 4,
        x: 300.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        points: vec![
            FlowPoint {
                x: 200.0,
                y: 100.0,
                attached_to_uid: Some(1),
            },
            FlowPoint {
                x: 400.0,
                y: 100.0,
                attached_to_uid: None,
            },
        ],
        compat: None,
        label_compat: None,
    }));

    // Aux death_rate
    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "death_rate".into(),
        uid: 5,
        x: 300.0,
        y: 50.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Link: birth_rate -> births with custom Arc shape
    state.elements.push(ViewElement::Link(view_element::Link {
        uid: 20,
        from_uid: 3,
        to_uid: 2,
        shape: LinkShape::Arc(45.0),
        polarity: Some(view_element::LinkPolarity::Positive),
    }));

    // Link: death_rate -> deaths (straight)
    state.elements.push(ViewElement::Link(view_element::Link {
        uid: 21,
        from_uid: 5,
        to_uid: 4,
        shape: LinkShape::Straight,
        polarity: None,
    }));

    // Structural stock->flow links (population->births, population->deaths)
    // These use Arc shapes in the standard layout.
    state.uid_manager.add(22, "");
    state.uid_manager.add(23, "");
    state.elements.push(ViewElement::Link(view_element::Link {
        uid: 22,
        from_uid: 1,
        to_uid: 2,
        shape: LinkShape::Arc(-45.0),
        polarity: None,
    }));
    state.elements.push(ViewElement::Link(view_element::Link {
        uid: 23,
        from_uid: 1,
        to_uid: 4,
        shape: LinkShape::Arc(-45.0),
        polarity: None,
    }));

    // Build matching metadata
    let mut dep_graph = BTreeMap::new();
    // births depends on population and birth_rate
    dep_graph.insert(
        "births".into(),
        BTreeSet::from(["population".into(), "birth_rate".into()]),
    );
    // deaths depends on population and death_rate
    dep_graph.insert(
        "deaths".into(),
        BTreeSet::from(["population".into(), "death_rate".into()]),
    );
    // population depends on births and deaths (structural stock-flow edges)
    dep_graph.insert(
        "population".into(),
        BTreeSet::from(["births".into(), "deaths".into()]),
    );

    let metadata = ComputedMetadata {
        chains: Vec::new(),
        feedback_loops: Vec::new(),
        dominant_periods: Vec::new(),
        dep_graph,
        reverse_dep_graph: BTreeMap::new(),
        constants: BTreeSet::new(),
        stock_to_inflows: HashMap::from([("population".into(), vec!["births".into()])]),
        stock_to_outflows: HashMap::from([("population".into(), vec!["deaths".into()])]),
        flow_to_stocks: HashMap::from([
            ("births".into(), (None, Some("population".to_string()))),
            ("deaths".into(), (Some("population".to_string()), None)),
        ]),
    };

    (state, metadata)
}

#[test]
fn test_diff_connectors_preserves_existing_links() {
    let (mut state, metadata) = make_connector_diff_state();

    diff_connectors(&mut state, &metadata, |_, _| true, |_| false);

    // birth_rate(3)->births(2) should still exist with Arc(45.0) and Positive polarity
    let link_br = state
        .elements
        .iter()
        .find(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 3 && l.to_uid == 2));
    assert!(
        link_br.is_some(),
        "birth_rate->births link should be preserved"
    );
    if let Some(ViewElement::Link(l)) = link_br {
        assert_eq!(
            l.shape,
            LinkShape::Arc(45.0),
            "arc shape should be preserved"
        );
        assert_eq!(
            l.polarity,
            Some(view_element::LinkPolarity::Positive),
            "polarity should be preserved"
        );
    }

    // death_rate(5)->deaths(4) should still exist with Straight shape
    let link_dr = state
        .elements
        .iter()
        .find(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 5 && l.to_uid == 4));
    assert!(
        link_dr.is_some(),
        "death_rate->deaths link should be preserved"
    );
    if let Some(ViewElement::Link(l)) = link_dr {
        assert_eq!(
            l.shape,
            LinkShape::Straight,
            "straight shape should be preserved"
        );
        assert_eq!(l.polarity, None, "None polarity should be preserved");
    }
}

#[test]
fn test_diff_connectors_removes_stale_links() {
    let (mut state, mut metadata) = make_connector_diff_state();

    // Remove death_rate from the dep_graph for deaths, so the
    // death_rate->deaths link should be removed
    if let Some(deps) = metadata.dep_graph.get_mut("deaths") {
        deps.remove("death_rate");
    }

    diff_connectors(&mut state, &metadata, |_, _| true, |_| false);

    // death_rate->deaths link should no longer exist
    let link_dr = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 5 && l.to_uid == 4));
    assert!(!link_dr, "death_rate->deaths link should be removed");

    // birth_rate->births should still be preserved
    let link_br = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 3 && l.to_uid == 2));
    assert!(link_br, "birth_rate->births link should be preserved");
}

#[test]
fn test_diff_connectors_adds_new_links() {
    let (mut state, mut metadata) = make_connector_diff_state();

    // Add a new dependency: births also depends on death_rate (contrived)
    if let Some(deps) = metadata.dep_graph.get_mut("births") {
        deps.insert("death_rate".into());
    }

    let link_count_before = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .count();
    assert_eq!(link_count_before, 4, "precondition: four links");

    diff_connectors(&mut state, &metadata, |_, _| true, |_| false);

    // New link: death_rate(5)->births(2)
    let new_link = state
        .elements
        .iter()
        .find(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 5 && l.to_uid == 2));
    assert!(
        new_link.is_some(),
        "new death_rate->births link should be created"
    );
    if let Some(ViewElement::Link(l)) = new_link {
        assert_eq!(
            l.shape,
            LinkShape::Straight,
            "new non-structural link should be Straight"
        );
    }

    // Total should now be 5 links (4 existing + 1 new)
    let link_count_after = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .count();
    assert_eq!(link_count_after, 5, "should have five links after addition");
}

#[test]
fn test_diff_connectors_noop_same_dep_graph() {
    let (mut state, metadata) = make_connector_diff_state();

    // Snapshot element UIDs and link details before diff
    let links_before: Vec<(i32, i32, LinkShape)> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Link(l) => Some((l.from_uid, l.to_uid, l.shape.clone())),
            _ => None,
        })
        .collect();
    let total_before = state.elements.len();

    diff_connectors(&mut state, &metadata, |_, _| true, |_| false);

    let links_after: Vec<(i32, i32, LinkShape)> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Link(l) => Some((l.from_uid, l.to_uid, l.shape.clone())),
            _ => None,
        })
        .collect();
    let total_after = state.elements.len();

    assert_eq!(total_before, total_after, "element count should not change");

    // Every link from before should still be present with the same shape
    for (from, to, shape) in &links_before {
        let found = links_after
            .iter()
            .any(|(f, t, s)| f == from && t == to && s == shape);
        assert!(
            found,
            "link ({} -> {}) with shape {:?} should be preserved in no-op diff",
            from, to, shape
        );
    }
}

#[test]
fn test_diff_connectors_structural_flow_stock_skipped() {
    let (mut state, metadata) = make_connector_diff_state();

    diff_connectors(&mut state, &metadata, |_, _| true, |_| false);

    // births(2)->population(1) is structural flow->stock. The dep_graph
    // has this as population depending on births, which would be
    // from=births(2), to=population(1). This direction is filtered by
    // is_structural_flow_stock, so no link should exist.
    let flow_to_stock_link = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 2 && l.to_uid == 1));
    assert!(
        !flow_to_stock_link,
        "structural flow->stock edge should not be represented as a link"
    );

    // But population(1)->births(2) is structural stock->flow. This
    // SHOULD have an Arc link, matching build_connectors behavior.
    let stock_to_flow_link = state
        .elements
        .iter()
        .find(|e| matches!(e, ViewElement::Link(l) if l.from_uid == 1 && l.to_uid == 2));
    assert!(
        stock_to_flow_link.is_some(),
        "structural stock->flow edge should have an Arc link"
    );
    if let Some(ViewElement::Link(l)) = stock_to_flow_link {
        assert!(
            matches!(l.shape, LinkShape::Arc(_)),
            "structural stock->flow link should have Arc shape, got {:?}",
            l.shape
        );
    }
}

// --- diff_clouds tests ---

#[test]
fn test_diff_clouds_preserves_needed_clouds() {
    let (mut state, metadata) = make_connector_diff_state();

    // Add clouds for births flow (source cloud, no from_stock)
    let cloud_uid = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: cloud_uid,
        flow_uid: 2,
        x: 50.0,
        y: 100.0,
        compat: None,
    }));

    diff_clouds(&mut state, &metadata);

    // The source cloud for births should still exist (births has no from_stock)
    let has_births_cloud = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Cloud(c) if c.flow_uid == 2));
    assert!(
        has_births_cloud,
        "source cloud for births should be preserved"
    );
}

#[test]
fn test_diff_clouds_removes_unneeded_clouds() {
    let (mut state, mut metadata) = make_connector_diff_state();

    // Add source cloud for births
    let cloud_uid = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: cloud_uid,
        flow_uid: 2,
        x: 50.0,
        y: 100.0,
        compat: None,
    }));

    // Now change metadata so births has BOTH endpoints connected
    metadata.flow_to_stocks.insert(
        "births".into(),
        (
            Some("other_stock".to_string()),
            Some("population".to_string()),
        ),
    );
    let uid = state.uid_manager.alloc("other_stock");
    state
        .elements
        .push(test_support::stock_at(uid, "other_stock", 50.0, 100.0));

    diff_clouds(&mut state, &metadata);

    // Cloud for births should be removed since both endpoints are connected
    let has_births_cloud = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Cloud(c) if c.flow_uid == 2));
    assert!(
        !has_births_cloud,
        "cloud for births should be removed when both endpoints are connected"
    );
}

#[test]
fn test_diff_clouds_creates_new_clouds() {
    let (mut state, mut metadata) = make_connector_diff_state();

    // Set deaths to have no to_stock (sink cloud needed) and no existing cloud
    metadata
        .flow_to_stocks
        .insert("deaths".into(), (Some("population".to_string()), None));

    // Verify no cloud for deaths exists yet
    let has_deaths_cloud_before = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Cloud(c) if c.flow_uid == 4));
    assert!(!has_deaths_cloud_before, "precondition: no deaths cloud");

    diff_clouds(&mut state, &metadata);

    // A sink cloud for deaths should now exist
    let has_deaths_cloud = state
        .elements
        .iter()
        .any(|e| matches!(e, ViewElement::Cloud(c) if c.flow_uid == 4));
    assert!(has_deaths_cloud, "sink cloud for deaths should be created");
}

#[test]
fn test_diff_clouds_noop_when_unchanged() {
    let (mut state, metadata) = make_connector_diff_state();

    // Add source cloud for births (matching metadata: births has no from_stock)
    let cloud_uid_births = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: cloud_uid_births,
        flow_uid: 2,
        x: 50.0,
        y: 100.0,
        compat: None,
    }));

    // Add sink cloud for deaths (matching metadata: deaths has no to_stock)
    let cloud_uid_deaths = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: cloud_uid_deaths,
        flow_uid: 4,
        x: 400.0,
        y: 100.0,
        compat: None,
    }));

    let cloud_count_before = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Cloud(_)))
        .count();

    diff_clouds(&mut state, &metadata);

    let cloud_count_after = state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Cloud(_)))
        .count();

    assert_eq!(
        cloud_count_before, cloud_count_after,
        "cloud count should not change when metadata is unchanged"
    );
}

// -- diff_clouds role-based preservation tests --

/// When a flow transitions from 2 clouds to 1 (source end gets connected to a
/// stock), the preserved cloud should be the one at the *sink* end — not
/// whichever happens to appear first in the element list.
#[test]
fn test_diff_clouds_preserves_correct_role_on_reduction() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(1, "stock_a");
    state.uid_manager.add(2, "my_flow");

    // Stock at x=400 (will be connected to flow's sink end)
    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "stock_a".into(),
        uid: 1,
        x: 400.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Flow from (50,100) to (350,100)
    state.elements.push(ViewElement::Flow(view_element::Flow {
        name: "my_flow".into(),
        uid: 2,
        x: 200.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        points: vec![
            FlowPoint {
                x: 50.0,
                y: 100.0,
                attached_to_uid: None,
            },
            FlowPoint {
                x: 350.0,
                y: 100.0,
                attached_to_uid: None,
            },
        ],
        compat: None,
        label_compat: None,
    }));

    // Source cloud at source end (50, 100) — pushed first
    let source_cloud_uid = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: source_cloud_uid,
        flow_uid: 2,
        x: 50.0,
        y: 100.0,
        compat: None,
    }));

    // Sink cloud at sink end (350, 100) — pushed second
    let sink_cloud_uid = state.uid_manager.alloc("");
    state.elements.push(ViewElement::Cloud(view_element::Cloud {
        uid: sink_cloud_uid,
        flow_uid: 2,
        x: 350.0,
        y: 100.0,
        compat: None,
    }));

    // Metadata: source end is now connected to stock_a, only sink cloud needed
    let metadata = ComputedMetadata {
        chains: Vec::new(),
        feedback_loops: Vec::new(),
        dominant_periods: Vec::new(),
        dep_graph: BTreeMap::new(),
        reverse_dep_graph: BTreeMap::new(),
        constants: BTreeSet::new(),
        stock_to_inflows: HashMap::new(),
        stock_to_outflows: HashMap::from([("stock_a".into(), vec!["my_flow".into()])]),
        flow_to_stocks: HashMap::from([("my_flow".into(), (Some("stock_a".to_string()), None))]),
    };

    diff_clouds(&mut state, &metadata);

    // Should have exactly 1 cloud remaining
    let clouds: Vec<_> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Cloud(c) if c.flow_uid == 2 => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(
        clouds.len(),
        1,
        "should have exactly 1 cloud after reduction"
    );

    // The preserved cloud should be near the sink end (350, 100), not the source end (50, 100)
    let cloud = clouds[0];
    assert!(
        (cloud.x - 350.0).abs() < 1.0,
        "preserved cloud should be at sink position (350), not source (50); got x={}",
        cloud.x
    );
}

// -- identify_new_elements tests --

/// Build a LayoutState with elements for stocks S1/S2 and aux A1,
/// then check that a model adding A2 and F1 identifies them correctly.
#[test]
fn test_identify_new_elements_partial_overlap() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    // Register existing elements: stocks s1, s2 and aux a1
    state.uid_manager.add(1, "s1");
    state.uid_manager.add(2, "s2");
    state.uid_manager.add(3, "a1");

    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "s1".into(),
        uid: 1,
        x: 100.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));
    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "s2".into(),
        uid: 2,
        x: 200.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));
    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "a1".into(),
        uid: 3,
        x: 150.0,
        y: 50.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    // Model has s1, s2, a1 (existing) + a2 and f1 (new)
    let model = datamodel::Model {
        name: "test".to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "s1".to_string(),
                equation: datamodel::Equation::Scalar("0".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec!["f1".to_string()],
                outflows: vec![],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "s2".to_string(),
                equation: datamodel::Equation::Scalar("0".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: Some(2),
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "a1".to_string(),
                equation: datamodel::Equation::Scalar("1".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: Some(3),
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "a2".to_string(),
                equation: datamodel::Equation::Scalar("2".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "f1".to_string(),
                equation: datamodel::Equation::Scalar("a2".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    let result = state.identify_new_elements(&model);

    assert!(
        result.new_stocks.is_empty(),
        "s1 and s2 already exist, no new stocks"
    );
    assert_eq!(result.new_auxes, vec!["a2"]);
    assert_eq!(result.new_flows, vec!["f1"]);
    assert!(result.new_modules.is_empty());
}

/// When all model variables already have elements in state,
/// identify_new_elements should return empty lists.
#[test]
fn test_identify_new_elements_all_present() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    state.uid_manager.add(1, "population");
    state.uid_manager.add(2, "growth");

    state.elements.push(ViewElement::Stock(view_element::Stock {
        name: "population".into(),
        uid: 1,
        x: 100.0,
        y: 100.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));
    state.elements.push(ViewElement::Aux(view_element::Aux {
        name: "growth".into(),
        uid: 2,
        x: 50.0,
        y: 50.0,
        label_side: LabelSide::Bottom,
        compat: None,
    }));

    let model = datamodel::Model {
        name: "test".to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "population".to_string(),
                equation: datamodel::Equation::Scalar("100".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec![],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: Some(1),
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "growth".to_string(),
                equation: datamodel::Equation::Scalar("0.05".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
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

    let result = state.identify_new_elements(&model);
    for idents in [
        result.new_stocks,
        result.new_flows,
        result.new_auxes,
        result.new_modules,
    ] {
        assert_eq!(idents, Vec::<String>::new());
    }
}

/// When the LayoutState is empty, every model variable should be new.
#[test]
fn test_identify_new_elements_empty_state() {
    let state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    let model = datamodel::Model {
        name: "test".to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "susceptible".to_string(),
                equation: datamodel::Equation::Scalar("1000".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec![],
                outflows: vec!["infection".to_string()],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "infection".to_string(),
                equation: datamodel::Equation::Scalar("susceptible * contact_rate".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "contact_rate".to_string(),
                equation: datamodel::Equation::Scalar("0.05".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
            datamodel::Variable::Module(datamodel::Module {
                ident: "vaccination".to_string(),
                model_name: "vaccination_model".to_string(),
                documentation: String::new(),
                units: None,
                references: vec![],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }),
        ]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    let result = state.identify_new_elements(&model);

    assert_eq!(result.new_stocks, vec!["susceptible"]);
    assert_eq!(result.new_flows, vec!["infection"]);
    assert_eq!(result.new_auxes, vec!["contact_rate"]);
    assert_eq!(result.new_modules, vec!["vaccination"]);
}

/// When a UID exists in uid_manager but no element in elements has that UID,
/// the variable should be treated as new.
#[test]
fn test_identify_new_elements_uid_exists_but_no_element() {
    let mut state = LayoutState {
        uid_manager: UidManager::new(),
        display_names: HashMap::new(),
        elements: Vec::new(),
    };

    // UID is registered but there is no corresponding ViewElement
    state.uid_manager.add(10, "orphan_aux");

    let model = datamodel::Model {
        name: "test".to_string(),
        sim_specs: None,
        variables: vec![datamodel::Variable::Aux(datamodel::Aux {
            ident: "orphan_aux".to_string(),
            equation: datamodel::Equation::Scalar("1".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: datamodel::Compat::default(),
            ai_state: None,
            uid: Some(10),
        })]
        .into(),
        views: Vec::new(),
        loop_metadata: Vec::new(),
        groups: Vec::new(),
        macro_spec: None,
    };

    let result = state.identify_new_elements(&model);
    assert_eq!(
        result.new_auxes,
        vec!["orphan_aux"],
        "should be new when UID exists but no element"
    );
}

/// Find a stock view element by canonical name.
fn find_stock<'a>(view: &'a datamodel::StockFlow, name: &str) -> Option<&'a view_element::Stock> {
    view.elements.iter().find_map(|e| {
        if let ViewElement::Stock(s) = e
            && canonicalize(&s.name) == name
        {
            Some(s)
        } else {
            None
        }
    })
}

/// Find a flow view element by canonical name.
fn find_flow<'a>(view: &'a datamodel::StockFlow, name: &str) -> Option<&'a view_element::Flow> {
    view.elements.iter().find_map(|e| {
        if let ViewElement::Flow(f) = e
            && canonicalize(&f.name) == name
        {
            Some(f)
        } else {
            None
        }
    })
}

#[path = "layout_review_tests.rs"]
mod review_tests;

#[path = "layout_label_tests.rs"]
mod label_tests;

#[path = "layout_flow_geometry_tests.rs"]
mod flow_geometry_tests;

#[path = "layout_flow_tests.rs"]
mod flow_tests;
