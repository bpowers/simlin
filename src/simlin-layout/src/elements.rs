// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The elements of a diagram, as a model gives them: one per variable, the
//! clouds its flows need and the links its dependencies ask for.

use std::collections::{BTreeSet, HashSet};

use simlin_base::common::canonicalize;
use simlin_base::datamodel::view_element::{self, FlowPoint, LabelSide, LinkShape};
use simlin_base::datamodel::{self, ViewElement};

use super::metadata::ComputedMetadata;
use super::state::LayoutState;

/// Whether a stock's pipe to or from `flow` already draws that `stock` depends
/// on it.
fn pipe_draws(metadata: &ComputedMetadata, flow: &str, stock: &str) -> bool {
    [&metadata.stock_to_inflows, &metadata.stock_to_outflows]
        .into_iter()
        .filter_map(|lists| lists.get(stock))
        .any(|flows| flows.iter().any(|f| f == flow))
}

/// The dependencies a diagram draws links for, as (source, reader): every one
/// a pipe does not draw.
pub(crate) fn linked_dependencies(
    metadata: &ComputedMetadata,
) -> impl Iterator<Item = (&str, &str)> {
    metadata
        .dep_graph
        .iter()
        .flat_map(|(reader, sources)| {
            sources
                .iter()
                .map(move |source| (source.as_str(), reader.as_str()))
        })
        .filter(|(source, reader)| !pipe_draws(metadata, source, reader))
}

/// Create a link for every dependency a pipe does not already draw, straight:
/// its shape is chosen with everything else about the drawing. A dependency on
/// something the model does not draw gets none.
pub(crate) fn build_connectors(state: &mut LayoutState, metadata: &ComputedMetadata) {
    for (source, reader) in linked_dependencies(metadata) {
        let uids = (
            state.uid_manager.get_uid(source),
            state.uid_manager.get_uid(reader),
        );
        let (Some(from_uid), Some(to_uid)) = uids else {
            continue;
        };
        let uid = state.uid_manager.alloc("");
        state.elements.push(ViewElement::Link(view_element::Link {
            uid,
            from_uid,
            to_uid,
            shape: LinkShape::Straight,
            polarity: None,
        }));
    }
}

/// The variables drawn as a stack of copies: those with an apply-to-all or
/// arrayed equation, as the renderer decides it.
pub(crate) fn arrayed_idents(model: &datamodel::Model) -> HashSet<String> {
    model
        .variables
        .iter()
        .filter(|v| {
            matches!(
                v.get_equation(),
                Some(datamodel::Equation::ApplyToAll(..) | datamodel::Equation::Arrayed(..))
            )
        })
        .map(|v| canonicalize(v.get_ident()).into_owned())
        .collect()
}

/// An element for `var`, and a cloud for every flow end no stock takes that the
/// view `draws`, at the origin.
pub(crate) fn create_element(
    state: &mut LayoutState,
    metadata: &ComputedMetadata,
    var: &datamodel::Variable,
    draws: &dyn Fn(&str) -> bool,
) {
    let ident = canonicalize(var.get_ident()).into_owned();
    let uid = state.get_or_alloc_uid(&ident);
    let name = state.display_name(&ident);
    let label_side = LabelSide::Bottom;
    let (x, y) = (0.0, 0.0);
    let element = match var {
        datamodel::Variable::Stock(_) => ViewElement::Stock(view_element::Stock {
            name,
            uid,
            x,
            y,
            label_side,
            compat: None,
        }),
        datamodel::Variable::Aux(_) => ViewElement::Aux(view_element::Aux {
            name,
            uid,
            x,
            y,
            label_side,
            compat: None,
        }),
        datamodel::Variable::Module(_) => ViewElement::Module(view_element::Module {
            name,
            uid,
            x,
            y,
            label_side,
        }),
        datamodel::Variable::Flow(_) => {
            let (from, to) = metadata.connected_stocks(&ident);
            let ends = [from, to].map(|s| s.map(str::to_string));
            let mut points = Vec::with_capacity(2);
            for stock in ends {
                let end = match stock.filter(|stock| draws(stock)) {
                    Some(stock) => state.get_or_alloc_uid(&stock),
                    None => {
                        let cloud_uid = state.uid_manager.alloc("");
                        state.elements.push(ViewElement::Cloud(view_element::Cloud {
                            uid: cloud_uid,
                            flow_uid: uid,
                            x,
                            y,
                            compat: None,
                        }));
                        cloud_uid
                    }
                };
                points.push(FlowPoint {
                    x,
                    y,
                    attached_to_uid: Some(end),
                });
            }
            ViewElement::Flow(view_element::Flow {
                name,
                uid,
                x,
                y,
                label_side,
                points,
                compat: None,
                label_compat: None,
            })
        }
    };
    state.elements.push(element);
}

