// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A model's stock-and-flow diagram laid out: whole, or kept in line with the
//! model after an edit without moving what the edit did not touch.
//!
//! A diagram is searched for: `cost` says what a drawn diagram costs its reader,
//! and `anneal` looks for the cheapest over everything a modeler decides about
//! one. `compose` draws a whole diagram that way and `insert` sets new elements
//! into one already drawn.

#![forbid(unsafe_code)]

mod anneal;
mod arrange;
mod backbone;
mod compose;
pub mod config;
pub mod cost;
mod detect_ltm_loops;
#[cfg(any(test, feature = "layout_eval"))]
pub mod edit_audit;
#[cfg(any(test, feature = "layout_eval"))]
pub mod edit_scenarios;
mod elements;
#[cfg(any(test, feature = "layout_eval"))]
pub mod eval_stats;
mod ghosts;
mod incremental;
mod insert;
pub mod metadata;
mod near;
mod scene;
mod state;
#[cfg(any(test, feature = "layout_eval"))]
pub mod taste;
pub mod text;
mod uid;

use std::collections::HashSet;

use simlin_base::common::canonicalize;
use simlin_base::datamodel;
use simlin_base::datamodel::Rect;

use self::config::{LayoutConfig, LayoutSearch};
use self::elements::{
    arrayed_idents, build_connectors, create_element, finish_flow_geometry,
    validate_view_completeness,
};
pub use self::incremental::incremental_layout;
use self::metadata::ComputedMetadata;
pub use self::metadata::{compute_dependency_metadata, compute_layout_metadata, compute_metadata};
use self::state::LayoutState;

/// `view` with every name sided and wrapped as a diagram drawn here would have
/// it, and nothing else changed: what an arrangement made in another tool, whose
/// names are drawn differently, is worth as an arrangement.
#[cfg(any(test, feature = "layout_eval"))]
pub fn with_names_placed(
    view: &datamodel::StockFlow,
    is_arrayed: &(dyn Fn(&str) -> bool + Sync),
) -> datamodel::StockFlow {
    compose::with_names_placed(view, is_arrayed)
}

/// Space kept between a diagram and the corner its coordinates start from.
const PAGE_MARGIN: f64 = 40.0;

/// A complete diagram of `model`, from scratch.
pub fn fresh_layout(
    model: &datamodel::Model,
    metadata: &ComputedMetadata,
    config: &LayoutConfig,
) -> Result<datamodel::StockFlow, String> {
    let mut state = LayoutState::new(model);
    let mut seen = HashSet::new();
    for var in &model.variables {
        // Of two variables sharing an ident the first is the one drawn.
        if seen.insert(canonicalize(var.get_ident()).into_owned()) {
            create_element(&mut state, metadata, var, &|_| true);
        }
    }
    build_connectors(&mut state, metadata);

    let arrayed = arrayed_idents(model);
    let is_arrayed = |name: &str| arrayed.contains(canonicalize(name).as_ref());
    let race = match config.search {
        LayoutSearch::Quick => compose::Race::quick(),
        LayoutSearch::Thorough => compose::Race::thorough(),
    };
    let page = compose::compose(
        &mut state.elements,
        &is_arrayed,
        &race,
        config.seed,
        PAGE_MARGIN,
    );
    finish_flow_geometry(&mut state.elements, |_| true);
    validate_view_completeness(&state, model, |_| true)?;

    Ok(datamodel::StockFlow {
        name: None,
        elements: state.elements.into(),
        view_box: page.map_or(
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            |page| Rect {
                x: 0.0,
                y: 0.0,
                width: page.right + PAGE_MARGIN,
                height: page.bottom + PAGE_MARGIN,
            },
        ),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    })
}

/// A complete diagram of a model, made quickly: sound, and not searched for as
/// long as [`generate_best_layout`]'s.
pub fn generate_layout(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Result<datamodel::StockFlow, String> {
    let config = LayoutConfig {
        search: LayoutSearch::Quick,
        ..LayoutConfig::default()
    };
    generate_layout_with_config(project, model_name, &config, db_state)
}

/// A complete diagram of a model, the best the layout can make: what a user
/// gets.
pub fn generate_best_layout(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Result<datamodel::StockFlow, String> {
    generate_layout_with_config(project, model_name, &LayoutConfig::default(), db_state)
}

/// A complete diagram of a model, made as `config` says.
pub fn generate_layout_with_config(
    project: &datamodel::Project,
    model_name: &str,
    config: &LayoutConfig,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Result<datamodel::StockFlow, String> {
    let not_found = || format!("model '{}' not found in project", model_name);
    let model = project.get_model(model_name).ok_or_else(not_found)?;
    let metadata =
        compute_dependency_metadata(project, model_name, db_state).ok_or_else(not_found)?;
    fresh_layout(model, &metadata, config)
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod layout_branching_tests;

#[cfg(test)]
mod random_model_tests;
