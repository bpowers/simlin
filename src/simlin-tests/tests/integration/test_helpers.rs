// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Shared test helpers for integration tests.
//!
//! Extracted from `simulate.rs` so that multiple integration test files
//! (simulate.rs, simulate_systems.rs, etc.) can share the comparison logic.

use simlin_base::Results;
use simlin_base::common::{Canonical, Ident};
use simlin_base::datamodel;
use simlin_base::float::approx_eq_eps;
use simlin_engine::Simulation;

/// Columns that are vendor-specific or otherwise not important for
/// simulation correctness.
const IGNORABLE_COLS: &[&str] = &["saveper", "initial_time", "final_time", "time_step"];

/// Check if a variable name is a Vensim-specific internal delay/smooth variable.
/// These have formats like "#d8>DELAY3#[A1]" or "#d8>DELAY3>RT2#[A1]".
fn is_vensim_internal_module_var(name: &str) -> bool {
    name.starts_with('#') && name.contains('>')
}

/// What a run of `project`'s `main` gives, made as every host makes one.
pub fn simulated(project: &datamodel::Project) -> Results {
    try_simulated(project).unwrap_or_else(|e| panic!("the model does not run: {e}"))
}

/// [`simulated`], or why there is no run of it.
pub fn try_simulated(project: &datamodel::Project) -> simlin_base::Result<Results> {
    let mut run = Simulation::compile(project, "main")?.run()?;
    run.run_to_end()?;
    Ok(run.into_results())
}

/// Whether `ident` names an element of one of the excluded base variables.
/// A base name `"y"` excludes the scalar `y` and every arrayed element
/// `y[a1]`, `y[a2]`, ... (the `.dat`/results key form), so a single
/// not-yet-supported variable can be carved out of a comparison without
/// weakening the gate for every other variable.
fn is_excluded_var(ident: &str, excluded: &[&str]) -> bool {
    excluded.iter().any(|&base| {
        ident == base
            || ident
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('['))
    })
}

/// Each series of `expected` that `results` lacks or holds another value
/// for, with what differs, in `expected`'s key order: the comparison
/// [`ensure_results`] asserts, as a list. A series is compared at every step
/// both hold; the step counts are the caller's to check.
pub fn series_that_differ(
    expected: &Results,
    results: &Results,
    excluded: &[&str],
) -> Vec<(String, String)> {
    let mut differ = Vec::new();
    for ident in expected.offsets.keys() {
        if is_excluded_var(ident.as_str(), excluded) {
            continue;
        }
        if !results.offsets.contains_key(ident)
            && (IGNORABLE_COLS.contains(&ident.as_str())
                || is_vensim_internal_module_var(ident.as_str()))
        {
            continue;
        }
        let Some(&off) = results.offsets.get(ident) else {
            differ.push((
                ident.as_str().to_owned(),
                "output missing variable".to_owned(),
            ));
            continue;
        };
        for (step, (expected_row, results_row)) in expected.iter().zip(results.iter()).enumerate() {
            let expected_value = expected_row[expected.offsets[ident]];
            let actual = results_row[off];
            let around_zero =
                approx_eq_eps(expected_value, 0.0, 3e-6) && approx_eq_eps(actual, 0.0, 1e-6);
            if around_zero {
                continue;
            }
            let epsilon = if results.is_vensim || expected.is_vensim {
                // Vensim outputs ~6 significant figures. Use relative comparison
                // to handle large magnitudes (where small relative errors become
                // large absolute errors). For small values, maintain the original
                // absolute tolerance of 2e-3 so we don't become too strict.
                let max_val = expected_value.abs().max(actual.abs()).max(1e-10);
                (max_val * 5e-6).max(2e-3)
            } else {
                2e-3
            };
            if !approx_eq_eps(expected_value, actual, epsilon) {
                differ.push((
                    ident.as_str().to_owned(),
                    format!("step {step}: {expected_value} (expected) != {actual} (actual)"),
                ));
                break;
            }
        }
    }
    differ
}

/// Compare expected results against simulation output.
///
/// Iterates expected variable keys only, so extra variables in `results`
/// (modules, internal flows, etc.) don't cause failures. Uses absolute
/// epsilon of 2e-3 for non-Vensim data, with relative comparison for
/// Vensim-sourced data.
pub fn ensure_results(expected: &Results, results: &Results) {
    ensure_results_excluding(expected, results, &[]);
}

/// Like [`ensure_results`], but skips every expected variable whose base
/// name is in `excluded` (exact name or `name[...]` element). Used to keep
/// a genuine-Vensim regression gate hard for every variable *except* a
/// single, separately-tracked unsupported one -- the comparison stays an
/// unconditional equality check for all other variables.
pub fn ensure_results_excluding(expected: &Results, results: &Results, excluded: &[&str]) {
    assert_eq!(expected.step_count, results.step_count);
    assert_eq!(expected.iter().len(), results.iter().len());
    if let Some((ident, why)) = series_that_differ(expected, results, excluded)
        .into_iter()
        .next()
    {
        eprintln!("{ident}: {why}");
        panic!("not equal");
    }

    // UNKNOWN is a sentinel value we use -- it should never show up
    // unless we've wrongly sized our data slices
    assert!(
        !results
            .offsets
            .contains_key(&Ident::<Canonical>::from_str_unchecked("UNKNOWN"))
    );
}
