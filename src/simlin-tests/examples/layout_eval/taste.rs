// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Metamorphic taste checks: degrade a good diagram in a way every modeler
//! would call worse, and record whether the cost agrees. See
//! `layout::taste` for the degradations.

use serde::{Deserialize, Serialize};
use simlin_base::datamodel::StockFlow;
use simlin_layout::cost::view_cost;
use simlin_layout::taste::{Degradation, degrade};

/// The smallest relative cost increase that counts as the cost noticing a
/// degradation. Anything below reads as indifference.
const NOTICE_RATIO: f64 = 0.01;

/// One degradation's outcome on one diagram.
#[derive(Serialize, Deserialize, Clone)]
pub struct TasteCheck {
    pub degradation: String,
    /// `degraded / original - 1`, or `None` when the degradation did not apply.
    pub delta_ratio: Option<f64>,
    /// Whether the cost charged the degradation by at least `NOTICE_RATIO`.
    pub noticed: Option<bool>,
}

/// Every battery degradation applied to `view`.
pub fn run_battery(view: &StockFlow, is_arrayed: &dyn Fn(&str) -> bool) -> Vec<TasteCheck> {
    let base = view_cost(view, is_arrayed).total();
    Degradation::battery()
        .iter()
        .map(|&d| {
            let degraded = degrade(view, d).map(|v| view_cost(&v, is_arrayed).total());
            // A zero-cost original has no ratio to speak of: any increase is
            // "noticed", measured against a small floor.
            let delta_ratio = degraded.map(|cost| (cost - base) / base.max(1e-3));
            TasteCheck {
                degradation: d.name().to_string(),
                delta_ratio,
                noticed: delta_ratio.map(|r| r >= NOTICE_RATIO),
            }
        })
        .collect()
}

/// `(noticed, applicable)` over a set of checks.
pub fn tally<'a>(checks: impl IntoIterator<Item = &'a TasteCheck>) -> (usize, usize) {
    checks
        .into_iter()
        .filter_map(|c| c.noticed)
        .fold((0, 0), |(n, a), noticed| (n + noticed as usize, a + 1))
}