/// Hold every flow `include` selects (by uid) to the invariants of a flow's
/// geometry (`simlin_diagram::flow_geometry`): whatever a pass decided, its
/// pipes come out axis-aligned and attached, each valve on its pipe, off its
/// segment's ends -- where the editor would clamp a dragged valve -- and off
/// every other flow's pipe. A pipe the backbone routed holds them already.
pub(crate) fn finish_flow_geometry(
    elements: &mut [ViewElement],
    include: impl Fn(i32) -> bool + Copy,
) {
    simlin_diagram::flow_geometry::normalize_flow_geometry_where(elements, include);
    let pipes: Vec<(i32, Vec<FlowPoint>)> = elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Flow(f) => Some((f.uid, f.points.clone())),
            _ => None,
        })
        .collect();
    for element in elements.iter_mut() {
        if let ViewElement::Flow(f) = element
            && include(f.uid)
        {
            let others: Vec<&[FlowPoint]> = pipes
                .iter()
                .filter(|(uid, _)| *uid != f.uid)
                .map(|(_, points)| points.as_slice())
                .collect();
            let mut valve = (f.x, f.y);
            simlin_diagram::flow_geometry::settle_laid_out_valve(&f.points, &mut valve, &others);
            (f.x, f.y) = valve;
        }
    }
}

/// Ensure every stock/flow/aux/module variable in the model whose ident
/// `expected` accepts has a corresponding rendered view element: every
/// variable for a fresh layout, and for a sync the ones it must draw.
pub(crate) fn validate_view_completeness(
    state: &LayoutState,
    model: &datamodel::Model,
    expected: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let mut expected_stocks = BTreeSet::new();
    let mut expected_flows = BTreeSet::new();
    let mut expected_auxes = BTreeSet::new();
    let mut expected_modules = BTreeSet::new();

    for var in model
        .variables
        .iter()
        .filter(|v| expected(&canonicalize(v.get_ident())))
    {
        match var {
            datamodel::Variable::Stock(s) => {
                expected_stocks.insert(canonicalize(&s.ident).into_owned());
            }
            datamodel::Variable::Flow(f) => {
                expected_flows.insert(canonicalize(&f.ident).into_owned());
            }
            datamodel::Variable::Aux(a) => {
                expected_auxes.insert(canonicalize(&a.ident).into_owned());
            }
            datamodel::Variable::Module(m) => {
                expected_modules.insert(canonicalize(&m.ident).into_owned());
            }
        }
    }

    let mut found_stocks = BTreeSet::new();
    let mut found_flows = BTreeSet::new();
    let mut found_auxes = BTreeSet::new();
    let mut found_modules = BTreeSet::new();

    for elem in &state.elements {
        match elem {
            ViewElement::Stock(s) => {
                found_stocks.insert(canonicalize(&s.name).into_owned());
            }
            ViewElement::Flow(f) => {
                found_flows.insert(canonicalize(&f.name).into_owned());
            }
            ViewElement::Aux(a) => {
                found_auxes.insert(canonicalize(&a.name).into_owned());
            }
            ViewElement::Module(m) => {
                found_modules.insert(canonicalize(&m.name).into_owned());
            }
            _ => {}
        }
    }

    let mut missing = Vec::new();
    for ident in expected_stocks.difference(&found_stocks) {
        missing.push(format!("stock '{}'", ident));
    }
    for ident in expected_flows.difference(&found_flows) {
        missing.push(format!("flow '{}'", ident));
    }
    for ident in expected_auxes.difference(&found_auxes) {
        missing.push(format!("aux '{}'", ident));
    }
    for ident in expected_modules.difference(&found_modules) {
        missing.push(format!("module '{}'", ident));
    }

    if missing.is_empty() {
        return Ok(());
    }
    missing.sort();
    Err(format!(
        "layout incomplete: missing view elements for {}",
        missing.join(", ")
    ))
}
