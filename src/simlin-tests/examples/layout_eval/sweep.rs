// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Lay models out: the per-seed sweep that characterizes the algorithm's
//! quality distribution, and the production call users actually get.

use std::time::Instant;

use rayon::prelude::*;
use simlin_base::datamodel;
use simlin_layout::config::LayoutConfig;
use simlin_layout::cost::view_cost;
use simlin_layout::eval_stats::{MetricSample, ModelStats};
use simlin_layout::{generate_best_layout, generate_layout_with_config};

use crate::corpus::{MAIN_MODEL, arrayed};

/// The seeds to sample: `0..m` and the one production draws from.
pub fn seed_set(m: u64) -> Vec<u64> {
    let mut seeds: std::collections::BTreeSet<u64> = (0..m).collect();
    seeds.insert(LayoutConfig::default().seed);
    seeds.into_iter().collect()
}

/// The layout config the sweep uses for one seed.
fn seed_config(seed: u64) -> LayoutConfig {
    LayoutConfig {
        seed,
        ..LayoutConfig::default()
    }
}

/// Lay out `project`'s main model once per seed, score each layout, and
/// summarize the samples.
///
/// The per-seed layouts run in parallel; the results are collapsed back into
/// seed order before summarizing, so every statistic is invariant to rayon's
/// scheduling. `generate_layout_with_config` is deterministic per seed (#633).
/// A seed whose layout fails is dropped with a WARN; a model that fails on
/// every seed yields empty `samples`, which the caller treats as a model-level
/// failure.
pub fn sweep_model(key: &str, project: &datamodel::Project, seeds: &[u64]) -> ModelStats {
    let is_arrayed = arrayed(project);
    let mut indexed: Vec<(u64, MetricSample)> = seeds
        .par_iter()
        .filter_map(|&seed| {
            match generate_layout_with_config(project, MAIN_MODEL, &seed_config(seed), None) {
                Ok(view) => {
                    let cost = view_cost(&view, &is_arrayed);
                    let total = cost.total();
                    Some((seed, MetricSample { seed, cost, total }))
                }
                Err(err) => {
                    eprintln!("WARN: {key} seed {seed} failed to lay out: {err}");
                    None
                }
            }
        })
        .collect();
    indexed.sort_by_key(|(seed, _)| *seed);
    let samples = indexed.into_iter().map(|(_, sample)| sample).collect();
    ModelStats::from_samples(key.to_string(), samples)
}

/// A regenerated view for one seed (the sweep keeps only scores, so renders
/// regenerate the layouts they draw). `None` (WARN-logged) on failure.
pub fn seed_view(
    key: &str,
    project: &datamodel::Project,
    seed: u64,
) -> Option<datamodel::StockFlow> {
    match generate_layout_with_config(project, MAIN_MODEL, &seed_config(seed), None) {
        Ok(view) => Some(view),
        Err(err) => {
            eprintln!("WARN: {key} seed {seed} failed to lay out: {err}");
            None
        }
    }
}

/// What production hands a user: `generate_best_layout`'s view and how long
/// the call took end to end, in milliseconds.
pub struct Production {
    pub view: datamodel::StockFlow,
    pub elapsed_ms: f64,
}

/// Run the production layout call once, timed. Models run one at a time, so
/// the timing is the call's own wall clock, not contended by other models.
pub fn production(key: &str, project: &datamodel::Project) -> Option<Production> {
    let start = Instant::now();
    match generate_best_layout(project, MAIN_MODEL, None) {
        Ok(view) => Some(Production {
            view,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        }),
        Err(err) => {
            eprintln!("WARN: {key} production layout failed: {err}");
            None
        }
    }
}
