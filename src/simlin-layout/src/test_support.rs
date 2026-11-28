// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Models and views this crate's tests share.

use simlin_base::datamodel::view_element::{self, FlowPoint, LabelSide, LinkShape};
use simlin_base::datamodel::{self, StockFlow, ViewElement};

pub(crate) const MODEL: &str = "main";

/// Published models whose shipped views between them hold every kind of element
/// and link a view can: feedback loops and side flows, modules, aliases, and
/// arrayed variables.
pub(crate) const DRAWN: [&str; 6] = [
    "default_projects/fishbanks/model.xmile",
    "test/test-models/samples/SIR/SIR.stmx",
    "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
    "test/alias1/alias1.stmx",
    "test/cross_element_ltm/cross_element.stmx",
    "test/metasd/social-network-valuation/groupon 1.mdl",
];

pub(crate) fn load(rel: &str) -> datamodel::Project {
    let path = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    if rel.ends_with(".mdl") {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        simlin_formats::compat::open_vensim(&text).unwrap_or_else(|e| panic!("{path}: {e:?}"))
    } else {
        let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        simlin_formats::compat::open_xmile(&mut std::io::BufReader::new(file))
            .unwrap_or_else(|e| panic!("{path}: {e:?}"))
    }
}

/// The view a project ships.
pub(crate) fn shipped(project: &datamodel::Project) -> StockFlow {
    match project.get_model(MODEL).and_then(|m| m.views.first()) {
        Some(datamodel::View::StockFlow(sf)) => sf.clone(),
        None => panic!("the project ships no view"),
    }
}

/// Which variables a project's main model draws as a stack of copies.
pub(crate) fn arrayed(project: &datamodel::Project) -> impl Fn(&str) -> bool + Sync + use<> {
    let idents = crate::elements::arrayed_idents(project.get_model(MODEL).expect("a main model"));
    move |name| idents.contains(simlin_base::common::canonicalize(name).as_ref())
}

pub(crate) fn project(variables: Vec<datamodel::Variable>) -> datamodel::Project {
    datamodel::Project {
        name: "test".to_string(),
        sim_specs: datamodel::SimSpecs::default(),
        dimensions: Vec::new(),
        units: Vec::new(),
        models: vec![datamodel::Model {
            name: MODEL.to_string(),
            sim_specs: None,
            variables: variables.into(),
            views: Vec::new(),
            loop_metadata: Vec::new(),
            groups: Vec::new(),
            macro_spec: None,
        }],
        source: None,
        ai_information: None,
    }
}

pub(crate) fn stock(ident: &str, inflows: &[&str], outflows: &[&str]) -> datamodel::Variable {
    datamodel::Variable::Stock(datamodel::Stock {
        ident: ident.to_string(),
        equation: datamodel::Equation::Scalar("100".to_string()),
        documentation: String::new(),
        units: None,
        inflows: inflows.iter().map(|s| s.to_string()).collect(),
        outflows: outflows.iter().map(|s| s.to_string()).collect(),
        compat: datamodel::Compat::default(),
        ai_state: None,
        uid: None,
    })
}

pub(crate) fn flow(ident: &str, equation: &str) -> datamodel::Variable {
    datamodel::Variable::Flow(datamodel::Flow {
        ident: ident.to_string(),
        equation: datamodel::Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        compat: datamodel::Compat::default(),
        ai_state: None,
        uid: None,
    })
}

pub(crate) fn aux(ident: &str, equation: &str) -> datamodel::Variable {
    datamodel::Variable::Aux(datamodel::Aux {
        ident: ident.to_string(),
        equation: datamodel::Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        compat: datamodel::Compat::default(),
        ai_state: None,
        uid: None,
    })
}

/// Elements drawn by hand, for tests of what a drawing costs.
pub(crate) fn aux_at(uid: i32, name: &str, x: f64, y: f64) -> ViewElement {
    ViewElement::Aux(view_element::Aux {
        name: name.to_string(),
        uid,
        x,
        y,
        label_side: LabelSide::Bottom,
        compat: None,
    })
}

pub(crate) fn stock_at(uid: i32, name: &str, x: f64, y: f64) -> ViewElement {
    ViewElement::Stock(view_element::Stock {
        name: name.to_string(),
        uid,
        x,
        y,
        label_side: LabelSide::Bottom,
        compat: None,
    })
}

pub(crate) fn cloud_at(uid: i32, flow_uid: i32, x: f64, y: f64) -> ViewElement {
    ViewElement::Cloud(view_element::Cloud {
        uid,
        flow_uid,
        x,
        y,
        compat: None,
    })
}

pub(crate) fn alias_at(uid: i32, alias_of_uid: i32, x: f64, y: f64) -> ViewElement {
    ViewElement::Alias(view_element::Alias {
        uid,
        alias_of_uid,
        x,
        y,
        label_side: LabelSide::Bottom,
        compat: None,
    })
}

pub(crate) fn link(uid: i32, from_uid: i32, to_uid: i32, shape: LinkShape) -> ViewElement {
    ViewElement::Link(view_element::Link {
        uid,
        from_uid,
        to_uid,
        shape,
        polarity: None,
    })
}

/// A flow with its valve at `valve`, its ends attached to `ends`.
pub(crate) fn flow_at(
    uid: i32,
    name: &str,
    valve: (f64, f64),
    pipe: &[(f64, f64)],
    ends: [i32; 2],
) -> ViewElement {
    let last = pipe.len() - 1;
    ViewElement::Flow(view_element::Flow {
        name: name.to_string(),
        uid,
        x: valve.0,
        y: valve.1,
        label_side: LabelSide::Bottom,
        points: pipe
            .iter()
            .enumerate()
            .map(|(k, &(x, y))| FlowPoint {
                x,
                y,
                attached_to_uid: match k {
                    0 => Some(ends[0]),
                    k if k == last => Some(ends[1]),
                    _ => None,
                },
            })
            .collect(),
        compat: None,
        label_compat: None,
    })
}
