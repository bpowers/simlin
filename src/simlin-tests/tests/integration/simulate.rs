// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use simlin_base::common::IdentMap;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use simlin_base::{ErrorCode, Method, Results, SimSpecs as Specs};
use simlin_engine::{Diagnostic, DiagnosticError, DiagnosticSeverity};
use simlin_engine::{Simulation, diagnostics};
use simlin_formats::FilesystemDataProvider;
use simlin_formats::project_io;
use simlin_formats::serde::{deserialize, serialize};
use simlin_formats::{load_csv, load_dat, open_vensim, open_vensim_with_data, xmile};

use crate::test_helpers::{ensure_results, ensure_results_excluding, simulated, try_simulated};

/// Generate one `#[test] fn` per corpus model so libtest (and nextest) schedule
/// them across a thread pool in parallel, rather than running a single `#[test]`
/// that loops the list serially on one thread. Each generated test runs its
/// model through [`simulate_path`] (a run, a protobuf round-trip and an XMILE round-trip).
///
/// Tests are grouped in a `mod` so names need only be unique within their list
/// and gain a stable filter prefix (`cargo test corpus::`, `sdeverywhere::`).
/// The `array:` arm additionally emits the backing `static [&str]` for
/// `bad_model_name`; the `module:`-only arm emits just the tests. Names are derived mechanically from each path, so adding a
/// model is a single `name => "path"` line.
macro_rules! corpus_tests {
    (
        array: $arr:ident;
        module: $module:ident;
        $($name:ident => $path:literal),* $(,)?
    ) => {
        static $arr: &[&str] = &[$($path),*];
        corpus_tests! { module: $module; fn: simulate_path; $($name => $path),* }
    };
    (
        module: $module:ident;
        $($name:ident => $path:literal),* $(,)?
    ) => {
        corpus_tests! { module: $module; fn: simulate_path; $($name => $path),* }
    };
    (
        module: $module:ident; fn: $check:ident;
        $($name:ident => $path:literal),* $(,)?
    ) => {
        mod $module {
            $(
                #[test]
                fn $name() {
                    super::$check(concat!("../../", $path));
                }
            )*
        }
    };
}

const OUTPUT_FILES: &[(&str, u8)] = &[("output.csv", b','), ("output.tab", b'\t')];

// The simulation corpus. `array:` makes the macro emit the backing
// `static TEST_MODELS` as well as the per-model tests. This is the LARGER of
// the two corpus lists -- `roundtrip.rs` keeps its own, narrower one as
// `ROUNDTRIP_TEST_MODELS`; sweep against that one and you get a clean pass over
// a corpus you never touched.
corpus_tests! {
    array: TEST_MODELS;
    module: corpus;
    // failing testcases (various reasons)
    // "test/test-models/tests/arguments/test_arguments.xmile",
    // "test/test-models/tests/delay_parentheses/test_delay_parentheses.xmile",
    // "test/test-models/tests/delay_pipeline/test_pipeline_delays.xmile",
    // xmutil writes Vensim's INTEGER, which truncates toward zero, as INT,
    // which XMILE 1.0 footnote 7 requires to be the floor, so this twin
    // cannot match Vensim's output for negative values. The model is tested
    // through the MDL reader (`simulates_rounding_mdl`).
    // "test/test-models/tests/rounding/test_rounding.xmile",
    // "test/test-models/tests/special_characters/test_special_variable_names.xmile",
    // "test/test-models/tests/stocks_with_expressions/test_stock_with_expression.xmile",

    // failing testcase: xmutil doesn't handle this correctly
    // "test/test-models/tests/subscript_mixed_assembly/test_subscript_mixed_assembly.xmile",
    //
    samples_arrays_a2a => "test/test-models/samples/arrays/a2a/a2a.stmx",
    samples_arrays_non_a2a => "test/test-models/samples/arrays/non-a2a/non-a2a.stmx",
    samples_bpowers_hares_and_lynxes_modules_model => "test/test-models/samples/bpowers-hares_and_lynxes_modules/model.xmile",
    samples_sir => "test/test-models/samples/SIR/SIR.xmile",
    samples_sir_sir_reciprocal_dt => "test/test-models/samples/SIR/SIR_reciprocal-dt.xmile",
    samples_teacup_teacup_w_diagram => "test/test-models/samples/teacup/teacup_w_diagram.xmile",
    samples_teacup => "test/test-models/samples/teacup/teacup.xmile",
    // Files STELLA 10 wrote, in the draft of XMILE that holds a model's
    // variables in the model itself.
    draft_teacup => "test/test-models/samples/teacup/teacup_legacy.stmx",
    draft_sir => "test/test-models/samples/SIR/SIR_legacy.stmx",
    draft_hares_and_lynxes => "test/test-models/samples/bpowers-hares_and_lynxes_modules/model_legacy.stmx",
    draft_comparisons => "test/test-models/tests/comparisons/comparisons.stmx",
    draft_eval_order => "test/test-models/tests/eval_order/eval_order.stmx",
    draft_lookups => "test/test-models/tests/lookups/test_lookups_no-indirect.stmx",
    tests_abs_test_abs => "test/test-models/tests/abs/test_abs.xmile",
    tests_builtin_max => "test/test-models/tests/builtin_max/builtin_max.xmile",
    tests_builtin_mean => "test/test-models/tests/builtin_mean/builtin_mean.xmile",
    tests_builtin_min => "test/test-models/tests/builtin_min/builtin_min.xmile",
    tests_builtin_int => "test/test-models/tests/builtin_int/builtin_int.xmile",
    tests_chained_initialization_test_chained_initialization => "test/test-models/tests/chained_initialization/test_chained_initialization.xmile",
    tests_comparisons => "test/test-models/tests/comparisons/comparisons.xmile",
    tests_constant_expressions_test_constant_expressions => "test/test-models/tests/constant_expressions/test_constant_expressions.xmile",
    tests_delays2_delays => "test/test-models/tests/delays2/delays.xmile",
    tests_euler_step_vs_saveper_test_euler_step_vs_saveper => "test/test-models/tests/euler_step_vs_saveper/test_euler_step_vs_saveper.xmile",
    tests_eval_order => "test/test-models/tests/eval_order/eval_order.xmile",
    tests_exponentiation => "test/test-models/tests/exponentiation/exponentiation.xmile",
    tests_exp_test_exp => "test/test-models/tests/exp/test_exp.xmile",
    tests_function_capitalization_test_function_capitalization => "test/test-models/tests/function_capitalization/test_function_capitalization.xmile",
    tests_game_test_game => "test/test-models/tests/game/test_game.xmile",
    tests_if_stmt => "test/test-models/tests/if_stmt/if_stmt.xmile",
    tests_input_functions_test_inputs => "test/test-models/tests/input_functions/test_inputs.xmile",
    tests_limits_test_limits => "test/test-models/tests/limits/test_limits.xmile",
    tests_line_breaks_test_line_breaks => "test/test-models/tests/line_breaks/test_line_breaks.xmile",
    tests_line_continuation_test_line_continuation => "test/test-models/tests/line_continuation/test_line_continuation.xmile",
    tests_ln_test_ln => "test/test-models/tests/ln/test_ln.xmile",
    tests_logicals_test_logicals => "test/test-models/tests/logicals/test_logicals.xmile",
    tests_log_test_log => "test/test-models/tests/log/test_log.xmile",
    tests_lookups_inline_bounded_test_lookups_inline_bounded => "test/test-models/tests/lookups_inline_bounded/test_lookups_inline_bounded.xmile",
    tests_lookups_inline_test_lookups_inline => "test/test-models/tests/lookups_inline/test_lookups_inline.xmile",
    tests_lookups_test_lookups_no_indirect => "test/test-models/tests/lookups/test_lookups_no-indirect.xmile",
    // "test/test-models/tests/lookups/test_lookups.xmile",
    tests_lookups_simlin_test_lookups => "test/test-models/tests/lookups_simlin/test_lookups.xmile",
    tests_lookups_with_expr_test_lookups_with_expr => "test/test-models/tests/lookups_with_expr/test_lookups_with_expr.xmile",
    // Macro fixtures: each `<macro>` element imports as a macro-marked model,
    // whose calls are held to `output.tab`, and which is the same after a save
    // to XMILE. `macro_multi_macros` exercises two `<macro>` elements;
    // `macro_stock` a stock-bearing macro body. (The `.stmx` variants and the
    // `macro_cross_reference`/`macro_trailing_definition` dirs have no
    // `<macro>` element, so they are not wired here.)
    tests_macro_expression_test_macro_expression => "test/test-models/tests/macro_expression/test_macro_expression.xmile",
    tests_macro_multi_expression_test_macro_multi_expression => "test/test-models/tests/macro_multi_expression/test_macro_multi_expression.xmile",
    tests_macro_multi_macros_test_macro_multi_macros => "test/test-models/tests/macro_multi_macros/test_macro_multi_macros.xmile",
    tests_macro_stock_test_macro_stock => "test/test-models/tests/macro_stock/test_macro_stock.xmile",
    tests_model_doc => "test/test-models/tests/model_doc/model_doc.xmile",
    tests_number_handling_test_number_handling => "test/test-models/tests/number_handling/test_number_handling.xmile",
    tests_parentheses_test_parens => "test/test-models/tests/parentheses/test_parens.xmile",
    tests_pi_test_pi => "test/test-models/tests/pi/test_pi.xmile",
    tests_reference_capitalization_test_reference_capitalization => "test/test-models/tests/reference_capitalization/test_reference_capitalization.xmile",
    tests_smooth_and_stock_test_smooth_and_stock => "test/test-models/tests/smooth_and_stock/test_smooth_and_stock.xmile",
    tests_sqrt_test_sqrt => "test/test-models/tests/sqrt/test_sqrt.xmile",
    tests_stocks_with_expressions_test_stock_with_expression => "test/test-models/tests/stocks_with_expressions/test_stock_with_expression.xmile",
    tests_subscript_1d_arrays_test_subscript_1d_arrays => "test/test-models/tests/subscript_1d_arrays/test_subscript_1d_arrays.xmile",
    tests_subscript_2d_arrays_test_subscript_2d_arrays => "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.xmile",
    tests_subscript_3d_arrays_test_subscript_3d_arrays => "test/test-models/tests/subscript_3d_arrays/test_subscript_3d_arrays.xmile",
    tests_subscript_docs => "test/test-models/tests/subscript_docs/subscript_docs.xmile",
    tests_subscript_individually_defined_1_of_2d_arrays_from_floats => "test/test-models/tests/subscript_individually_defined_1_of_2d_arrays_from_floats/subscript_individually_defined_1_of_2d_arrays_from_floats.xmile",
    tests_subscript_individually_defined_1_of_2d_arrays => "test/test-models/tests/subscript_individually_defined_1_of_2d_arrays/subscript_individually_defined_1_of_2d_arrays.xmile",
    tests_subscript_multiples_test_multiple_subscripts => "test/test-models/tests/subscript_multiples/test_multiple_subscripts.xmile",
    tests_subscript_selection => "test/test-models/tests/subscript_selection/subscript_selection.xmile",
    tests_trend_test_trend => "test/test-models/tests/trend/test_trend.xmile",
    tests_trig_test_trig => "test/test-models/tests/trig/test_trig.xmile",
    tests_xidz_zidz => "test/test-models/tests/xidz_zidz/xidz_zidz.xmile",
    tests_unicode_characters_unicode_test_model => "test/test-models/tests/unicode_characters/unicode_test_model.xmile",
}

fn load_expected_results(xmile_path: &str) -> Option<Results> {
    let xmile_name = std::path::Path::new(xmile_path).file_name().unwrap();
    let dir_path = &xmile_path[0..(xmile_path.len() - xmile_name.len())];
    let dir_path = std::path::Path::new(dir_path);

    for (output_file, delimiter) in OUTPUT_FILES.iter() {
        let output_path = dir_path.join(output_file);
        if !output_path.exists() {
            continue;
        }
        return Some(load_csv(&output_path.to_string_lossy(), *delimiter).unwrap());
    }

    let dat_file = xmile_path.replace(".xmile", ".dat");
    let dat_path = std::path::Path::new(&dat_file);
    if dat_path.exists() {
        return Some(load_dat(&dat_file).unwrap());
    }

    None
}

/// Minimum fraction of `vdf_expected` variables that must match a `results`
/// ident before a comparison is considered non-vacuous. Below this floor, the
/// per-step tolerance loop runs over so few variables that `failures == 0` is
/// meaningless (the legacy comparator vacuously "passed" a comparison sharing
/// 0 or 1 ident). Both broad reference models exercise this far above the
/// floor: `simulates_wrld3_03` already asserts `offsets.len() > 200`, and
/// C-LEARN's `Ref.vdf` has ~3440 variables, ~2951 of which match a simulation
/// ident after the reference-missing skip (434 all-NaN not-saved columns; see
/// `CLEARN_REFERENCE_MISSING_COLUMNS`) -- so a 10%-of-VDF floor (~344) is
/// comfortably below the true matched count yet far above 0/1.
const MIN_MATCHED_FRACTION: f64 = 0.10;

/// Hard floor on matched variables, applied when the VDF reference itself is
/// small. Keeps the synthetic guard test honest (a one-of-sixteen-matched
/// comparison must trip even though 16/10 rounds low) without constraining the
/// real broad-model comparisons, which clear it by orders of magnitude.
const MIN_MATCHED_ABSOLUTE: usize = 10;

/// Maximum fraction of compared (finite-reference) cells that may be skipped
/// because either side is IEEE NaN. `build_results` initializes unrecovered
/// VDF spans to `f64::NAN` (`vdf.rs`), and a simulation defect can emit NaN
/// columns; a high global NaN-skipped fraction means the comparison is largely
/// not actually comparing anything. The Vensim `:NA:` sentinel is the *finite*
/// `-2^109` (never NaN), so legitimate `:NA:` cells flow to the comparator, not
/// this guard. A correct broad comparison skips ~0% (verified against C-LEARN's
/// re-measure); 10% is a generous ceiling that still catches a degenerate run.
const MAX_NAN_SKIPPED_FRACTION: f64 = 0.10;

/// Cross-simulator relative tolerance (1%): VDF stores f32 (~7 digits) and
/// Vensim's integration may differ slightly from ours.
const VDF_RTOL: f64 = 0.01;

/// Per-series absolute-floor coefficient for the `isclose` criterion. The
/// absolute floor is `K_ATOL * peak`, where `peak` is the series' largest
/// reference magnitude, so a cell whose reference is a literal 0 tolerates
/// sim jitter up to `K_ATOL * peak` (the pure relative error is ~100% there and
/// would spuriously fail). Chosen small enough that a genuine >1% divergence on
/// a meaningful value still fails: at `K_ATOL = 1e-4` a near-zero cell tolerates
/// 0.01% of the series peak, far below any real divergence (validated against
/// C-LEARN's re-measure -- the genuine residual stays flagged). This is a
/// principled correction of the comparison at zero, NOT a relaxation for
/// meaningful values.
const K_ATOL: f64 = 1e-4;

/// Whether `ident` names an element of one of the excluded base variables.
/// A base name `"y"` excludes the scalar `y` and every arrayed element
/// `y[a1]`, `y[a2]`, ... (the VDF results key form), so a known-residual
/// variable can be carved out of the comparison without weakening the 1%
/// gate for any other variable. Mirrors `test_helpers::is_excluded_var`
/// (the CSV-comparison path) so both gates share identical base-name
/// semantics. This is a documented exclusion (every base maps to a cluster
/// of GH #591, a residual accepted as is), NOT a tolerance change.
fn vdf_ident_is_excluded(ident: &str, excluded: &[&str]) -> bool {
    excluded.iter().any(|&base| {
        ident == base
            || ident
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('['))
    })
}

/// Whether the VDF reference series at `vdf_off` is NaN at every step -- a
/// missing/no-saved-data column. The VDF parser decodes Vensim's raw-0
/// dynamic-class "not saved" OT slots as all-NaN (`vdf::extract_data`; on
/// `Ref.vdf` these are the 455 slots Vensim's save configuration omitted, 434
/// of which surface as named columns), and `build_results` initializes
/// unrecovered spans to NaN. Either way the column carries NO reference data,
/// so the comparator skips it entirely -- equivalent to the variable being
/// absent from the VDF. This is distinct from a SIM-side all-NaN series
/// against a finite reference, which remains a hard degeneracy failure.
fn vdf_reference_is_missing(vdf_expected: &Results, vdf_off: usize) -> bool {
    vdf_expected.step_count > 0
        && (0..vdf_expected.step_count)
            .all(|step| vdf_expected.data[step * vdf_expected.step_size + vdf_off].is_nan())
}

/// The base-variable name of a (possibly arrayed) VDF results ident: `"y"` for
/// the scalar `y`, and `"y"` for every element ident `y[a1]`, `y[a2]`, ... .
/// This is the inverse of [`vdf_ident_is_excluded`]'s base-name match (which
/// strips a trailing `[elem,...]` subscript), so the set of base names produced
/// here over the failing idents is exactly the set [`EXPECTED_VDF_RESIDUAL`]
/// must carve out. Used by `clearn_residual_exactness` to guard that the
/// exclusion stays neither over- nor under-broad.
fn vdf_ident_base_name(ident: &str) -> &str {
    match ident.find('[') {
        Some(idx) => &ident[..idx],
        None => ident,
    }
}

/// Per-ident comparison outcome, shared by the comparator (`ensure_vdf_results*`)
/// and the residual diagnostic so both apply byte-identical per-cell logic. The
/// pass/fail verdict for one matched `Ref.vdf` ident is fully described here.
#[derive(Default, Clone, Copy)]
struct VdfIdentStats {
    /// Cells that exceeded the near-zero-robust 1% tolerance (a real mismatch).
    failures: u64,
    /// `:NA:`-sentinel cells reconciled against a near-zero VDF reference.
    na_reconciled: u64,
    /// Cells skipped because either side was IEEE NaN.
    nan_skipped: u64,
    /// Cells actually compared (neither side NaN).
    compared: u64,
    /// True when the series was NaN at *every* step (an all-NaN core series).
    all_nan: bool,
    /// Largest per-cell relative error observed (for the diagnostic summary).
    max_rel_error: f64,
    /// The step at which `max_rel_error` occurred.
    max_rel_step: usize,
}

/// Classify one matched `(vdf_off, sim_off)` ident across all steps, applying
/// the full `ensure_vdf_results` per-cell contract: per-series peak/`atol`,
/// NaN-skip accounting, `:NA:`-sentinel reconciliation, and the near-zero-robust
/// `isclose` tolerance. Returning a struct (rather than mutating shared
/// accumulators inline) lets the comparator, its exclusion sibling, and the
/// temporary residual diagnostic agree exactly on which idents fail.
fn classify_vdf_ident(
    vdf_expected: &Results,
    results: &Results,
    vdf_off: usize,
    sim_off: usize,
) -> VdfIdentStats {
    let na = simlin_base::float::NA;
    let step_count = vdf_expected.step_count;

    // Per-series peak reference magnitude drives the absolute floor for the
    // near-zero-robust `isclose` criterion. Finite reference cells only --
    // a NaN reference contributes nothing to the series' scale.
    let mut peak: f64 = 0.0;
    for step in 0..step_count {
        let expected = vdf_expected.data[step * vdf_expected.step_size + vdf_off];
        if expected.is_finite() {
            peak = peak.max(expected.abs());
        }
    }
    let atol = K_ATOL * peak;

    let mut stats = VdfIdentStats::default();
    let mut series_nan_skipped: u64 = 0;

    for step in 0..step_count {
        let expected = vdf_expected.data[step * vdf_expected.step_size + vdf_off];
        let actual = results.data[step * results.step_size + sim_off];

        if expected.is_nan() || actual.is_nan() {
            series_nan_skipped += 1;
            stats.nan_skipped += 1;
            continue;
        }
        stats.compared += 1;

        // `:NA:`-sentinel reconciliation: a SIM `:NA:` cell (the finite
        // -2^109 sentinel) is Vensim's "missing data", rendered as 0 in the
        // VDF. Reconcile it against a near-zero reference; flag it as a real
        // mismatch against a genuinely non-zero reference.
        if simlin_base::float::approx_eq(actual, na) {
            if expected.abs() <= atol {
                stats.na_reconciled += 1;
            } else {
                stats.failures += 1;
            }
            continue;
        }

        // Near-zero-robust isclose: |e - a| <= atol + rtol * max(|e|, |a|).
        let scale = expected.abs().max(actual.abs());
        let allowed = atol + VDF_RTOL * scale;
        let abs_err = (expected - actual).abs();

        // Track a relative error for the diagnostic summary (clamped scale
        // mirrors the legacy report; the pass/fail decision is isclose).
        let rel_err = abs_err / scale.max(1e-10);
        if rel_err > stats.max_rel_error {
            stats.max_rel_error = rel_err;
            stats.max_rel_step = step;
        }

        if abs_err > allowed {
            stats.failures += 1;
        }
    }

    stats.all_nan = step_count > 0 && series_nan_skipped == step_count as u64;
    stats
}

/// Compare VDF reference data against simulation results with cross-simulator
/// tolerance. See [`ensure_vdf_results_excluding`] for the full contract; this
/// wrapper excludes nothing (the hard 1% gate applies to every matched var).
/// Returns the reference-missing (all-NaN VDF column) skip count.
fn ensure_vdf_results(vdf_expected: &Results, results: &Results) -> usize {
    ensure_vdf_results_excluding(vdf_expected, results, &[])
}

/// Compare VDF reference data against simulation results with cross-simulator
/// tolerance, skipping every matched ident whose base name is in `excluded`.
///
/// Contract (this comparator must not vacuously pass):
/// - **Matched-variable floor:** at least
///   `max(MIN_MATCHED_ABSOLUTE, MIN_MATCHED_FRACTION * |vdf vars|)` `Ref.vdf`
///   variables must match a `results` ident *after exclusion*, or the comparison
///   panics. A near-empty intersection can no longer "pass" by running an empty
///   loop, and the exclusion set cannot create a vacuous pass by carving the
///   matched count below the floor.
/// - **Reference-missing columns:** a VDF column that is NaN at *every* step
///   (a slot Vensim's save configuration omitted -- decoded as all-NaN by
///   `vdf::extract_data` -- or an unrecovered span) is skipped before any
///   accounting, exactly as if the ident were absent from the VDF. It counts
///   toward neither the matched floor nor the NaN guards; missing reference
///   data is not comparable data. The number of skipped columns is RETURNED so
///   a caller with a known reference (C-LEARN/`Ref.vdf`) can pin it
///   (`CLEARN_REFERENCE_MISSING_COLUMNS`) -- otherwise a block-decode
///   regression that turned a saved column all-NaN would be silently skipped.
/// - **NaN guard:** any matched *core* series that is entirely NaN-skipped
///   (with the reference-missing skip above, that means the SIM side is NaN
///   wherever the reference has data), or a global NaN-skipped fraction above
///   `MAX_NAN_SKIPPED_FRACTION`, panics. These are *additional* failure
///   conditions, never relaxations.
/// - **`:NA:`-sentinel reconciliation:** Simlin keeps Vensim's `:NA:` as the
///   finite sentinel `crate::float::NA` (`-2^109`); Vensim renders `:NA:` as 0
///   in the VDF. So a SIM `:NA:` cell matches a near-zero VDF cell (counted as
///   reconciled), but a SIM `:NA:` cell against a genuinely non-zero VDF value
///   is a real mismatch (a spurious `:NA:`) and fails. The engine output is
///   never mapped `:NA:`->0; only this comparator interprets the sentinel.
/// - **Near-zero-robust tolerance:** a cell matches when
///   `|e - a| <= atol + VDF_RTOL * max(|e|, |a|)`, with a per-series absolute
///   floor `atol = K_ATOL * peak` (`peak` = the series' largest reference
///   magnitude). This is the standard `isclose` criterion; it fixes the literal-0
///   relative-error breakdown (~100% for any jitter against a 0 reference) while
///   keeping a genuine >1% divergence on a meaningful value a failure.
/// - **Exclusion (`excluded`):** a matched ident whose base name is in `excluded`
///   is SKIPPED entirely -- it counts toward neither `matched`, the failure
///   count, nor the NaN guards. This is a TRANSPARENT, documented
///   known-residual carve-out (every excluded base maps to a cluster of GH #591,
///   accepted as is; see `EXPECTED_VDF_RESIDUAL`), NOT a tolerance loosening:
///   the hard 1% comparison stays unconditional for every NON-excluded variable, and the
///   matched floor is checked AFTER exclusion so the carve-out cannot vacuously
///   pass.
///
/// Variables present in `results` but not in `vdf_expected` are skipped (they
/// may be internal module variables without VDF entries).
fn ensure_vdf_results_excluding(
    vdf_expected: &Results,
    results: &Results,
    excluded: &[&str],
) -> usize {
    assert_eq!(vdf_expected.step_count, results.step_count);

    let mut matched = 0;
    let mut excluded_matched = 0;
    let mut reference_missing = 0;
    let mut max_rel_error: f64 = 0.0;
    let mut max_rel_ident = String::new();
    let mut failures = 0;
    let mut na_reconciled: u64 = 0;
    // Global NaN-skip accounting across all matched cells.
    let mut total_compared: u64 = 0;
    let mut total_nan_skipped: u64 = 0;
    // Names of matched core series that were NaN at *every* step.
    let mut all_nan_series: Vec<String> = Vec::new();
    let step_count = vdf_expected.step_count;

    for ident in vdf_expected.offsets.keys() {
        if !results.offsets.contains_key(ident) {
            continue;
        }
        // Known-residual carve-out: skip an excluded base's idents BEFORE any
        // accounting so they touch neither the matched floor nor the guards.
        if vdf_ident_is_excluded(ident.as_str(), excluded) {
            excluded_matched += 1;
            continue;
        }
        let vdf_off = vdf_expected.offsets[ident];
        // Reference-missing columns (all-NaN VDF series: slots Vensim never
        // saved) have nothing to compare against; skip them before matched /
        // guard accounting, exactly as if the VDF lacked the ident.
        if vdf_reference_is_missing(vdf_expected, vdf_off) {
            reference_missing += 1;
            continue;
        }
        let sim_off = results.offsets[ident];
        matched += 1;

        let stats = classify_vdf_ident(vdf_expected, results, vdf_off, sim_off);
        na_reconciled += stats.na_reconciled;
        total_compared += stats.compared;
        total_nan_skipped += stats.nan_skipped;
        if stats.all_nan {
            all_nan_series.push(ident.to_string());
        }
        if stats.max_rel_error > max_rel_error {
            max_rel_error = stats.max_rel_error;
            max_rel_ident = format!("{ident} (step {})", stats.max_rel_step);
        }
        if stats.failures > 0 {
            failures += stats.failures;
            eprintln!(
                "FAIL {ident}: {} cell(s) exceeded tolerance (max rel_err {:.6} at step {})",
                stats.failures, stats.max_rel_error, stats.max_rel_step
            );
        }
    }

    let nan_fraction = if total_compared + total_nan_skipped > 0 {
        total_nan_skipped as f64 / (total_compared + total_nan_skipped) as f64
    } else {
        0.0
    };
    eprintln!(
        "VDF comparison: {matched} variables matched (after exclusion) across {step_count} time steps"
    );
    eprintln!("  excluded (known-residual, GH #591) idents skipped: {excluded_matched}");
    eprintln!(
        "  reference-missing (all-NaN VDF column, not saved) idents skipped: {reference_missing}"
    );
    eprintln!(
        "  matched floor (checked AFTER exclusion) = max({MIN_MATCHED_ABSOLUTE}, {MIN_MATCHED_FRACTION} * {}) = {}",
        vdf_expected.offsets.len(),
        min_matched(vdf_expected.offsets.len())
    );
    eprintln!("  Max relative error: {max_rel_error:.6} at {max_rel_ident}");
    eprintln!("  :NA:-sentinel cells reconciled to VDF 0: {na_reconciled}");
    eprintln!(
        "  NaN-skipped cells: {total_nan_skipped} of {} compared+skipped ({:.4})",
        total_compared + total_nan_skipped,
        nan_fraction
    );

    // Matched-variable floor: reject a vacuous near-empty comparison.
    let floor = min_matched(vdf_expected.offsets.len());
    assert!(
        matched >= floor,
        "VDF comparison vacuous: only {matched} of {} VDF variables matched a \
         simulation ident (floor {floor}); the comparison is not meaningfully \
         exercising the model",
        vdf_expected.offsets.len()
    );

    // NaN guard: an entirely-NaN core series, or an excessive global
    // NaN-skipped fraction, means the comparison is not actually comparing.
    assert!(
        all_nan_series.is_empty(),
        "VDF comparison degenerate: {} matched core series were entirely NaN \
         (e.g. {:?}); a NaN column compares nothing",
        all_nan_series.len(),
        &all_nan_series[..all_nan_series.len().min(5)]
    );
    assert!(
        nan_fraction <= MAX_NAN_SKIPPED_FRACTION,
        "VDF comparison degenerate: {:.2}% of matched cells were NaN-skipped \
         (ceiling {:.2}%); the comparison is largely not comparing anything",
        nan_fraction * 100.0,
        MAX_NAN_SKIPPED_FRACTION * 100.0
    );

    if failures > 0 {
        eprintln!("  {failures} comparisons exceeded tolerance");
        panic!("VDF comparison failed with {failures} tolerance violations");
    }

    reference_missing
}

/// The matched-variable floor for a VDF reference with `vdf_var_count`
/// variables (see [`MIN_MATCHED_FRACTION`] / [`MIN_MATCHED_ABSOLUTE`]).
fn min_matched(vdf_var_count: usize) -> usize {
    MIN_MATCHED_ABSOLUTE.max((vdf_var_count as f64 * MIN_MATCHED_FRACTION) as usize)
}

/// Build a synthetic [`Results`] from `(name, series)` pairs for the
/// `ensure_vdf_results` guard test. Each series must have `step_count` values;
/// columns are laid out densely in argument order (so `step_size == names.len()`).
#[cfg(test)]
fn synthetic_results(columns: &[(&str, Vec<f64>)]) -> Results {
    use simlin_base::common::{Canonical, Ident};

    let step_count = columns.first().map(|(_, s)| s.len()).unwrap_or(0);
    for (name, series) in columns {
        assert_eq!(
            series.len(),
            step_count,
            "synthetic_results: column {name} has {} steps, expected {step_count}",
            series.len()
        );
    }
    let step_size = columns.len();

    let mut offsets: IdentMap<Ident<Canonical>, usize> = IdentMap::default();
    let mut data = vec![0.0_f64; step_count * step_size];
    for (col, (name, series)) in columns.iter().enumerate() {
        offsets.insert(Ident::<Canonical>::new(name), col);
        for (step, value) in series.iter().enumerate() {
            data[step * step_size + col] = *value;
        }
    }

    Results {
        offsets,
        data: data.into_boxed_slice(),
        step_size,
        step_count,
        specs: Specs {
            start: 0.0,
            stop: (step_count.max(1) - 1) as f64,
            dt: 1.0,
            save_step: 1.0,
            method: Method::Euler,
            n_chunks: step_count,
        },
        is_vensim: false,
    }
}

/// A NaN-vs-`:NA:` series (Vensim writes literal IEEE NaN where Simlin
/// writes the finite `:NA:` sentinel `-2^109`, e.g. C-LEARN's
/// `slr_inches_from_2000`) must be handled by the comparator's NaN-skip path
/// and must NOT enter the failure set, so it never needs an
/// `EXPECTED_VDF_RESIDUAL` entry. This pins that contract on a SYNTHETIC series
/// (no C-LEARN parse, no C-LEARN name), so it is independent of the hero model:
///   - every cell whose VDF side is IEEE NaN is counted `nan_skipped`, never
///     `failures` (the `:NA:`-sentinel SIM value is irrelevant -- the NaN guard
///     fires first);
///   - the late finite steps that DO match within tolerance are `compared` with
///     zero `failures`;
///   - because at least one finite step is compared, the series is NOT `all_nan`.
///
/// Together (`failures == 0 && !all_nan`) means `clearn_residual_exactness`'s
/// membership predicate (`failures > 0 || all_nan`) is false, so such a series
/// is never added to the residual set. (An ENTIRELY-NaN core series is a
/// different, separately-guarded degeneracy -- see the all-NaN assertions in
/// `ensure_vdf_results_excluding` and scenario (2) of the vacuous-comparison
/// test; the realistic NaN-vs-`:NA:` case has finite tail steps and is partial.)
#[test]
fn classify_vdf_ident_nan_vs_na_skips_without_failing() {
    let na = simlin_base::float::NA;
    // `float::NA` is the finite Vensim `:NA:` sentinel, NOT IEEE NaN.
    assert!(na.is_finite(), "the :NA: sentinel must be finite, not NaN");
    assert!(
        (na - (-(2.0_f64).powi(109))).abs() < 1e18,
        ":NA: sentinel is -2^109"
    );

    // Model `slr_inches_from_2000`: early steps are NaN on the VDF side (Vensim
    // literal IEEE NaN) while SIM carries the finite `:NA:` sentinel; the late
    // steps are finite and match within the 1% tolerance.
    let vdf = synthetic_results(&[(
        "synthetic_nan_na_series",
        vec![f64::NAN, f64::NAN, f64::NAN, 2.5, 5.0, 7.5],
    )]);
    let sim = synthetic_results(&[(
        "synthetic_nan_na_series",
        // Where VDF is NaN, SIM is the finite `:NA:` sentinel; where VDF is
        // finite, SIM matches it (within 1%).
        vec![na, na, na, 2.5, 5.0, 7.5],
    )]);
    let vdf_off = vdf.offsets[&simlin_base::common::Ident::new("synthetic_nan_na_series")];
    let sim_off = sim.offsets[&simlin_base::common::Ident::new("synthetic_nan_na_series")];

    let stats = classify_vdf_ident(&vdf, &sim, vdf_off, sim_off);

    // The three NaN-on-VDF-side cells are skipped (the `:NA:` SIM value never
    // reaches the tolerance check); the three finite matching cells compare clean.
    assert_eq!(
        stats.nan_skipped, 3,
        "the NaN-on-VDF cells must be NaN-skipped"
    );
    assert_eq!(stats.compared, 3, "the finite tail cells must be compared");
    assert_eq!(
        stats.failures, 0,
        "a NaN-vs-:NA: series with matching finite tail must produce NO failures"
    );
    assert!(
        !stats.all_nan,
        "a partial-NaN series (finite tail) is NOT all-NaN"
    );
    // No spurious `:NA:` reconciliation: the SIM `:NA:` cells were NaN-skipped
    // (VDF NaN), so they never reach the `:NA:`-sentinel reconciliation branch.
    assert_eq!(stats.na_reconciled, 0);

    // The two assertions above ARE the membership predicate
    // `clearn_residual_exactness` uses to build the live residual set
    // (`failures > 0 || all_nan`), so this series is excluded from it and never
    // needs an `EXPECTED_VDF_RESIDUAL` carve-out. The exclusion holds
    // *because* the series has a finite tail (like `slr_inches_from_2000`); the
    // test name names only this partial-NaN / finite-tail case, NOT the general
    // NaN-vs-:NA: contract.
    //
    // Boundary made executable: an ENTIRELY-NaN VDF series (Vensim literal NaN
    // at every step, or a missing/not-saved slot decoded as all-NaN) is the
    // separately-handled exception. With no finite cell to compare, `all_nan`
    // is set and the SAME membership predicate flips true -- but the comparator
    // and `clearn_residual_exactness` skip such reference-missing columns
    // UPFRONT (`vdf_reference_is_missing`), so it never reaches classification
    // there; the all-NaN guard in `ensure_vdf_results_excluding` therefore
    // catches only SIM-side all-NaN degeneracy. This pins exactly why the
    // test's scope is the finite-tail case.
    let all_nan_vdf = synthetic_results(&[(
        "synthetic_all_nan_series",
        vec![f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN],
    )]);
    let all_na_sim =
        synthetic_results(&[("synthetic_all_nan_series", vec![na, na, na, na, na, na])]);
    let all_nan_off =
        all_nan_vdf.offsets[&simlin_base::common::Ident::new("synthetic_all_nan_series")];
    let all_na_sim_off =
        all_na_sim.offsets[&simlin_base::common::Ident::new("synthetic_all_nan_series")];
    let all_nan_stats = classify_vdf_ident(&all_nan_vdf, &all_na_sim, all_nan_off, all_na_sim_off);
    // `all_nan` alone flips the `failures > 0 || all_nan` membership predicate,
    // so this series WOULD enter the residual set -- it is NOT covered by the
    // finite-tail skip above.
    assert!(
        all_nan_stats.all_nan,
        "an entirely-NaN VDF series must be flagged all_nan (the separately-guarded exception)"
    );
}

/// The C-LEARN VDF carve-out (`EXPECTED_VDF_RESIDUAL`) is a
/// documented membership EXCLUSION, never a tolerance loosening. This holds the
/// comparator's constants by the floor's formula in both its regimes, and by the
/// matched-variable floor, which PANICS when too few variables match (so the gate -- which checks
/// the floor AFTER exclusion -- can never pass vacuously by carving the matched
/// set below the floor). If a future change loosens any constant or weakens the
/// floor, this test fails before any C-LEARN gate is even run. Uses synthetic
/// inputs only (no C-LEARN parse, no C-LEARN name).
#[test]
fn vdf_comparator_constants_and_floor_are_pinned() {
    // 1. The floor formula itself is `max(absolute, fraction * count)`.
    assert_eq!(
        min_matched(16),
        10,
        "16 vars: absolute floor (10) dominates"
    );
    assert_eq!(
        min_matched(5000),
        500,
        "5000 vars: fractional floor (10%) dominates"
    );

    // 2. The gate cannot pass vacuously: a comparison whose matched count is
    //    below the floor must PANIC even though every matched cell is in
    //    tolerance (the legacy `failures == 0` would pass it). 16 reference
    //    variables (floor = 10) with only ONE shared, in-tolerance ident.
    let names: &[&str] = &[
        "v00", "v01", "v02", "v03", "v04", "v05", "v06", "v07", "v08", "v09", "v10", "v11", "v12",
        "v13", "v14", "v15",
    ];
    let expected: Vec<(&str, Vec<f64>)> = names.iter().map(|n| (*n, vec![1.0, 1.0, 1.0])).collect();
    let sim_below: Vec<(&str, Vec<f64>)> = vec![("v00", vec![1.0, 1.0, 1.0])];
    let e = synthetic_results(&expected);
    let a = synthetic_results(&sim_below);
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let below = std::panic::catch_unwind(|| ensure_vdf_results(&e, &a));
    // A control: enough matched vars, all in tolerance, must NOT panic -- proving
    // the panic above is the FLOOR firing, not an unrelated failure.
    let a_ok = synthetic_results(&expected);
    let e_ok = synthetic_results(&expected);
    let ok = std::panic::catch_unwind(|| ensure_vdf_results(&e_ok, &a_ok));
    std::panic::set_hook(prev_hook);
    assert!(
        below.is_err(),
        "a below-floor comparison (1 of 16 matched) must PANIC, not pass vacuously"
    );
    assert!(
        ok.is_ok(),
        "an above-floor, in-tolerance comparison must pass (control)"
    );
}

/// The hardened `ensure_vdf_results` must FAIL (panic), rather than
/// vacuously pass, on a near-empty or degenerate comparison, while the
/// user-directed comparator reconciles the legitimate `:NA:`-sentinel and
/// near-zero cases. Each scenario builds synthetic `Results` literals (no
/// C-LEARN parse -- fast, runs in the default capped suite) and asserts the
/// panic/no-panic outcome via `catch_unwind`. This is a legitimate
/// test-of-a-panicking-assertion (distinct from the production `catch_unwind`
/// retired in Phase 6): `ensure_vdf_results` signals failure by panicking, so
/// the only way to assert "it failed" from a sibling test is to catch it.
#[test]
fn ensure_vdf_results_rejects_vacuous_comparisons() {
    // catch_unwind would otherwise dump each intentional panic's backtrace to
    // stderr, drowning the test log; silence the default hook for the duration.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let outcome = std::panic::catch_unwind(run_vacuous_comparison_scenarios);
    std::panic::set_hook(prev_hook);
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
}

fn run_vacuous_comparison_scenarios() {
    let na = simlin_base::float::NA;

    // A broad VDF reference: many variables, several steps each. The matched
    // floor is a fraction of this count, so a comparison that shares almost no
    // idents falls below it.
    let many = |fill: f64| -> Vec<(&'static str, Vec<f64>)> {
        let names: &[&str] = &[
            "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
            "juliet", "kilo", "lima", "mike", "november", "oscar", "papa",
        ];
        names
            .iter()
            .map(|n| (*n, vec![fill, fill, fill, fill]))
            .collect()
    };

    let asserts_panic = |label: &str, expected: &[(&str, Vec<f64>)], sim: &[(&str, Vec<f64>)]| {
        let e = synthetic_results(expected);
        let a = synthetic_results(sim);
        let r = std::panic::catch_unwind(|| ensure_vdf_results(&e, &a));
        assert!(
            r.is_err(),
            "{label}: expected ensure_vdf_results to PANIC, but it passed"
        );
    };
    let asserts_ok = |label: &str, expected: &[(&str, Vec<f64>)], sim: &[(&str, Vec<f64>)]| {
        let e = synthetic_results(expected);
        let a = synthetic_results(sim);
        let r = std::panic::catch_unwind(|| ensure_vdf_results(&e, &a));
        assert!(
            r.is_ok(),
            "{label}: expected ensure_vdf_results to PASS, but it panicked"
        );
    };

    // (1) Below-floor: VDF has 16 idents; sim shares only ONE (`alpha`). The
    //     per-step loop runs for one matched var -- finite, in tolerance -- so
    //     the legacy `failures == 0` check passes vacuously. The matched-floor
    //     guard must reject it.
    asserts_panic(
        "below-floor (1 of 16 matched)",
        &many(1.0),
        &[("alpha", vec![1.0, 1.0, 1.0, 1.0])],
    );

    // (2) Entirely-NaN core series: every shared ident matches, but one matched
    //     series is NaN at every step (the `build_results` all-NaN-unrecovered-
    //     span case). The legacy loop NaN-skips every cell -> `failures == 0`,
    //     vacuous pass. The NaN guard must reject an all-NaN core series.
    let mut expected_nan = many(2.0);
    let mut sim_nan = many(2.0);
    // Make `alpha`'s sim series entirely NaN.
    sim_nan[0].1 = vec![f64::NAN; 4];
    asserts_panic("entirely-NaN core series", &expected_nan, &sim_nan);

    // (3) Excessive NaN-skipped fraction: many matched cells are NaN-skipped
    //     (here, ~half of all matched cells across vars), even though no single
    //     series is entirely NaN. The global NaN-skipped-fraction guard must
    //     reject it.
    expected_nan = many(2.0);
    sim_nan = many(2.0);
    // Push the global NaN-skipped fraction past the threshold by NaN-ing 3 of
    // 4 steps in 12 of 16 vars (~56% of cells skipped).
    for (_n, series) in sim_nan.iter_mut().take(12) {
        series[0] = f64::NAN;
        series[1] = f64::NAN;
        series[2] = f64::NAN;
    }
    asserts_panic("excessive NaN-skipped fraction", &expected_nan, &sim_nan);

    // (4) Positive control: enough matched vars, all finite, all in tolerance.
    //     Guards must NOT false-trip.
    asserts_ok("positive control (well-formed)", &many(3.0), &many(3.0));

    // (5) `:NA:`-sentinel == Vensim 0: SIM is the finite `:NA:` sentinel where
    //     VDF renders `:NA:` as 0. This must reconcile as a MATCH, not fail.
    let mut expected_na = many(3.0);
    let mut sim_na = many(3.0);
    expected_na[0].1 = vec![0.0; 4]; // VDF renders :NA: as 0
    sim_na[0].1 = vec![na; 4]; // Simlin keeps the -2^109 sentinel
    asserts_ok(":NA:-sentinel vs VDF 0 (reconciled)", &expected_na, &sim_na);

    // (6) Spurious `:NA:`: SIM is `:NA:` but VDF has a genuine non-zero value.
    //     Simlin is spuriously `:NA:` where Vensim has data -- a REAL mismatch
    //     that must be caught, never silently reconciled.
    expected_na = many(3.0);
    sim_na = many(3.0);
    expected_na[0].1 = vec![42.0; 4]; // VDF genuinely non-zero
    sim_na[0].1 = vec![na; 4]; // Simlin spuriously :NA:
    asserts_panic(
        "spurious :NA: (SIM NA vs VDF nonzero)",
        &expected_na,
        &sim_na,
    );

    // (7a) Near-zero robustness, benign: VDF is a literal 0 and SIM is tiny
    //      jitter within the per-series absolute floor. The pure relative error
    //      would be ~100%; the abs+rel criterion must let it pass.
    let mut expected_nz = many(3.0);
    let mut sim_nz = many(3.0);
    // Series whose peak magnitude is ~10; a 1e-6 jitter at the 0 cell is far
    // below k*peak for any reasonable k. Use a non-zero peak elsewhere so the
    // per-series abs floor is meaningful.
    expected_nz[0].1 = vec![10.0, 0.0, 5.0, 0.0];
    sim_nz[0].1 = vec![10.0, 1e-6, 5.0, -1e-6];
    asserts_ok("near-zero jitter within abs floor", &expected_nz, &sim_nz);

    // (7b) Near-zero but MEANINGFUL: VDF is 0 yet SIM is a large value (same
    //      order as the series peak). The abs floor must NOT swallow this -- it
    //      is a genuine divergence and must fail.
    expected_nz = many(3.0);
    sim_nz = many(3.0);
    expected_nz[0].1 = vec![10.0, 0.0, 5.0, 0.0];
    sim_nz[0].1 = vec![10.0, 8.0, 5.0, 0.0]; // 8.0 at a cell where VDF is 0
    asserts_panic("near-zero but meaningful divergence", &expected_nz, &sim_nz);

    // (8) Reference-missing column: the VDF side is NaN at every step (a slot
    //     Vensim's save configuration omitted, decoded as all-NaN by the
    //     parser's missing-slot rule) while SIM has real values. There is no
    //     reference data to compare, so the column is skipped upfront and must
    //     neither fail nor trip the all-NaN / NaN-fraction guards. Contrast
    //     scenario (2): a SIM-side all-NaN series against a finite reference
    //     stays a hard degeneracy failure.
    let mut expected_missing = many(4.0);
    let sim_missing = many(4.0);
    expected_missing[0].1 = vec![f64::NAN; 4];
    asserts_ok(
        "reference-missing (all-NaN VDF column) skipped",
        &expected_missing,
        &sim_missing,
    );
}

/// `DELAYN`/`SMTHN` with no initial value are the canonical
/// `DELAY1`/`DELAY3`/`SMTH1`/`SMTH3` with the INPUT as the initial value (the
/// stdlib model's `isModuleInput(initial_value)` guard, XMILE 1.0 section
/// 3.5.3), an explicit fourth argument is that twin with the argument as the
/// initial value, and across a reset and rerun. The input varies in time so the initial value is observable: the
/// default twins start at the input's `t0` value, the explicit ones at 7.
#[test]
fn delayn_and_smthn_omitted_initial_values_are_the_input() {
    use simlin_base::common::Ident;

    let datamodel = simlin_engine::test_common::TestProject::new("alias_init")
        .with_sim_time(0.0, 10.0, 0.5)
        .aux("inp", "10 + TIME", None)
        .aux("d1_default", "DELAYN(inp, 2, 1)", None)
        .aux("d1_twin", "DELAY1(inp, 2, inp)", None)
        .aux("d3_default", "DELAYN(inp, 2, 3)", None)
        .aux("d3_twin", "DELAY3(inp, 2, inp)", None)
        .aux("s1_default", "SMTHN(inp, 2, 1)", None)
        .aux("s1_twin", "SMTH1(inp, 2, inp)", None)
        .aux("s3_default", "SMTHN(inp, 2, 3)", None)
        .aux("s3_twin", "SMTH3(inp, 2, inp)", None)
        .aux("d3_explicit", "DELAYN(inp, 2, 3, 7)", None)
        .aux("d3_explicit_twin", "DELAY3(inp, 2, 7)", None)
        .aux("s1_explicit", "SMTHN(inp, 2, 1, 7)", None)
        .aux("s1_explicit_twin", "SMTH1(inp, 2, 7)", None)
        .build_datamodel();

    let expected = simulated(&datamodel);
    let series = |results: &Results, name: &str| -> Vec<f64> {
        let off = results.offsets[&Ident::new(name)];
        (0..results.step_count)
            .map(|step| results.data[step * results.step_size + off])
            .collect()
    };
    for (spelling, twin) in [
        ("d1_default", "d1_twin"),
        ("d3_default", "d3_twin"),
        ("s1_default", "s1_twin"),
        ("s3_default", "s3_twin"),
        ("d3_explicit", "d3_explicit_twin"),
        ("s1_explicit", "s1_explicit_twin"),
    ] {
        assert_eq!(
            series(&expected, spelling),
            series(&expected, twin),
            "{spelling} is {twin}"
        );
    }
    // The initial value is observable, so the equalities above are not
    // trivially true: the default and explicit spellings differ at t0.
    for (default, explicit) in [("d3_default", "d3_explicit"), ("s1_default", "s1_explicit")] {
        assert_ne!(
            series(&expected, default)[0],
            series(&expected, explicit)[0],
            "{default} starts at the input, {explicit} at 7"
        );
    }

    // A reset and rerun reproduces every series bit for bit.
    let mut run = Simulation::compile(&datamodel, "main")
        .unwrap()
        .run()
        .unwrap();
    run.run_to(4.0).unwrap();
    run.reset();
    run.run_to_end().unwrap();
    let rerun = run.into_results();
    // Bit for bit: an unwired `initial_value` port's slot holds NaN, which
    // `==` never equates.
    assert!(
        rerun.data.len() == expected.data.len()
            && rerun
                .data
                .iter()
                .zip(expected.data.iter())
                .all(|(a, b)| a.to_bits() == b.to_bits()),
        "a run that is reset gives the same series again"
    );
}

/// GH #1027: a star range over a NON-CONTIGUOUS subdimension survives a
/// transpose, as the operand of a reducer and read per element.
///
/// The expected values are derived from the rules rather than from a run:
/// `Sub` is rows A and C, so the selection is 11+12+13 + 31+32+33 = 132 and
/// its maximum is 33; the dense transpose sums all twelve cells, 324. The
/// per-element consumer `t_elem[Other, Sub]` reads the same six cells.
#[test]
fn transposed_star_range_over_a_noncontiguous_subdimension_reads_its_own_selection() {
    let datamodel = simlin_engine::test_common::TestProject::new("star_transpose")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("Parent", &["A", "B", "C", "D"])
        .named_dimension("Sub", &["A", "C"])
        .named_dimension("Other", &["X", "Y", "Z"])
        .array_with_ranges(
            "arr[Parent,Other]",
            vec![
                ("A,X", "11"),
                ("A,Y", "12"),
                ("A,Z", "13"),
                ("B,X", "21"),
                ("B,Y", "22"),
                ("B,Z", "23"),
                ("C,X", "31"),
                ("C,Y", "32"),
                ("C,Z", "33"),
                ("D,X", "41"),
                ("D,Y", "42"),
                ("D,Z", "43"),
            ],
        )
        .scalar_aux("s_star", "SUM(arr[*:Sub, *])")
        .scalar_aux("s_star_t", "SUM(arr[*:Sub, *]')")
        .scalar_aux("mx_star_t", "MAX(arr[*:Sub, *]')")
        .scalar_aux("s_full_t", "SUM(arr[*, *]')")
        // Of a computed array, with and without the transpose.
        .scalar_aux("s_star_temp", "SUM(arr[*:Sub, *] * 2)")
        .scalar_aux("s_star_t_temp", "SUM(arr[*:Sub, *]' * 2)")
        // The per-element consumer of the transposed selection.
        .array_aux("t_elem[Other,Sub]", "arr[*:Sub, *]'")
        .scalar_aux("t_elem_sum", "SUM(t_elem[*, *])")
        .build_datamodel();

    let expected = simulated(&datamodel);
    let last = expected.iter().next_back().unwrap().to_vec();
    let at = |name: &str| -> f64 {
        let off = *expected
            .offsets
            .get(&simlin_base::common::Ident::new(name))
            .unwrap_or_else(|| panic!("{name} missing from results"));
        last[off]
    };

    assert_eq!(at("s_star"), 132.0, "the untransposed selection");
    assert_eq!(at("s_star_t"), 132.0, "the same selection, transposed");
    assert_eq!(at("mx_star_t"), 33.0, "its maximum, transposed");
    assert_eq!(at("s_full_t"), 324.0, "the dense-transpose control");
    assert_eq!(at("s_star_temp"), 264.0, "the selection, computed");
    assert_eq!(
        at("s_star_t_temp"),
        264.0,
        "the transposed selection, computed"
    );
    assert_eq!(at("t_elem_sum"), 132.0, "read per element");
    for (cell, value) in [
        ("t_elem[x,a]", 11.0),
        ("t_elem[x,c]", 31.0),
        ("t_elem[y,a]", 12.0),
        ("t_elem[y,c]", 32.0),
        ("t_elem[z,a]", 13.0),
        ("t_elem[z,c]", 33.0),
    ] {
        assert_eq!(at(cell), value, "{cell}");
    }
}

/// The last row of a run, keyed by result name (`"out[a1,x2]"` for one
/// element of an arrayed variable).
///
/// The axis-matching pins below assert single CELLS rather than whole rows:
/// what each pins is which source element one target element reads, and naming
/// the cell in the assertion is what makes a failure say which pairing moved.
fn last_row(datamodel: &simlin_base::datamodel::Project) -> HashMap<String, f64> {
    let results = simulated(datamodel);
    let last = results.iter().next_back().unwrap().to_vec();
    results
        .offsets
        .iter()
        .map(|(name, &off)| (name.as_str().to_string(), last[off]))
        .collect()
}

/// Read one cell of [`last_row`], with a message that names the missing key
/// rather than unwrapping a `None`.
fn cell(row: &HashMap<String, f64>, name: &str) -> f64 {
    *row.get(name)
        .unwrap_or_else(|| panic!("{name} missing from results"))
}

/// A dimension that an equation is over twice is TWO axes, and each occurrence is
/// supplied by its own.
///
/// `o[D,D] = square[*,*]` over `square[D,D]` pairs the first of each and the second
/// of each, so `o[d_i,d_j]` is `square[d_i,d_j]`, and not the diagonal.
///
/// `o_vec[D,D] = vec[*]` has one source axis and two candidates, of which it takes
/// the first. That is the element the subscript-less spelling `o_vec_bare[D,D] =
/// vec` reads, so the two agree.
///
/// Values are derived from the rules rather than from a run: `square[d_i,d_j]`
/// is `10i+j`, `vec[d_k]` is `10^(k-1)`, and `o_mul` is their product at the
/// two axes each factor is now paired with -- `o_mul[d2,d1]` is
/// `square[d2,d1] * vec[d2]`, 21*10 = 210.
#[test]
fn a_repeated_active_dimension_pairs_each_occurrence_with_its_own_axis() {
    let datamodel = simlin_engine::test_common::TestProject::new("repeated_dim")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("D", &["d1", "d2", "d3"])
        .array_with_ranges(
            "square[D,D]",
            vec![
                ("d1,d1", "11"),
                ("d1,d2", "12"),
                ("d1,d3", "13"),
                ("d2,d1", "21"),
                ("d2,d2", "22"),
                ("d2,d3", "23"),
                ("d3,d1", "31"),
                ("d3,d2", "32"),
                ("d3,d3", "33"),
            ],
        )
        .array_with_ranges("vec[D]", vec![("d1", "1"), ("d2", "10"), ("d3", "100")])
        .array_aux("o[D,D]", "square[*, *]")
        .array_aux("o_vec[D,D]", "vec[*]")
        .array_aux("o_vec_bare[D,D]", "vec")
        .array_aux("o_mul[D,D]", "square[*, *] * vec[*]")
        .build_datamodel();

    let row = last_row(&datamodel);
    for (name, value) in [
        ("o[d1,d1]", 11.0),
        ("o[d1,d2]", 12.0),
        ("o[d2,d1]", 21.0),
        ("o[d3,d2]", 32.0),
        ("o[d3,d3]", 33.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must be square[d_i,d_j]");
    }
    for (name, value) in [
        ("o_vec[d1,d3]", 1.0),
        ("o_vec[d2,d1]", 10.0),
        ("o_vec[d3,d1]", 100.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must be vec[d_i]");
        let bare = name.replace("o_vec[", "o_vec_bare[");
        assert_eq!(
            cell(&row, &bare),
            value,
            "the starred and the bare spelling must read the same element"
        );
    }
    assert_eq!(cell(&row, "o_mul[d2,d1]"), 210.0, "square[d2,d1] * vec[d2]");
    assert_eq!(cell(&row, "o_mul[d1,d3]"), 13.0, "square[d1,d3] * vec[d1]");
}

/// Two source axes that could each take one active axis are given different
/// ones: the allocation is ONE-TO-ONE.
///
/// `out[DimA,DimX] = src[*,*]` over `src[DimB,DimC]` with `DimB -> DimA` and
/// `DimC -> DimA`: both source axes match `DimA` through the mapping rung, and
/// searching per source axis independently lets both claim it -- every element
/// then read `src[b_i,c_i]`, the diagonal. With the allocation one-to-one
/// `DimB` takes `DimA` and `DimC` is left unpaired: nothing relates it to
/// `DimX`, so the read is refused as one paired by position alone (GH #1044),
/// naming `DimC` and only `DimC`.
#[test]
fn two_mapped_source_axes_cannot_both_read_one_active_axis() {
    let datamodel = simlin_engine::test_common::TestProject::new("one_to_one")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("DimA", &["a1", "a2", "a3"])
        .named_dimension_with_mapping("DimB", &["b1", "b2", "b3"], "DimA")
        .named_dimension_with_mapping("DimC", &["c1", "c2", "c3"], "DimA")
        .named_dimension("DimX", &["x1", "x2", "x3"])
        .array_const("src[DimB,DimC]", 1.0)
        .array_aux("out[DimA,DimX]", "src[*, *]")
        .build_datamodel();

    let reads: Vec<Vec<String>> = diagnostics(&datamodel)
        .iter()
        .filter_map(|d| d.mismatched_read().map(|read| read.unpaired.clone()))
        .collect();
    assert_eq!(reads, vec![vec!["dimc".to_string()]]);
}

/// What a star range goes along is the SUBDIMENSION it names, so it is not what an
/// equation over the PARENT is over.
///
/// In `out[Parent,Other] = arr[*:Sub,*]` over `arr[Parent,Other]`, rows `B` and `D`
/// are in no element of `Sub{A,C}`, so there is nothing for `out[b,x]` to read: 2
/// selected rows for 4 elements. The refusal is `MismatchedDimensions` on the
/// variable.
///
/// Three spellings: the plain read, the transposed one, and an equation over a
/// dimension that goes with `Parent` by a declared mapping. One over a dimension
/// mapped onto `Sub` itself is the control: each of its elements reads the `Sub` row
/// the mapping gives it (`m1` row `A`, `m2` row `C`).
#[test]
fn a_star_range_over_a_subdimension_is_refused_by_a_parent_target() {
    fn project(name: &str) -> simlin_engine::test_common::TestProject {
        simlin_engine::test_common::TestProject::new(name)
            .with_sim_time(0.0, 1.0, 1.0)
            .named_dimension("Parent", &["A", "B", "C", "D"])
            .named_dimension("Sub", &["A", "C"])
            .named_dimension("Other", &["X", "Y", "Z"])
            .array_with_ranges(
                "arr[Parent,Other]",
                vec![
                    ("A,X", "11"),
                    ("A,Y", "12"),
                    ("A,Z", "13"),
                    ("B,X", "21"),
                    ("B,Y", "22"),
                    ("B,Z", "23"),
                    ("C,X", "31"),
                    ("C,Y", "32"),
                    ("C,Z", "33"),
                    ("D,X", "41"),
                    ("D,Y", "42"),
                    ("D,Z", "43"),
                ],
            )
    }

    // Each row asserts the WHOLE diagnostic vector rather than "contains", so that
    // nothing else is refused either.
    let plain = project("star_parent").array_aux("out[Parent,Other]", "arr[*:Sub, *]");
    assert_eq!(
        plain.error_diagnostics(),
        vec![("main.out".to_string(), ErrorCode::MismatchedDimensions)],
        "the plain read must be refused, not compiled onto Parent's rows"
    );

    let transposed = project("star_parent_t").array_aux("out_t[Other,Parent]", "arr[*:Sub, *]'");
    assert_eq!(
        transposed.error_diagnostics(),
        vec![("main.out_t".to_string(), ErrorCode::MismatchedDimensions)],
        "the transposed read must be refused too"
    );

    let mapped = project("star_parent_mapped")
        .named_dimension_with_mapping("DimM", &["m1", "m2", "m3", "m4"], "Parent")
        .array_aux("out[DimM,Other]", "arr[*:Sub, *]");
    assert_eq!(
        mapped.error_diagnostics(),
        vec![("main.out".to_string(), ErrorCode::MismatchedDimensions)],
        "a target axis mapped onto Parent must be refused as well"
    );

    let mapped_to_sub = project("star_sub_mapped")
        .named_dimension_with_mapping("DimM", &["m1", "m2"], "Sub")
        .array_aux("out[DimM,Other]", "arr[*:Sub, *]");
    let results = mapped_to_sub
        .simulate()
        .expect("a target axis mapped onto Sub reads Sub's rows");
    for (cell, want) in [
        ("out[m1,x]", 11.0),
        ("out[m1,z]", 13.0),
        ("out[m2,x]", 31.0),
        ("out[m2,z]", 33.0),
    ] {
        assert_eq!(results[cell].last(), Some(&want), "{cell}");
    }
}

/// Two arrays added go together through a declared MAPPING, not by name alone.
///
/// In `out[X,DimB] = a[*,*] + b_arr[*]` over `a[X,DimB]` and `b_arr[DimA]` with
/// `DimB -> DimA`, each element adds the mapped one: `out[x_i,b_j]` is
/// `a[x_i,b_j] + b_arr[a_j]`, `10i+j + 100j`.
#[test]
fn arrays_go_together_through_a_declared_mapping() {
    let datamodel = simlin_engine::test_common::TestProject::new("bounds_mapping")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("X", &["x1", "x2"])
        .named_dimension("DimA", &["a1", "a2", "a3"])
        .named_dimension_with_mapping("DimB", &["b1", "b2", "b3"], "DimA")
        .array_with_ranges(
            "a[X,DimB]",
            vec![
                ("x1,b1", "11"),
                ("x1,b2", "12"),
                ("x1,b3", "13"),
                ("x2,b1", "21"),
                ("x2,b2", "22"),
                ("x2,b3", "23"),
            ],
        )
        .array_with_ranges(
            "b_arr[DimA]",
            vec![("a1", "100"), ("a2", "200"), ("a3", "300")],
        )
        .array_aux("out[X,DimB]", "a[*, *] + b_arr[*]")
        .build_datamodel();

    let row = last_row(&datamodel);
    for (name, value) in [
        ("out[x1,b1]", 111.0),
        ("out[x1,b2]", 212.0),
        ("out[x2,b3]", 323.0),
    ] {
        assert_eq!(
            cell(&row, name),
            value,
            "{name} must be a[x_i,b_j] + b_arr[a_j]"
        );
    }
}

/// Of the dimensions that a mapping relates it to, a flow's goes with the FIRST that
/// its stock is over, whichever way round the mapping is declared.
///
/// `level[T1,T2]` has an inflow `flow[S]`, with `S -> T2` and `T1 -> S`: `T1` is the
/// first, so `level[t_i,u_j]` accumulates `flow[s_i]`. The order is Simlin's own.
/// With `dt` = 1 over one step the stock's final value IS its inflow.
#[test]
fn a_source_axis_takes_the_first_target_the_mapping_rung_relates_it_to() {
    let datamodel = simlin_engine::test_common::TestProject::new("mapping_suborder")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension_with_mapping("S", &["s1", "s2", "s3"], "T2")
        .named_dimension_with_mapping("T1", &["t1", "t2", "t3"], "S")
        .named_dimension("T2", &["u1", "u2", "u3"])
        .array_flow_with_ranges("flow[S]", vec![("s1", "1"), ("s2", "2"), ("s3", "4")])
        .array_stock("level[T1,T2]", "0", &["flow"], &[], None)
        .build_datamodel();

    let row = last_row(&datamodel);
    for (name, value) in [
        ("level[t1,u2]", 1.0),
        ("level[t2,u1]", 2.0),
        ("level[t3,u3]", 4.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must accumulate flow[s_i]");
    }
}

/// A two-argument `RAMP(slope, start)` ends at the final time of the run, inside
/// a submodule too: `RAMP(2, 3)` comes to `2*(10-3) = 14`, whatever variables the
/// submodule has of its own (`d_const = 7`).
#[test]
fn two_arg_ramp_in_submodule_reads_root_final_time() {
    use simlin_base::common::Ident;
    use simlin_base::datamodel;

    let sim_specs = datamodel::SimSpecs {
        start: 0.0,
        stop: 10.0,
        dt: datamodel::Dt::Dt(1.0),
        save_step: Some(datamodel::Dt::Dt(1.0)),
        sim_method: datamodel::SimMethod::Euler,
        time_units: None,
    };

    let const_aux = |ident: &str, value: &str| {
        datamodel::Variable::Aux(datamodel::Aux {
            ident: ident.to_string(),
            equation: datamodel::Equation::Scalar(value.to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        })
    };

    let datamodel = datamodel::Project {
        name: "ramp_submodule".to_string(),
        sim_specs: sim_specs.clone(),
        dimensions: vec![],
        units: vec![],
        models: vec![
            datamodel::Model {
                name: "main".to_string(),
                sim_specs: None,
                variables: vec![datamodel::Variable::Module(datamodel::Module {
                    ident: "sub".to_string(),
                    model_name: "ramp_model".to_string(),
                    documentation: String::new(),
                    units: None,
                    references: vec![],
                    compat: datamodel::Compat::default(),
                    ai_state: None,
                    uid: None,
                })]
                .into(),
                views: vec![],
                loop_metadata: vec![],
                groups: vec![],
                macro_spec: None,
            },
            datamodel::Model {
                name: "ramp_model".to_string(),
                sim_specs: None,
                variables: vec![
                    const_aux("a_const", "1"),
                    const_aux("b_const", "1"),
                    const_aux("c_const", "1"),
                    const_aux("d_const", "7"),
                    datamodel::Variable::Aux(datamodel::Aux {
                        ident: "ramped".to_string(),
                        equation: datamodel::Equation::Scalar("RAMP(2, 3)".to_string()),
                        documentation: String::new(),
                        units: None,
                        gf: None,
                        ai_state: None,
                        uid: None,
                        compat: datamodel::Compat::default(),
                    }),
                ]
                .into(),
                views: vec![],
                loop_metadata: vec![],
                groups: vec![],
                macro_spec: None,
            },
        ],
        source: None,
        ai_information: None,
    };

    // Saved steps are time = 0, 1, 2, ..., 10 (11 steps). With slope=2,
    // start=3, end=final_time=10, the correct RAMP series is:
    //   t <= 3        => 0
    //   3 < t < 10    => 2 * (t - 3)
    //   t >= 10       => 2 * (10 - 3) = 14
    let expected_ramp: Vec<f64> = (0..=10)
        .map(|t| {
            let t = t as f64;
            if t <= 3.0 {
                0.0
            } else if t < 10.0 {
                2.0 * (t - 3.0)
            } else {
                14.0
            }
        })
        .collect();

    let results = simulated(&datamodel);
    let at = results.offsets[&Ident::new("sub·ramped")];
    let ramped: Vec<f64> = results.iter().map(|row| row[at]).collect();

    assert_eq!(
        ramped.len(),
        expected_ramp.len(),
        "unexpected number of saved steps for sub·ramped"
    );
    for (i, (actual, want)) in ramped.iter().zip(expected_ramp.iter()).enumerate() {
        assert!(
            (actual - want).abs() < 1e-9,
            "sub·ramped at step {i} (time {i}): expected {want}, got {actual}"
        );
    }
}

fn simulate_path(xmile_path: &str) {
    simulate_path_excluding(xmile_path, &[]);
}

/// Like [`simulate_path`], but carves a set of base-variable names out
/// of the comparison *and* the compiled model. Each excluded variable is
/// (a) removed from every datamodel model before compilation -- so a single
/// not-yet-supported variable does not block the whole model from
/// compiling -- and (b) skipped in every comparison. Every *other* variable stays a hard
/// genuine-Vensim equality gate. This is the general narrowing mechanism for
/// gating a model on the variables it DOES support while a separately-tracked
/// gap on one variable is fixed; no corpus model currently needs it (the last
/// user, `vector.xmile`'s `y`, became a full gate once GitHub #578 closed), but
/// it is kept as the backing implementation of [`simulate_path`] (`excluded`
/// = `&[]`) and for the next such gap.
fn simulate_path_excluding(xmile_path: &str, excluded: &[&str]) {
    eprintln!("model: {xmile_path}");

    let datamodel_project = {
        let f = File::open(xmile_path).unwrap();
        let mut f = BufReader::new(f);

        let datamodel_project = xmile::project_from_reader(&mut f);
        if let Err(ref err) = datamodel_project {
            eprintln!("model '{xmile_path}' error: {err}");
        }
        let mut datamodel_project = datamodel_project.unwrap();
        // Drop excluded variables from every model. An excluded variable is
        // one we intentionally do not gate on yet (tracked separately); if
        // it fails to compile it would otherwise abort the whole project
        // and prevent gating the variables we DO support.
        for model in &mut datamodel_project.models {
            model
                .variables
                .retain(|v| !excluded.contains(&v.get_ident()));
        }
        datamodel_project
    };

    let expected = load_expected_results(xmile_path).unwrap();
    ensure_results_excluding(&expected, &simulated(&datamodel_project), excluded);

    // Protobuf round-trip: the decoded project must equal the original, which is
    // the whole claim: what a project comes to is a function of what is in it.
    //
    // The XMILE round-trip below deliberately still simulates: it asserts NO
    // datamodel equality (the reader legitimately normalizes), so simulating
    // the re-read project is the only thing that pins its behaviour.
    {
        use simlin_formats::buffa::Message;

        let buf = serialize(&datamodel_project).unwrap().encode_to_vec();

        let datamodel_project2 =
            deserialize(project_io::Project::decode_from_slice(&buf).unwrap()).unwrap();
        assert_eq!(datamodel_project, datamodel_project2);
    }

    // serialize our project back to XMILE
    let serialized_xmile = xmile::project_to_xmile(&datamodel_project).unwrap();

    // and then read it back in from the XMILE string and simulate it
    let (roundtripped_project, results_xmile) = {
        let mut xmile_reader = BufReader::new(serialized_xmile.as_bytes());
        let roundtripped_project = xmile::project_from_reader(&mut xmile_reader).unwrap();

        let results = simulated(&roundtripped_project);
        (roundtripped_project, results)
    };
    ensure_results_excluding(&expected, &results_xmile, excluded);

    // finally ensure that if we re-serialize to XMILE the results are
    // byte-for-byte identical (we aren't losing any information)
    let serialized_xmile2 = xmile::project_to_xmile(&roundtripped_project).unwrap();
    assert_eq!(&serialized_xmile, &serialized_xmile2);
}

/// Holds a model with a conveyor or a queue to what comes back from a protobuf and from
/// an XMILE save of it: that runs to the same numbers, or is refused for its queue as
/// the model is. What is known of the conveyors' numbers is in `conveyors.rs`.
fn survives_a_save(xmile_path: &str) {
    eprintln!("model (conveyors and queues): {xmile_path}");

    let datamodel_project = {
        let f = File::open(xmile_path).unwrap();
        let mut f = BufReader::new(f);
        xmile::project_from_reader(&mut f)
            .unwrap_or_else(|e| panic!("failed to parse {xmile_path}: {e}"))
    };

    let baseline = try_simulated(&datamodel_project);
    let has_a_queue = std::fs::read_to_string(xmile_path)
        .unwrap()
        .contains("<queue");
    assert_eq!(baseline.is_err(), has_a_queue);
    let runs_as_it_did = |project: &simlin_base::datamodel::Project| match &baseline {
        Ok(baseline) => ensure_results(baseline, &simulated(project)),
        Err(why) => assert_eq!(try_simulated(project).as_ref().err(), Some(why)),
    };

    // The conveyor, the queue and the `<overflow/>` have to come back, or the model
    // runs as if it had an ordinary stock there, and says nothing.
    let datamodel_proto = {
        use simlin_formats::buffa::Message;

        let buf = serialize(&datamodel_project).unwrap().encode_to_vec();
        deserialize(project_io::Project::decode_from_slice(&buf).unwrap()).unwrap()
    };
    assert_eq!(datamodel_project, datamodel_proto);
    runs_as_it_did(&datamodel_proto);

    // XMILE round-trip, then a byte-identical re-serialization.
    let serialized_xmile = xmile::project_to_xmile(&datamodel_project).unwrap();
    let roundtripped_project = {
        let mut xmile_reader = BufReader::new(serialized_xmile.as_bytes());
        xmile::project_from_reader(&mut xmile_reader).unwrap()
    };
    runs_as_it_did(&roundtripped_project);
    let serialized_xmile2 = xmile::project_to_xmile(&roundtripped_project).unwrap();
    assert_eq!(&serialized_xmile, &serialized_xmile2);
}

/// The `.xmile`/`.stmx` model files in `dir`, sorted. Everything else in a fixture
/// directory (READMEs, the conveyor reference prototype, `__pycache__`) is not a
/// model and is not accounted for.
fn model_files_in(dir: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {dir}: {e}"))
        .map(|entry| entry.expect("dir entry").file_name())
        .filter_map(|name| name.to_str().map(str::to_owned))
        .filter(|name| name.ends_with(".xmile") || name.ends_with(".stmx"))
        .collect();
    names.sort();
    names
}

#[test]
fn conveyors_and_queues_survive_a_save() {
    for dir in ["../../test/conveyors", "../../test/queues"] {
        for name in model_files_in(dir) {
            survives_a_save(&format!("{dir}/{name}"));
        }
    }
}

/// Load the reference series that sits beside a Vensim `.mdl` fixture.
///
/// The reference was produced by Vensim, so it is marked `is_vensim` whichever
/// container it came from. That is also what the `.dat` branch below already
/// does: `compat::load_dat` sets `is_vensim: true` unconditionally, while
/// `compat::load_csv` sets `false` (it also reads Stella exports). Marking it
/// here keeps the two branches of this one function consistent.
///
/// The flag selects `ensure_results`' relative epsilon, `max(5e-6 * magnitude,
/// 2e-3)`, so it only ever LOOSENS the comparison, and only for values above
/// ~400; below that the strict absolute 2e-3 bound still governs. Exactly one
/// fixture needs it: `arithmetics_exp`, whose `expo[sub5]` is `(-1.3)^30` and
/// whose Vensim `.tab` records `-2620` at ~6 significant figures where the true
/// double is `-2619.995643649961`. (`arithmetics` has three columns above the
/// threshold -- `262144`, `262144`, `4096` -- but all are exact powers of two, so
/// they clear the absolute bound and never reach the relative arm.)
///
/// The sibling `.xmile` loader (`load_expected_results`) reads these SAME
/// reference files and deliberately leaves `is_vensim = false`. Setting it there
/// would loosen ~100 gates that today pass at the strict absolute bound -- a
/// silent weakening in exchange for nothing, since none of them needs it. The
/// flag is a tolerance knob, not a provenance record; it is turned on only where
/// a fixture demonstrably requires it.
fn load_expected_results_for_mdl(mdl_path: &str) -> Option<Results> {
    let mdl_name = std::path::Path::new(mdl_path).file_name().unwrap();
    let dir_path = &mdl_path[0..(mdl_path.len() - mdl_name.len())];
    let dir_path = std::path::Path::new(dir_path);

    for (output_file, delimiter) in OUTPUT_FILES.iter() {
        let output_path = dir_path.join(output_file);
        if !output_path.exists() {
            continue;
        }
        let mut results = load_csv(&output_path.to_string_lossy(), *delimiter).unwrap();
        results.is_vensim = true;
        return Some(results);
    }

    let dat_file = mdl_path.replace(".mdl", ".dat");
    let dat_path = std::path::Path::new(&dat_file);
    if dat_path.exists() {
        return Some(load_dat(&dat_file).unwrap());
    }

    None
}

/// Simulate a Vensim MDL file and compare with the output beside it.
fn simulate_mdl_path(mdl_path: &str) {
    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let results = simulated(&datamodel_project);

    let expected = load_expected_results_for_mdl(mdl_path)
        .unwrap_or_else(|| panic!("no reference data found for {mdl_path}"));
    ensure_results(&expected, &results);
}

/// Simulate a Vensim MDL file that references external data files.
/// Uses FilesystemDataProvider to resolve GET DIRECT references.
fn simulate_mdl_path_with_data(mdl_path: &str) {
    eprintln!("model (vensim mdl with data): {mdl_path}");

    let mdl_abs = std::path::Path::new(mdl_path);
    let model_dir = mdl_abs
        .parent()
        .unwrap_or_else(|| panic!("no parent dir for {mdl_path}"));

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let provider = FilesystemDataProvider::new(model_dir);
    let datamodel_project = open_vensim_with_data(&contents, Some(&provider))
        .unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let results = simulated(&datamodel_project);

    let expected = load_expected_results_for_mdl(mdl_path)
        .unwrap_or_else(|| panic!("no reference data found for {mdl_path}"));
    ensure_results(&expected, &results);
}

#[test]
fn simulates_aliases() {
    simulate_path("../../test/alias1/alias1.stmx");
}

#[test]
fn simulates_init_builtin() {
    simulate_path("../../test/builtin_init/builtin_init.stmx");
}

#[test]
fn simulates_arrays() {
    simulate_path("../../test/arrays1/arrays.stmx");
}

#[test]
fn simulates_array_sum_simple() {
    simulate_path("../../test/array_sum_simple/array_sum_simple.xmile");
}

#[test]
fn simulates_array_sum_expr() {
    simulate_path("../../test/array_sum_expr/array_sum_expr.xmile");
}

#[test]
fn simulates_array_multi_source() {
    // Tests multi-array expressions like SUM(a[*] + b[*])
    simulate_path("../../test/array_multi_source/array_multi_source.xmile");
}

#[test]
fn simulates_array_broadcast() {
    // Tests cross-dimension broadcasting like sales[Region,Product] * price[Region]
    // where price is broadcast over the Product dimension.
    simulate_path("../../test/array_broadcast/array_broadcast.xmile");
}

/// GH #995: an array function whose array operand is COMPUTED rather than a plain
/// reference: VECTOR SORT ORDER, RANK and VECTOR ELM MAP against hand-computed
/// values, with a control (`order_ref`) that sorts the same array through a named
/// variable.
#[test]
fn simulates_vector_computed_operand() {
    simulate_path("../../test/vector_computed_operand/vector_computed_operand.xmile");
}

/// GH #995: an array-valued `PREVIOUS()` / `INIT()` operand. Every source array
/// moves with time, so reading what it is where what it was is meant is a
/// different answer at every step but the first; `order_ref` is the control,
/// sorting the same freeze captured per element.
#[test]
fn simulates_vector_snapshot_operand() {
    simulate_path("../../test/vector_snapshot_operand/vector_snapshot_operand.xmile");
}

#[test]
fn simulates_modules() {
    simulate_path("../../test/modules_hares_and_foxes/modules_hares_and_foxes.stmx");
}

#[test]
fn simulates_modules2() {
    simulate_path("../../test/modules2/modules2.xmile");
}

#[test]
fn simulates_circular_dep_1() {
    simulate_path("../../test/circular-dep-1/model.stmx");
}

#[test]
fn simulates_previous() {
    simulate_path("../../test/previous/model.stmx");
}

#[test]
fn simulates_modules_with_complex_idents() {
    simulate_path("../../test/modules_with_complex_idents/modules_with_complex_idents.stmx");
}

#[test]
fn simulates_step_into_smth1() {
    simulate_path("../../test/step_into_smth1/model.stmx");
}

#[test]
fn simulates_subscript_index_name_values() {
    simulate_path("../../test/subscript_index_name_values/model.stmx");
}

// `test/sdeverywhere/models/except/except.xmile` is not simulated: xmutil drops
// EXCEPT semantics and subscript mappings when converting MDL to XMILE, so the
// fixture's equations are incomplete and no run of it could be correct. The MDL
// path carries the coverage instead (`simulates_except` / `simulates_except2`).

/// Vensim's operator-precedence and -associativity reference models. Neither was
/// in any run set, which is why the XMILE parser's left-associative `^` silently
/// disagreed with `output.tab` (`cons4^cons3^cons2` computed `4096` where Vensim
/// records `262144 == 4^(3^2)`) and with the repo's own MDL reader. They are the
/// regression guard for the whole "printed text re-parses to a different AST"
/// class (#912/#913): every unary/`^`/parenthesization interaction Vensim
/// distinguishes appears here as a separate `expo[subN]` / `product[subN]` slot
/// with a checked-in expected value.
#[test]
fn simulates_arithmetics() {
    simulate_mdl_path("../../test/test-models/tests/arithmetics/test_arithmetics.mdl");
}

#[test]
fn simulates_arithmetics_exp() {
    simulate_mdl_path("../../test/test-models/tests/arithmetics_exp/test_arithmetics_exp.mdl");
}

/// The `.mdl` twin of `tests_logicals_test_logicals` (which runs the `.xmile`).
///
/// Only the XMILE spelling was in the run set, so nothing carried `:AND:` /
/// `:OR:` / `:NOT:` through the MDL importer's precedence-free `xmile_compat`
/// re-emission at all -- the path where a disagreement between `mdl::parser` and
/// the XMILE grammar silently changes an equation's meaning. Checked against
/// Vensim's own `output.csv`.
///
/// It does NOT cover the precedence INTERACTION: `test_logicals.mdl` uses each of
/// the three operators in isolation, never mixed with each other or with a
/// relational, so it would pass with `and`/`or` sharing one level. The
/// interaction is covered by the unit test
/// `mdl::tests::logical_precedence_survives_the_mdl_to_xmile_laundering`. A
/// corpus fixture with a Vensim reference for mixed logical/comparison
/// precedence is wanted, and is tracked on #914.
#[test]
fn simulates_logicals_mdl() {
    simulate_mdl_path("../../test/test-models/tests/logicals/test_logicals.mdl");
}

#[test]
fn simulates_except() {
    simulate_mdl_path("../../test/sdeverywhere/models/except/except.mdl");
}

#[test]
fn simulates_except2() {
    simulate_mdl_path("../../test/sdeverywhere/models/except2/except2.mdl");
}

/// A model read back from its protobuf simulates as the model did, where a
/// variable's only definition is an :EXCEPT: equation (`g[DimA] :EXCEPT: [A1]
/// = 7`, which leaves g[A1] undefined) beside ones whose :EXCEPT: default
/// fills what the other equations leave. The web editor stores projects, and
/// its undo history, as protobuf, so a default that came back applying where
/// it did not would change the model under a person's edits.
#[test]
fn except_defaults_survive_a_protobuf_round_trip() {
    use simlin_formats::buffa::Message;

    for path in [
        "../../test/sdeverywhere/models/except/except.mdl",
        "../../test/sdeverywhere/models/except2/except2.mdl",
    ] {
        let contents = std::fs::read_to_string(path).unwrap();
        let project = open_vensim(&contents).unwrap();
        let buf = serialize(&project).unwrap().encode_to_vec();
        let decoded = deserialize(project_io::Project::decode_from_slice(&buf).unwrap()).unwrap();

        let (before, after) = (simulated(&project), simulated(&decoded));
        assert_eq!(before.offsets, after.offsets, "{path}");
        let bits = |r: &Results| r.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert!(
            bits(&before) == bits(&after),
            "{path}: the round trip changed what it simulates"
        );
    }
}

/// End-to-end test for EXCEPT through the MDL->simulation pipeline.
/// Uses a model without cross-dimension mappings so it doesn't hit the
/// DimD->DimA mapping limitation that blocks the full except/except2 models.
#[test]
fn simulates_except_basic_mdl() {
    let mdl = "\
{UTF-8}
DimA: A1, A2, A3 ~~|
SubA: A2, A3 ~~|
g[DimA] :EXCEPT: [A1] = 7 ~~|
g[A1] = 10 ~~|
h[DimA] :EXCEPT: [SubA] = 8 ~~|
p[DimA] :EXCEPT: [A1] = 2 ~~|
p[A1] = 5 ~~|
s[A3] = 13 ~~|
s[SubA] :EXCEPT: [A3] = 14 ~~|
u[DimA] :EXCEPT: [A1] = 1 ~~|
u[A1] = 99 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let datamodel_project =
        open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse except_basic mdl: {e}"));

    let results = simulated(&datamodel_project);

    let get = |name: &str| -> f64 {
        let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
        let off = results.offsets[&ident];
        results.iter().next().unwrap()[off]
    };

    // g[DimA] :EXCEPT: [A1] = 7, g[A1] = 10
    assert!((get("g[a1]") - 10.0).abs() < 1e-10, "g[A1] should be 10");
    assert!((get("g[a2]") - 7.0).abs() < 1e-10, "g[A2] should be 7");
    assert!((get("g[a3]") - 7.0).abs() < 1e-10, "g[A3] should be 7");

    // h[DimA] :EXCEPT: [SubA] = 8 (no overrides for A2, A3). Vensim defines
    // no h[A2] or h[A3] at all -- its output for the sdeverywhere `except`
    // model lists only h[A1] -- so the 0 here is Simlin's fabricated value
    // for an element with no equation, named by the MissingElementEquation
    // warning, not a Vensim result.
    assert!((get("h[a1]") - 8.0).abs() < 1e-10, "h[A1] should be 8");
    assert!(
        (get("h[a2]") - 0.0).abs() < 1e-10,
        "h[A2] is Simlin's fabricated 0 (Vensim has no such element)"
    );
    assert!(
        (get("h[a3]") - 0.0).abs() < 1e-10,
        "h[A3] is Simlin's fabricated 0 (Vensim has no such element)"
    );
    // ... and the warning names those two elements on h, one row each.
    let diagnostics = diagnostics(&datamodel_project);
    let missing: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code() == ErrorCode::MissingElementEquation)
        .map(|d| (d.variable.as_deref(), d.element()))
        .collect();
    assert_eq!(
        missing,
        [(Some("h"), Some("a2")), (Some("h"), Some("a3"))],
        "{diagnostics:?}"
    );

    // p[DimA] :EXCEPT: [A1] = 2, p[A1] = 5
    assert!((get("p[a1]") - 5.0).abs() < 1e-10, "p[A1] should be 5");
    assert!((get("p[a2]") - 2.0).abs() < 1e-10, "p[A2] should be 2");
    assert!((get("p[a3]") - 2.0).abs() < 1e-10, "p[A3] should be 2");

    // s[A3] = 13, s[SubA] :EXCEPT: [A3] = 14 => s[A2]=14, s[A3]=13
    assert!((get("s[a2]") - 14.0).abs() < 1e-10, "s[A2] should be 14");
    assert!((get("s[a3]") - 13.0).abs() < 1e-10, "s[A3] should be 13");

    // u[DimA] :EXCEPT: [A1] = 1, u[A1] = 99
    assert!((get("u[a1]") - 99.0).abs() < 1e-10, "u[A1] should be 99");
    assert!((get("u[a2]") - 1.0).abs() < 1e-10, "u[A2] should be 1");
    assert!((get("u[a3]") - 1.0).abs() < 1e-10, "u[A3] should be 1");
}

/// Vensim `:NA:` is a *finite* sentinel value (`-2^109`, the "missing data"
/// marker), NOT IEEE NaN. The canonical Vensim idiom is the existence test
/// `IF THEN ELSE(x = :NA:, fallback, x)`, which only works because `:NA:` is a
/// finite number ordinary `=` equality can match. Representing it as NaN poisons
/// every downstream arithmetic expression (NaN is absorbing), which is the engine
/// bug behind C-LEARN's residual all-NaN cascade.
///
/// This test pins the corrected semantics end-to-end through the real
/// pipeline: `probe` produces `:NA:` for `Time > 5`,
/// the existence test recovers a finite fallback there, and `:NA:` arithmetic
/// stays finite. Under the old NaN representation `na_plus = :NA: + 10` is NaN,
/// which is what a finite sentinel rules out.
#[test]
fn na_existence_test_and_arithmetic_finite() {
    let mdl = "\
{UTF-8}
probe =
	IF THEN ELSE(Time > 5, :NA:, Time)
	~~|
out =
	IF THEN ELSE(probe = :NA:, -1, probe)
	~~|
na_plus =
	:NA: + 10
	~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 10 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let datamodel_project =
        open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse na test mdl: {e}"));

    let results = simulated(&datamodel_project);

    let off = |name: &str| -> usize {
        let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
        results.offsets[&ident]
    };
    let at =
        |name: &str, step: usize| -> f64 { results.data[step * results.step_size + off(name)] };

    // The single canonical Vensim `:NA:` sentinel: a finite number, never NaN.
    let na = simlin_base::float::NA;
    assert!(na.is_finite(), ":NA: sentinel must be finite");

    // 11 saved steps for Time 0..=10.
    assert_eq!(results.step_count, 11, "expected 11 saved steps");

    for step in 0..results.step_count {
        let time = at("time", step);
        let probe = at("probe", step);
        let out = at("out", step);
        let na_plus = at("na_plus", step);

        // `:NA:` arithmetic is finite (NaN would poison this -- the core bug).
        assert!(
            na_plus.is_finite(),
            "na_plus (:NA: + 10) must be finite at t={time}, got {na_plus}"
        );
        assert!(
            (na_plus - (na + 10.0)).abs() < 1e-10,
            "na_plus must equal -2^109 + 10 at t={time}, got {na_plus}"
        );

        if time > 5.0 {
            // probe evaluates to the finite :NA: sentinel for Time > 5.
            assert!(
                (probe - na).abs() < 1e-10,
                "probe must be the :NA: sentinel for t={time}, got {probe}"
            );
            // The existence test fires: out takes the fallback (-1), finite.
            assert!(
                (out - (-1.0)).abs() < 1e-10,
                "existence test must select fallback (-1) for t={time}, got {out}"
            );
        } else {
            // probe is the genuine Time value; existence test does NOT fire.
            assert!(
                (probe - time).abs() < 1e-10,
                "probe must equal Time for t={time}, got {probe}"
            );
            assert!(
                (out - time).abs() < 1e-10,
                "out must equal probe (=Time) for t={time}, got {out}"
            );
        }
    }
}

// SDEverywhere test models from test/sdeverywhere/models/**/*.xmile
// These are Vensim models converted to XMILE format.
corpus_tests! {
    module: sdeverywhere;
    // Passing tests
    active_initial => "test/sdeverywhere/models/active_initial/active_initial.xmile",
    comments => "test/sdeverywhere/models/comments/comments.xmile",
    delay => "test/sdeverywhere/models/delay/delay.xmile",
    elmcount => "test/sdeverywhere/models/elmcount/elmcount.xmile",
    index => "test/sdeverywhere/models/index/index.xmile",
    initial => "test/sdeverywhere/models/initial/initial.xmile",
    lookup => "test/sdeverywhere/models/lookup/lookup.xmile",
    pulsetrain => "test/sdeverywhere/models/pulsetrain/pulsetrain.xmile",
    sir => "test/sdeverywhere/models/sir/sir.xmile",
    smooth => "test/sdeverywhere/models/smooth/smooth.xmile",
    smooth3 => "test/sdeverywhere/models/smooth3/smooth3.xmile",
    specialchars => "test/sdeverywhere/models/specialchars/specialchars.xmile",
    subalias => "test/sdeverywhere/models/subalias/subalias.xmile",
    trend => "test/sdeverywhere/models/trend/trend.xmile",
    //
    // xmutil strips GET DIRECT CONSTANTS data during conversion. Tested via MDL path.
    // "test/sdeverywhere/models/directconst/directconst.xmile",
    longeqns => "test/sdeverywhere/models/longeqns/longeqns.xmile",
    npv => "test/sdeverywhere/models/npv/npv.xmile",
    sample => "test/sdeverywhere/models/sample/sample.xmile",
    sum => "test/sdeverywhere/models/sum/sum.xmile",
    //
    // --- XMILE-path limitations (xmutil conversion issues) ---
    //
    // Tested via simulates_allocate_xmile
    // "test/sdeverywhere/models/allocate/allocate.xmile",
    //
    // xmutil converts DELAY FIXED into delay1 approximation which produces NaN.
    // Tested via MDL path.
    // "test/sdeverywhere/models/delayfixed/delayfixed.xmile",
    // "test/sdeverywhere/models/delayfixed2/delayfixed2.xmile",
    //
    // xmutil strips GET DIRECT CONSTANTS during XMILE conversion, leaving
    // empty equations. Not yet fully testable via MDL path: the MDL parser
    // now handles +/- signed literals in number lists and mixed fixed-element/
    // dimension subscripts, but multiple TabbedArray definitions for the same
    // variable (e.g. z[C1,...] and z[C2,...]) are not yet merged into a single
    // Arrayed equation.
    // "test/sdeverywhere/models/arrays_cname/arrays_cname.xmile",
    // "test/sdeverywhere/models/arrays_varname/arrays_varname.xmile",
    //
    // xmutil strips GET DIRECT DATA during conversion, leaving empty equations.
    // Tested via the MDL path (simulates_directdata_mdl etc.).
    // "test/sdeverywhere/models/directdata/directdata.xmile",
    //
    // xmutil strips GET DIRECT LOOKUPS during conversion
    // "test/sdeverywhere/models/directlookups/directlookups.xmile",
    //
    // xmutil strips GET DIRECT SUBSCRIPT during conversion
    // "test/sdeverywhere/models/directsubs/directsubs.xmile",
    //
    // xmutil drops EXCEPT semantics and subscript mappings in XMILE conversion,
    // so only the MDL path is covered (`simulates_except`, `simulates_except2`,
    // both of which RUN -- they are not `#[ignore]`d).
    // "test/sdeverywhere/models/except/except.xmile",
    // "test/sdeverywhere/models/except2/except2.xmile",
    //
    // xmutil strips GET XLS DATA during conversion. The MDL file has variables
    // with no equations (e.g. D Values, BC Values) that Vensim populates from
    // companion extdata_data.dat via implicit per-run data loading, which the
    // engine does not auto-discover. Not testable via MDL path.
    // "test/sdeverywhere/models/extdata/extdata.xmile",
    //
    // xmutil strips GET DATA BETWEEN TIMES calls, leaving broken data variable
    // references. The MDL path also cannot simulate this model: the normalizer
    // wraps GET DATA BETWEEN TIMES in opaque {GET DATA(...)} references, which
    // the XMILE equation lexer silently discards as comments, producing empty
    // equations. Additionally, Values[DimA] requires external data from
    // getdata_data.dat via implicit per-run loading. Not testable via MDL path.
    // "test/sdeverywhere/models/getdata/getdata.xmile",
    //
    // xmutil drops subscript mappings in XMILE conversion.
    // Tested via MDL path.
    // "test/sdeverywhere/models/mapping/mapping.xmile",
    // "test/sdeverywhere/models/multimap/multimap.xmile",
    //
    // xmutil doesn't inline external data from prune_data.dat into XMILE.
    // The MDL file has variables with no equations (A Values, BC Values, D Values,
    // etc.) that Vensim populates from prune_data.dat via implicit per-run data
    // loading, which the engine does not auto-discover. Not testable via MDL path.
    // "test/sdeverywhere/models/prune/prune.xmile",
    //
    // xmutil expands QUANTUM(x,q) -> (q)*INT((x)/(q)), but INT is floor
    // per XMILE spec while Vensim INTEGER is truncation-toward-zero.
    // This gives wrong results for negative inputs. Tested via MDL path.
    // "test/sdeverywhere/models/quantum/quantum.xmile",
    //
    // xmutil drops subscript mappings. Tested via MDL path.
    // "test/sdeverywhere/models/subscript/subscript.xmile",
    //
    // --- Engine limitations ---
    //
    // NotSimulatable: element-level circular dependency (ce[t2] depends on ecc[t1],
    // ecc[t1] depends on ce[t1]) -- requires element-level dependency resolution
    // "test/sdeverywhere/models/ref/ref.xmile",
    //
    // NotSimulatable: element-level circular dependency via both XMILE and MDL paths
    // "test/sdeverywhere/models/interleaved/interleaved.xmile",
    //
    // Vensim implicit data variable loading: "A Values[DimA]" has no equation
    // in the MDL -- values come from the companion sumif_data.dat file via Vensim's
    // implicit per-run data loading, distinct from GET DIRECT DATA. The engine has no
    // mechanism to auto-discover and load companion .dat files by convention.
    // The SUM(IF ...) arithmetic pattern itself is covered by
    // array_tests::sum_of_conditional_tests.
    // "test/sdeverywhere/models/sumif/sumif.xmile",
    //
    // VECTOR ELM MAP now matches genuine Vensim (per-element base + full
    // source array, out-of-range -> :NA:, no modulo). vector.xmile is
    // exercised through all three comparison paths by the dedicated
    // `simulates_vector_xmile_genuine` test below, NOT here: that test gates
    // EVERY variable in the model (including the ELM MAP base/full-source
    // variables c/f/g, the scalar-source ELM MAP `y`, and the 2-D VECTOR SORT
    // ORDER `p`) as a hard genuine-Vensim equality against
    // test/sdeverywhere/models/vector/vector.dat, with no exclusions. It lives
    // in its own test only so its provenance can be documented; the comparison
    // is the same full one this list would run.
    // "test/sdeverywhere/models/vector/vector.xmile",  // -> simulates_vector_xmile_genuine
    //
    // --- Permanently excluded (not test models) ---
    //
    // Preprocessing test files with no simulation output
    // "test/sdeverywhere/models/flatten/expected.xmile",
    // "test/sdeverywhere/models/flatten/input1.xmile",
    // "test/sdeverywhere/models/flatten/input2.xmile",
    // "test/sdeverywhere/models/preprocess/expected.xmile",
    // "test/sdeverywhere/models/preprocess/input.xmile",
    //
    // Nested model directory duplicate, no .dat
    // "test/sdeverywhere/models/sir/model/sir.xmile",
}

/// Genuine-Vensim regression gate for VECTOR ELM MAP cross-dimension
/// resolution. `vector.xmile` is
/// compared against the real-Vensim `vector.dat` through all three
/// of [`simulate_path`]'s checks (a run, a protobuf round-trip, an XMILE round-trip).
///
/// Every variable is a hard genuine-Vensim equality gate. In particular the
/// ELM MAP base/full-source variables must match
/// `vector.dat` exactly: `c[A1..A3] = 10 + VECTOR ELM MAP(b[B1], a[DimA])`
/// is `11, 12, 12`; `f[DimA,DimB] = VECTOR ELM MAP(d[DimA,B1], a[DimA])` is
/// `1, 5, 6` (broadcast across DimB); and
/// `g[DimA,DimB] = VECTOR ELM MAP(d[DimA,B1], e[DimA,DimB])` is
/// `1, 4, 5, 2, 3, 6`. So do every non-ELM-MAP variable the model also
/// exercises (1-D VSO `l`/`m`, VECTOR SELECT `q`/`r`/`s`, reducers
/// `u`/`v`/`w`, and the rest).
///
/// The 2-D `p[DimA,DimB] = VECTOR SORT ORDER(o[DimA,DimB], ASCENDING)` is a
/// hard gate (GitHub #576, closed): the #585 fix made VECTOR SORT ORDER rank
/// *per iterated row* (innermost dim = sorted axis, 0-based), so the engine
/// produces `p = [0,1,1,0,0,1]`, matching `vector.dat` exactly. Real-Vensim
/// multi-dimensional VSO semantics are independently confirmed by C-LEARN
/// (`simulates_clearn` vs `Ref.vdf`).
///
/// The scalar-source / expression-offset `y[DimA] = VECTOR ELM MAP(x[three],
/// (DimA-1))` is also a hard gate now (GitHub #578, closed): a fully-collapsed
/// source element reference keeps its base offset, and the per-element constant
/// offset folds to a direct read of the source's full storage
/// (`y[A1]=3,y[A2]=4,y[A3]=5` in `vector.dat`).
///
/// No variables are carved out: every variable in `vector.xmile` is a hard
/// genuine-Vensim equality gate.
#[test]
fn simulates_vector_xmile_genuine() {
    simulate_path("../../test/sdeverywhere/models/vector/vector.xmile");
}

/// The MDL twin of `simulates_vector_xmile_genuine`: the SAME model, through
/// the MDL importer instead of the XMILE reader, against the same real-Vensim
/// `vector.dat`.
///
/// This gate did not exist, and its absence hid a defect for as long as the
/// fixture has. The importer expanded every subscripted LHS into per-element
/// slots, so `y[DimA] = VECTOR ELM MAP(x[three], (DimA - 1))` -- legal Vensim,
/// and correct through the XMILE reader -- became three slots each carrying an
/// unresolvable `DimA - 1` and failed to compile. Running only the XMILE file
/// meant the two readers were never compared on a model that uses dimension
/// arithmetic. `mdl::convert::apply_to_all_tests` pins the mechanism; this pins
/// it against genuine Vensim output.
#[test]
fn simulates_vector_mdl_genuine() {
    simulate_mdl_path("../../test/sdeverywhere/models/vector/vector.mdl");
}

#[test]
fn simulates_lookup_arrayed() {
    simulate_path("../../test/lookup_arrayed/lookup_arrayed.xmile");
}

/// Per-element lookups against Vensim's own run, one of them listed out of x
/// order: `lookup2dim[B,E]((2,-3),(1,-7),(0,-1))`, which Vensim reads as the
/// curve through its points in x order.
#[test]
fn simulates_subscripted_lookups_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/subscripted_lookups/test_subscripted_lookups.mdl",
    );
}

/// Vensim reads a lookup listed out of x order as the curve through its points
/// (`simulates_subscripted_lookups_mdl` is its own output for one), so the
/// importer holds the points in x order, the ones sharing an x in the order
/// listed. The project then has one table: what it holds is what the compiler
/// reads, what an editor draws, and what an XMILE save writes, which XMILE 1.0
/// section 4.1.3 requires to be ascending.
#[test]
fn a_vensim_lookup_listed_out_of_x_order_is_imported_in_x_order() {
    let table = |name: &str, points: &str| format!("{name}({points})\n\t~\t\n\t~\t\t|\n\n");
    let mut mdl = "{UTF-8}\n".to_string();
    mdl.push_str(&table("descending", "(2,-3),(1,-7),(0,-1)"));
    mdl.push_str(&table("stepped", "(0,1),(1,2),(1,5),(2,6)"));
    mdl.push_str(&table("stepped out of order", "(2,6),(1,2),(1,5),(0,1)"));
    mdl.push_str("reader = descending(Time)\n\t~\t\n\t~\t\t|\n\n");
    for control in ["INITIAL TIME = 0", "FINAL TIME = 2", "TIME STEP = 0.5"] {
        mdl.push_str(&format!("{control}\n\t~\t\n\t~\t\t|\n\n"));
    }
    mdl.push_str("SAVEPER = TIME STEP\n\t~\t\n\t~\t\t|\n\n");
    mdl.push_str("\\\\\\---/// Sketch information - do not modify anything except names\n");

    let datamodel = open_vensim(&mdl).unwrap();
    let points = |name: &str| -> (Vec<f64>, Vec<f64>) {
        let variable = datamodel.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == name)
            .unwrap_or_else(|| panic!("{name} is imported"));
        let simlin_base::datamodel::Variable::Aux(aux) = variable else {
            panic!("{name} is an auxiliary");
        };
        let gf = aux.gf.as_ref().expect("its table is imported");
        (gf.x_points.clone().expect("x points"), gf.y_points.clone())
    };
    assert_eq!(
        points("descending"),
        (vec![0.0, 1.0, 2.0], vec![-1.0, -7.0, -3.0])
    );
    let stepped = (vec![0.0, 1.0, 1.0, 2.0], vec![1.0, 2.0, 5.0, 6.0]);
    assert_eq!(points("stepped"), stepped);
    assert_eq!(points("stepped_out_of_order"), stepped);

    // The curve through the points: -1 at 0, -4 at 0.5, -7 at 1, -5 at 1.5.
    let results = simulated(&datamodel);
    let reader = results.offsets[&simlin_base::common::Ident::new("reader")];
    let series: Vec<f64> = results.iter().map(|row| row[reader]).collect();
    assert_eq!(series, [-1.0, -4.0, -7.0, -5.0, -3.0]);

    let saved = simlin_formats::to_xmile(&datamodel).unwrap();
    assert!(saved.contains("<xpts>0,1,2</xpts>"), "{saved}");
    assert!(!saved.contains("<xpts>2,1"), "{saved}");
}

/// The example on Vensim's reference pages for its three lookup functions,
/// read from MDL: `LOOK((0,1),(1,1),(2,2))` at -1, 1.5 and 2.5
/// (vensim.com/documentation/fn_lookup_extrapolate.html, fn_lookup_forward.html
/// and fn_lookup_backward.html give the values asserted here).
#[test]
fn vensims_documented_lookup_examples_simulate_as_documented() {
    let call = |name: &str, function: &str, at: &str| {
        format!("{name} = {function}(look, {at})\n\t~\t\n\t~\t\t|\n\n")
    };
    let mut mdl = "{UTF-8}\nlook((0,1),(1,1),(2,2))\n\t~\t\n\t~\t\t|\n\n".to_string();
    let documented = [
        ("extrapolate below", "LOOKUP EXTRAPOLATE", "-1", 1.0),
        ("extrapolate inside", "LOOKUP EXTRAPOLATE", "1.5", 1.5),
        ("extrapolate above", "LOOKUP EXTRAPOLATE", "2.5", 2.5),
        ("forward below", "LOOKUP FORWARD", "-1", 1.0),
        ("forward inside", "LOOKUP FORWARD", "1.5", 2.0),
        ("forward above", "LOOKUP FORWARD", "2.5", 2.0),
        ("backward below", "LOOKUP BACKWARD", "-1", 1.0),
        ("backward inside", "LOOKUP BACKWARD", "1.5", 1.0),
        ("backward above", "LOOKUP BACKWARD", "2.5", 2.0),
    ];
    for (name, function, at, _) in documented {
        mdl.push_str(&call(name, function, at));
    }
    for control in ["INITIAL TIME = 0", "FINAL TIME = 1", "TIME STEP = 1"] {
        mdl.push_str(&format!("{control}\n\t~\t\n\t~\t\t|\n\n"));
    }
    mdl.push_str("SAVEPER = TIME STEP\n\t~\t\n\t~\t\t|\n\n");
    mdl.push_str("\\\\\\---/// Sketch information - do not modify anything except names\n");

    let datamodel = open_vensim(&mdl).unwrap();
    let row = last_row(&datamodel);
    for (name, function, at, want) in documented {
        assert_eq!(
            cell(&row, &name.replace(' ', "_")),
            want,
            "{function}(LOOK, {at})"
        );
    }
}

/// A graphical function's `type` is read from XMILE and decides how the
/// variable that holds it reads it: XMILE 1.0 section 3.1.4. The points are `(0,0), (1,10), (2,10)`.
#[test]
fn an_xmile_graphical_functions_type_decides_how_it_is_read() {
    let model = |gf_type: &str, input: &str| {
        let xmile = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>gf</name><vendor>x</vendor><product version="1">x</product></header>
  <sim_specs method="Euler"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <aux name="out"><eqn>{input}</eqn><gf type="{gf_type}"><xpts>0,1,2</xpts><ypts>0,10,10</ypts></gf></aux>
    </variables>
  </model>
</xmile>"#
        );
        simlin_formats::open_xmile(&mut BufReader::new(xmile.as_bytes())).unwrap()
    };
    // (type, input, value): an intermediate input and one below the points.
    let rows = [
        ("continuous", "0.5", 5.0),
        ("continuous", "-1", 0.0),
        ("extrapolate", "0.5", 5.0),
        ("extrapolate", "-1", -10.0),
        ("discrete", "0.5", 0.0),
        ("discrete", "-1", 0.0),
    ];
    for (gf_type, input, want) in rows {
        let datamodel = model(gf_type, input);
        assert_eq!(
            cell(&last_row(&datamodel), "out"),
            want,
            "a {gf_type} function at {input}"
        );
        // The writer writes the type where the reader reads it.
        let saved = simlin_formats::to_xmile(&datamodel).unwrap();
        let reopened = simlin_formats::open_xmile(&mut BufReader::new(saved.as_bytes())).unwrap();
        assert_eq!(
            cell(&last_row(&reopened), "out"),
            want,
            "a saved {gf_type} function at {input}"
        );
    }
}

#[test]
fn simulates_subscript_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/subscript/subscript.mdl");
}

#[test]
fn simulates_mapping_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/mapping/mapping.mdl");
}

#[test]
fn simulates_multimap_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/multimap/multimap.mdl");
}

#[test]
fn simulates_npv_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/npv/npv.mdl");
}

/// Vensim's INTEGER and MODULO truncate toward zero: over the negative values
/// this model takes them of, `output.tab` has INTEGER(-9.9) = -9 and
/// MODULO(-9.9, 3) = -0.9, where a floor and a floored modulus give -10 and
/// 2.1.
#[test]
fn simulates_rounding_mdl() {
    simulate_mdl_path("../../test/test-models/tests/rounding/test_rounding.mdl");
}

/// The model at `path` runs and gives Vensim's results, which are beside it
/// (`delayfixed.dat`, `delayfixed2.dat`). A first-order delay in place of a fixed
/// one does not give them.
fn assert_fixed_delays(path: &str) {
    let contents = std::fs::read_to_string(path).unwrap();
    let datamodel = if path.ends_with(".mdl") {
        open_vensim(&contents).unwrap()
    } else {
        simlin_formats::open_xmile(&mut BufReader::new(contents.as_bytes())).unwrap()
    };
    let dat = std::path::Path::new(path).with_extension("dat");
    let mut expected = load_dat(dat.to_str().unwrap()).unwrap();
    expected.is_vensim = true;
    ensure_results(&expected, &simulated(&datamodel));
}

#[test]
fn simulates_delayfixed_xmile() {
    assert_fixed_delays("../../test/sdeverywhere/models/delayfixed/delayfixed.xmile");
}

#[test]
fn simulates_delayfixed_mdl() {
    assert_fixed_delays("../../test/sdeverywhere/models/delayfixed/delayfixed.mdl");
}

#[test]
fn simulates_delayfixed2_xmile() {
    assert_fixed_delays("../../test/sdeverywhere/models/delayfixed2/delayfixed2.xmile");
}

#[test]
fn simulates_delayfixed2_mdl() {
    assert_fixed_delays("../../test/sdeverywhere/models/delayfixed2/delayfixed2.mdl");
}

#[test]
fn simulates_sample_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/sample/sample.mdl");
}

#[test]
fn simulates_quantum_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/quantum/quantum.mdl");
}

/// The names of a dimension and of its parts, read as values, against Vensim.
#[test]
fn simulates_subscript_values_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/conditional_subscripts/test_conditional_subscripts.mdl",
    );
    simulate_mdl_path(
        "../../test/test-models/tests/subscript_definition/test_subscript_definition.mdl",
    );
}

/// VECTOR SELECT, every action, over one and two dimensions, against Vensim.
#[test]
fn simulates_vector_select_mdl() {
    simulate_mdl_path("../../test/test-models/tests/vector_select/test_vector_select.mdl");
}

/// Its expected values are worked out by hand, not Vensim's.
#[test]
fn simulates_vector_simple_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/vector_simple/vector_simple.mdl");
}

/// ALLOCATE BY PRIORITY over one, two, three and four dimensions, against
/// Vensim.
#[test]
fn simulates_allocate_by_priority_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/allocate_by_priority/test_allocate_by_priority.mdl",
    );
}

#[test]
fn simulates_allocate_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/allocate/allocate.mdl");
}

#[test]
fn simulates_allocate_xmile() {
    simulate_path("../../test/sdeverywhere/models/allocate/allocate.xmile");
}

#[test]
fn simulates_longeqns_mdl() {
    simulate_mdl_path("../../test/sdeverywhere/models/longeqns/longeqns.mdl");
}

// `test/sdeverywhere/models/getdata/` is not simulated on EITHER path, so it
// carries a comment rather than two permanently-`#[ignore]`d tests:
//
//   * XMILE: xmutil strips GET DATA BETWEEN TIMES during conversion, leaving
//     zeroed-out equations for every variable that depends on the data.
//   * MDL: the normalizer wraps GET DATA BETWEEN TIMES in opaque
//     `{GET DATA(...)}` references, which the XMILE equation lexer discards as
//     comments (empty equations for e.g.
//     `value_for_a1_at_time_minus_half_year_backward`); and `Values[DimA]` has
//     no equation at all, needing `getdata_data.dat` through Vensim's implicit
//     per-run data loading, which the engine does not auto-discover. Covering
//     it needs DataProvider integration for implicit companion `.dat` files.

/// GH #907: an XMILE `<element>` without an `<eqn>` child (gf-only, as Stella
/// exports for non-A2A graphical functions) is spec-legal (XMILE 4.5.2) and
/// must not fail the whole-file parse. This vendored fixture's
/// `Converter 1[Product]` carries one per-element gf per Product element plus
/// a top-level `<eqn>TIME</eqn>`. The reader maps the absent per-element eqns
/// to empty element equations and the top-level eqn to the EXCEPT default, so
/// every element's INPUT equation is TIME.
///
/// A value-bearing arrayed variable with per-element gfs is the arrayed
/// WITH LOOKUP shape: like Stella, the engine applies each element's own gf
/// to that shared input, so `Converter 1[elem] == gf_elem(TIME)` -- linear
/// interpolation over the element's `<ypts>` on the uniform x-grid 1..13
/// (`<xscale min="1" max="13">` with 13 points).
#[test]
fn opens_and_simulates_non_a2a_gf() {
    let path = "../../test/test-models/samples/arrays/non-a2a/non-a2a-gf.stmx";
    let f = File::open(path).unwrap();
    let mut f = BufReader::new(f);
    let project = xmile::project_from_reader(&mut f)
        .expect("gf-only <element> blocks must not fail the whole-file parse (GH #907)");

    let results = simulated(&project);

    let offset_of = |name: &str| -> usize {
        *results
            .offsets
            .iter()
            .find(|(k, _)| k.as_str() == name)
            .unwrap_or_else(|| panic!("missing {name}; have {:?}", results.offsets.keys()))
            .1
    };

    // Ground truth: the fixture's per-element <ypts>, sampled on the uniform
    // x-grid 1..13 (13 points), linearly interpolated -- the XMILE continuous
    // graphical-function semantics. Time runs 1..13 at dt = 1/4, so every
    // simulated time falls inside the table's x-range.
    let pizza_y = [
        97.3, 91.4, 86.5, 78.4, 71.9, 65.9, 57.8, 50.3, 43.8, 33.0, 20.0, 2.7, 0.0,
    ];
    let salad_y = [
        2.2, 5.9, 10.3, 14.9, 19.5, 30.8, 45.4, 53.5, 62.2, 68.6, 80.0, 92.4, 100.0,
    ];
    let interp = |y: &[f64; 13], t: f64| -> f64 {
        let pos = (t - 1.0).clamp(0.0, 12.0);
        let i = pos.floor() as usize;
        if i >= 12 {
            y[12]
        } else {
            y[i] + (pos - i as f64) * (y[i + 1] - y[i])
        }
    };

    let time_off = offset_of("time");
    for (elem, ys) in [("pizza", &pizza_y), ("salad", &salad_y)] {
        let conv_off = offset_of(&format!("converter_1[{elem}]"));
        for row in results.iter() {
            let t = row[time_off];
            let expected = interp(ys, t);
            assert!(
                (row[conv_off] - expected).abs() < 1e-9,
                "converter_1[{elem}] at t={t} must be gf_{elem}(TIME) = {expected}, \
                 got {} (raw TIME would mean the per-element gf was dropped)",
                row[conv_off]
            );
        }
    }
}

#[test]
fn bad_model_name() {
    let f = File::open(format!("../../{}", TEST_MODELS[0])).unwrap();
    let mut f = BufReader::new(f);
    let datamodel_project = xmile::project_from_reader(&mut f).unwrap();
    assert!(Simulation::compile(&datamodel_project, "blerg").is_err());
}

#[test]
fn simulates_wrld3_03() {
    let mdl_path = "../../test/metasd/WRLD3-03/wrld3-03.mdl";

    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let results = simulated(&datamodel_project);

    // Verify VDF parsing and record-based extraction succeed on the WRLD3
    // reference data. Full series-level comparison is checked by the
    // `simulates_clearn` path; here we only confirm the decoder recovers a
    // broad column set with the right time axis.
    let vdf_path = "../../test/metasd/WRLD3-03/SCEN01.VDF";
    let vdf_data_bytes =
        std::fs::read(vdf_path).unwrap_or_else(|e| panic!("failed to read {vdf_path}: {e}"));
    let vdf_file = simlin_formats::vdf::VdfFile::parse(vdf_data_bytes)
        .unwrap_or_else(|e| panic!("failed to parse VDF {vdf_path}: {e}"));
    let vdf_results = vdf_file
        .to_results_via_records()
        .unwrap_or_else(|e| panic!("VDF to_results_via_records failed: {e}"));
    assert!(
        vdf_results.offsets.len() > 200,
        "WRLD3: expected broad record-based mapping, got {}",
        vdf_results.offsets.len()
    );
    assert_eq!(vdf_results.step_count, results.step_count);
}

/// The exact number of `Ref.vdf` columns the C-LEARN comparison skips as
/// reference-missing (all-NaN VDF series). The VDF parser decodes Vensim's
/// raw-0 dynamic-class "not saved" OT slots as all-NaN (455 such slots on
/// `Ref.vdf`; see `vdf::extract_data` and `docs/design/vdf.md`), 434 of which
/// surface as named result columns (22 supplementary base variables, e.g.
/// `Target Value`, `Intensity RS target`, `sorted target value`).
///
/// This count is PINNED -- like `EXPECTED_VDF_RESIDUAL` it is a deliberate,
/// documented carve-out, not an open-ended skip: a block-decode regression
/// that turned a genuinely-saved column all-NaN would otherwise be silently
/// absorbed by the reference-missing skip. Asserted by the C-LEARN gates
/// (`simulates_clearn`) and by `clearn_residual_exactness`; the pin applies ONLY to the C-LEARN/`Ref.vdf`
/// path, not to generic comparator uses.
const CLEARN_REFERENCE_MISSING_COLUMNS: usize = 434;

/// Known-residual C-LEARN base-variable names excluded from the
/// `simulates_clearn` VDF gate. C-LEARN matches `Ref.vdf` within the 1%
/// cross-simulator tolerance on the overwhelming majority of its ~2951 matched
/// idents (after the pinned 434-column reference-missing skip); the few base
/// variables below are the residual that is accepted as is (GH #591).
///
/// This is a TRANSPARENT, documented carve-out, NOT a tolerance
/// loosening: the hard 1% comparison stays unconditional for every NON-excluded
/// variable, and the matched floor is checked AFTER exclusion (~2924 matched vs
/// a ~344 floor -- the exclusion cannot create a vacuous pass; pinned by
/// `vdf_comparator_constants_and_floor_are_pinned`). Each base below carries a
/// one-line sourced reason.
///
/// This set is GUARDED for exactness by `clearn_residual_exactness`, which
/// re-runs C-LEARN through the same `classify_vdf_ident` comparator with NO
/// exclusion and asserts the live failing set equals this list, failing loudly
/// (with the symmetric difference) if the residual grew (a regression) or shrank
/// (a fix that should prune the exclusion).
const EXPECTED_VDF_RESIDUAL: &[&str] = &[
    // No base below is the engine producing a wrong value on a meaningful magnitude.
    //
    // A bare graphical function has no series: it is a table and not a value. The VDF
    // reader still gives a column for the few descriptors that it cannot tell from a
    // variable's without a model (the `rs_hfc*` family and
    // `ref_global_emissions_from_graph_lookup`), and the comparator skips a VDF ident
    // that a run does not have.

    // ===== benign-near-zero (2): divergence ONLY on near-zero magnitudes =====
    // (cross-simulator f32/integration noise), never on a meaningful value.
    // GH #591 cluster 2, accepted as is.
    "co2eq_gap_closing_percentage", // ratio of near-equal small values; peak ~1.1e-2 (vdf -6.8e-4 vs sim 6.9e-4).
    "diffusion_flux", // ~2% on a small early transient (~7% of cells, vdf 0 vs sim ~5e-10); matches late.
    // ===== NaN-vs-:NA: (0): NONE in this list (by construction) =====
    // Where Vensim writes literal IEEE NaN and Simlin writes the finite `:NA:`
    // sentinel (`-2^109`, e.g. `slr_inches_from_2000`), the comparator NaN-skips
    // those cells and the finite tail matches within tolerance, so the series is
    // neither all-NaN nor has failing cells and never reaches the failure set.
    // Pinned independently by `classify_vdf_ident_nan_vs_na_skips_without_failing`.
    // The representation gap is GH #591's, accepted as is; not excluded here.

    // ===== boundary (2): match everywhere except :NA:-arithmetic cells =====
    // Vensim computes `-2*NA = -1.298e33` while Simlin keeps the bare `:NA:`
    // sentinel `-6.49e32` (`crate::float::NA`); NA-arithmetic is confirmed
    // CORRECT and explicitly out of scope (see `float::NA`). GH #591 cluster 1,
    // accepted as is.
    "historical_gdp", // non-:NA: cells match exactly (e.g. [oecd_us] 6.667e4); only -2*NA cells diverge.
    "last_set_target_year", // INIT(VECTOR SELECT(...)); every cell is -2*NA (vdf -1.298e33 vs sim -6.49e32 sentinel).
];

/// C-LEARN against `Ref.vdf`, Vensim's own run of it: within the 1% cross-simulator
/// tolerance on every matched ident but those of `EXPECTED_VDF_RESIDUAL`. It is the
/// engine's cross-simulator ground-truth gate.
#[test]
fn simulates_clearn() {
    let (vdf_results, results) = run_clearn_vs_vdf();

    // Hard 1% gate for every NON-excluded variable; the documented
    // EXPECTED_VDF_RESIDUAL bases (the #591 residual) are skipped. The matched floor is enforced AFTER exclusion, so this cannot
    // vacuously pass.
    let reference_missing =
        ensure_vdf_results_excluding(&vdf_results, &results, EXPECTED_VDF_RESIDUAL);
    // Pin the reference-missing skip so a block-decode regression that turns a
    // genuinely-saved column all-NaN cannot hide inside the skip.
    assert_eq!(
        reference_missing, CLEARN_REFERENCE_MISSING_COLUMNS,
        "Ref.vdf reference-missing column count drifted from the pinned \
         carve-out (see CLEARN_REFERENCE_MISSING_COLUMNS)"
    );
}

/// Read and parse the C-LEARN `.mdl` into a datamodel project. Heavy (C-LEARN is ~53k lines / 1.4 MB,
/// ~5s just to parse on release).
fn clearn_datamodel() -> simlin_base::datamodel::Project {
    let mdl_path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";

    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"))
}

/// Parse the C-LEARN `Ref.vdf` genuine-Vensim reference output into `Results`.
/// Shared by every C-LEARN comparison path so they assert against identical data.
fn clearn_vdf_results() -> Results {
    let vdf_path = "../../test/xmutil_test_models/Ref.vdf";
    let vdf_data_bytes =
        std::fs::read(vdf_path).unwrap_or_else(|e| panic!("failed to read {vdf_path}: {e}"));
    let vdf_file = simlin_formats::vdf::VdfFile::parse(vdf_data_bytes)
        .unwrap_or_else(|e| panic!("failed to parse VDF {vdf_path}: {e}"));
    vdf_file
        .to_results_via_records()
        .unwrap_or_else(|e| panic!("VDF to_results_via_records failed: {e}"))
}

/// Run C-LEARN and parse `Ref.vdf`, returning `(vdf_results, results)`. Shared by
/// `simulates_clearn` (the 1% gate) and `clearn_residual_exactness` (the
/// exclusion-exactness guard) so both compare the same data.
fn run_clearn_vs_vdf() -> (Results, Results) {
    let datamodel_project = clearn_datamodel();

    let results = simulated(&datamodel_project);

    let vdf_results = clearn_vdf_results();

    (vdf_results, results)
}

/// Committed regression guard that `EXPECTED_VDF_RESIDUAL` stays EXACT: it is
/// the precise set of C-LEARN base variables that the live `classify_vdf_ident`
/// comparator flags, neither over- nor under-broad. Runs C-LEARN through the
/// same end-to-end path as `simulates_clearn`, classifies EVERY matched ident
/// through the SAME comparator (`classify_vdf_ident`) with NO exclusion, and
/// collects the base name of every ident with a failing cell -- a tolerance
/// violation or spurious `:NA:` (`stats.failures > 0`) or an entirely-NaN core
/// series (`stats.all_nan`, which would trip the comparator's NaN guard). That
/// is exactly the membership `EXPECTED_VDF_RESIDUAL` carves out (a partial-NaN
/// series is NOT all-NaN and is NOT excluded -- see `EXPECTED_VDF_RESIDUAL`
/// cluster 3; a reference-missing all-NaN VDF column -- a slot Vensim never
/// saved -- is skipped here exactly as the comparator skips it). The global
/// NaN-skipped-fraction guard is a separate aggregate check enforced by
/// `simulates_clearn` itself, not a per-base membership driver.
///
/// Asserts the live set EQUALS `EXPECTED_VDF_RESIDUAL`, failing LOUDLY with the
/// symmetric difference if the residual GREW (a regression -- new divergence to
/// investigate) or SHRANK (an engine fix -- prune the now-
/// passing base from the exclusion). Reuses `classify_vdf_ident` (no comparator
/// duplication). Runs by default like `simulates_clearn`, whose fixture it
/// shares.
#[test]
fn clearn_residual_exactness() {
    use std::collections::BTreeSet;

    let (vdf_expected, results) = run_clearn_vs_vdf();
    assert_eq!(vdf_expected.step_count, results.step_count);

    // Classify every matched ident with NO exclusion and collect the base name
    // of each ident that the comparator flags (failing cell or all-NaN core
    // series) -- exactly the membership EXPECTED_VDF_RESIDUAL must carve out.
    let mut live_residual: BTreeSet<String> = BTreeSet::new();
    let mut matched = 0usize;
    let mut reference_missing = 0usize;
    for ident in vdf_expected.offsets.keys() {
        let Some(&sim_off) = results.offsets.get(ident) else {
            continue;
        };
        let vdf_off = vdf_expected.offsets[ident];
        // Mirror the comparator's reference-missing skip: an all-NaN VDF
        // column (a slot Vensim never saved) has no reference data and never
        // enters the residual set.
        if vdf_reference_is_missing(&vdf_expected, vdf_off) {
            reference_missing += 1;
            continue;
        }
        matched += 1;
        let stats = classify_vdf_ident(&vdf_expected, &results, vdf_off, sim_off);
        if stats.failures > 0 || stats.all_nan {
            live_residual.insert(vdf_ident_base_name(ident.as_str()).to_string());
        }
    }

    let expected_residual: BTreeSet<String> = EXPECTED_VDF_RESIDUAL
        .iter()
        .map(|s| s.to_string())
        .collect();

    let grew: Vec<&String> = live_residual.difference(&expected_residual).collect();
    let shrank: Vec<&String> = expected_residual.difference(&live_residual).collect();

    eprintln!(
        "clearn residual exactness: {matched} idents matched ({reference_missing} \
         reference-missing skipped); {} live residual bases vs {} excluded",
        live_residual.len(),
        expected_residual.len()
    );
    // Pin the reference-missing skip (see CLEARN_REFERENCE_MISSING_COLUMNS):
    // a block-decode regression that turned a genuinely-saved column all-NaN
    // must fail here, not silently join the skip.
    assert_eq!(
        reference_missing, CLEARN_REFERENCE_MISSING_COLUMNS,
        "Ref.vdf reference-missing column count drifted from the pinned \
         carve-out (see CLEARN_REFERENCE_MISSING_COLUMNS)"
    );
    assert!(
        grew.is_empty() && shrank.is_empty(),
        "EXPECTED_VDF_RESIDUAL is no longer exact.\n  \
         Newly-failing bases NOT in the exclusion (regression -- \
         investigate): {grew:?}\n  \
         Excluded bases that NO LONGER fail (a fix -- prune them from \
         EXPECTED_VDF_RESIDUAL): {shrank:?}"
    );
}

/// Issue #559 -- the C-LEARN `"Goal 1.5 for Temperature"` shape: a Vensim quoted
/// identifier containing a literal period (`"a.b"`, `"goal 1.5"`), whose period
/// is no module's separator. Two shapes:
///   A. a quoted-period constant *referenced* by a live var, proving its
///      identity resolves AND is usable in equations (`y = "a.b" + 1`);
///   B. a *dead* quoted-period constant plus an unrelated live `z`.
#[test]
fn simulates_quoted_period_ident() {
    // A: quoted-period constant referenced by a live variable.
    let mdl_a = "\
{UTF-8}
\"a.b\" = 5 ~~|
y = \"a.b\" + 1 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl_a);
    for step in 0..3 {
        let y = macro_test_value_at(&results, "y", step);
        assert!(
            (y - 6.0).abs() < 1e-9,
            "step {step}: y = {y}, expected 6 (= \"a.b\"(5) + 1); the \
             quoted-period ident must resolve and be usable"
        );
    }

    // B: a DEAD quoted-period constant (the exact C-LEARN
    // `"Goal 1.5 for Temperature"` shape) plus an unrelated live `z`.
    let mdl_b = "\
{UTF-8}
\"goal 1.5\" = 1.5 ~~|
z = 1 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl_b);
    for step in 0..3 {
        let z = macro_test_value_at(&results, "z", step);
        assert!(
            (z - 1.0).abs() < 1e-9,
            "step {step}: z = {z}, expected 1; a dead quoted-period \
             constant must not make the model NotSimulatable"
        );
    }
}

/// Read a `[t1]/[t2]/[t3]`-style element series out of a `Results`.
fn element_series(results: &Results, name: &str) -> Vec<f64> {
    let id = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
    let off = *results.offsets.get(&id).unwrap_or_else(|| {
        panic!(
            "{name:?} absent; have {:?}",
            results.offsets.keys().collect::<Vec<_>>()
        )
    });
    (0..results.step_count)
        .map(|s| results.iter().nth(s).unwrap()[off])
        .collect()
}

/// Compile an inline/loaded Vensim `.mdl` as a host does and
/// return `(compile_is_err, diagnostics)` WITHOUT panicking -- for fixtures
/// that are intentionally NOT simulatable (cycle/recurrence repros), where
/// we assert the *diagnostic code*, not a simulation result.
fn compile_diags(mdl: &str) -> (bool, Vec<Diagnostic>) {
    let dm = open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse mdl: {e}"));
    let is_err = Simulation::compile(&dm, "main").is_err();
    (is_err, diagnostics(&dm))
}

fn diag_code(d: &Diagnostic) -> Option<simlin_base::common::ErrorCode> {
    match &d.error {
        DiagnosticError::Equation(e) => Some(e.code),
        DiagnosticError::Model(e) => Some(e.code),
        _ => None,
    }
}

/// Issue #559, the C-LEARN `Emissions with cumulative constraints[COP,tNext] = ...
/// ecc[COP,tPrev]` shape, minimised to a single variable that reads its own other
/// elements (`test/sdeverywhere/models/self_recurrence`): `ecc[t1]=1;
/// ecc[tNext]=ecc[tPrev]+1` over the subrange `t1..t3`.
///
/// As a whole variable it reads itself and as elements it does not, so it has an
/// order, and simulates to the staggered series `ecc[t1]=1, ecc[t2]=2, ecc[t3]=3`,
/// constant across both saved steps: the recurrence is over the subrange, not over
/// time. The reader writes such a reference by the variable's own name, never as
/// `self`, which is a name of nothing outside `PREVIOUS`.
#[test]
fn self_recurrence_resolves_and_no_self_token_leak() {
    use simlin_base::common::ErrorCode;

    let mdl = std::fs::read_to_string(
        "../../test/sdeverywhere/models/self_recurrence/self_recurrence.mdl",
    )
    .expect("self_recurrence.mdl fixture must exist");
    let (compile_err, diags) = compile_diags(&mdl);

    // `self_recurrence` has exactly one non-control variable (`ecc`) and
    // self-contained dims, so the ONLY possible unknown is the leaked
    // `self` token.
    let self_leak = diags.iter().any(|d| {
        matches!(
            diag_code(d),
            Some(ErrorCode::UnknownDependency) | Some(ErrorCode::DoesNotExist)
        )
    });
    let has_circular = diags
        .iter()
        .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency));

    assert!(!compile_err, "{diags:#?}");
    assert!(!has_circular, "{diags:#?}");
    assert!(!self_leak, "{diags:#?}");

    // The staggered series
    // ecc[t1]=1, ecc[t2]=2, ecc[t3]=3 -- constant across both saved steps
    // (the recurrence is over the subrange, not over time).
    let r = run_inline_mdl(&mdl);
    assert_eq!(r.step_count, 2);
    assert_eq!(element_series(&r, "ecc[t1]"), vec![1.0, 1.0]);
    assert_eq!(element_series(&r, "ecc[t2]"), vec![2.0, 2.0]);
    assert_eq!(element_series(&r, "ecc[t3]"), vec![3.0, 3.0]);
}

/// Two real circles, which have no order as elements either.
#[test]
fn genuine_cycles_still_rejected() {
    use simlin_base::common::ErrorCode;

    // (1) Scalar 2-cycle `a=b+1; b=a+1`: a true algebraic loop.
    let two_cycle = "\
{UTF-8}
a = b + 1 ~~|
b = a + 1 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (err1, diags1) = compile_diags(two_cycle);
    assert!(err1, "scalar 2-cycle a=b+1;b=a+1 must be NotSimulatable");
    assert!(
        diags1
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency)),
        "scalar 2-cycle must report CircularDependency (genuine cycle \
         detection must not be weakened). Diagnostics: {diags1:#?}"
    );
    assert!(
        !diags1.iter().any(|d| matches!(
            diag_code(d),
            Some(ErrorCode::UnknownDependency) | Some(ErrorCode::DoesNotExist)
        )),
        "scalar 2-cycle has no undefined names; only CircularDependency \
         is expected. Diagnostics: {diags1:#?}"
    );

    // (2) `x[dimA]=x[dimA]+1`: every element reads itself, and what is said is that
    // it is a circle, not that a name is unknown.
    let same_elem = "\
{UTF-8}
dimA: a1, a2 ~~|
x[dimA] = x[dimA] + 1 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (err2, diags2) = compile_diags(same_elem);
    assert!(
        err2,
        "genuine same-element self x[dimA]=x[dimA]+1 must stay \
         NotSimulatable: a real cycle"
    );
    assert!(
        diags2
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency)),
        "genuine same-element self x[dimA]=x[dimA]+1 must report \
         CircularDependency: every element reads itself. Diagnostics: {diags2:#?}"
    );
    assert!(
        !diags2.iter().any(|d| matches!(
            diag_code(d),
            Some(ErrorCode::UnknownDependency) | Some(ErrorCode::DoesNotExist)
        )),
        "the `self` token must resolve to the real name `x`; a leaked \
         UnknownDependency/DoesNotExist here is a #559 name-resolution \
         regression, not the expected same-element-self-cycle verdict. \
         Diagnostics: {diags2:#?}"
    );
}

/// A variable that reads itself inside `PREVIOUS()`: the scalar
/// `x=PREVIOUS(x,0)`, and the shifted subrange `x[t1]=1;
/// x[tNext]=PREVIOUS(x[tPrev],0)`.
#[test]
fn previous_self_reference_still_resolves() {
    // Sub-case A: scalar self-in-PREVIOUS (the simplest form).
    let scalar = "\
{UTF-8}
x = PREVIOUS(x, 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (err_s, diags_s) = compile_diags(scalar);
    assert!(
        !err_s,
        "scalar x=PREVIOUS(x,0) must simulate. Diagnostics: {diags_s:#?}"
    );
    assert_eq!(run_inline_mdl(scalar).step_count, 3);

    // Sub-case B: shifted-subrange self-in-PREVIOUS.
    let shifted = "\
{UTF-8}
Target: (t1-t3)
\t~
\t~\t\t|

tNext: (t2-t3) -> tPrev
\t~
\t~\t\t|

tPrev: (t1-t2) -> tNext
\t~
\t~\t\t|
x[t1] = 1 ~~|

x[tNext] = PREVIOUS(x[tPrev], 0) ~~|

INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (err_b, diags_b) = compile_diags(shifted);
    assert!(
        !err_b,
        "shifted-subrange PREVIOUS self-ref must compile. Diagnostics: {diags_b:#?}"
    );
    let r = run_inline_mdl(shifted);
    assert_eq!(r.step_count, 3);
    // x[t1]=1 (base, constant); x[t2]=PREVIOUS(x[t1],0); x[t3]=PREVIOUS(x[t2],0).
    // PREVIOUS = init at t0 else prior-DT value -> the deterministic
    // staggered-recurrence series:
    assert_eq!(element_series(&r, "x[t1]"), vec![1.0, 1.0, 1.0]);
    assert_eq!(element_series(&r, "x[t2]"), vec![0.0, 1.0, 1.0]);
    assert_eq!(element_series(&r, "x[t3]"), vec![0.0, 0.0, 1.0]);
}

/// `SAMPLE IF TRUE` expands in the reader to
/// `( IF cond THEN input ELSE PREVIOUS(SELF, init) )`, where `SELF` is the
/// variable itself, over a subrange too.
#[test]
fn sample_if_true_subrange_self_template_unaffected() {
    let mdl = "\
{UTF-8}
Target: (t1-t3)
\t~
\t~\t\t|

tNext: (t2-t3) -> tPrev
\t~
\t~\t\t|

tPrev: (t1-t2) -> tNext
\t~
\t~\t\t|
k = 5 ~~|

a = 7 ~~|

c = 9 ~~|

y[t1] = SAMPLE IF TRUE(Time <= k, a, c) ~~|

y[tNext] = SAMPLE IF TRUE(Time <= k, a, c) ~~|

INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (err, diags) = compile_diags(mdl);
    assert!(
        !err,
        "SAMPLE IF TRUE over a subrange must compile. Diagnostics: {diags:#?}"
    );
    let r = run_inline_mdl(mdl);
    assert_eq!(r.step_count, 3);
    // Time=0,1,2 are all <= k(5) -> condition always true -> output is the
    // sampled input a(7) at every element/step (the SELF/previous branch
    // is never taken; this exercises the template's structure intact).
    assert_eq!(element_series(&r, "y[t1]"), vec![7.0, 7.0, 7.0]);
    assert_eq!(element_series(&r, "y[t2]"), vec![7.0, 7.0, 7.0]);
    assert_eq!(element_series(&r, "y[t3]"), vec![7.0, 7.0, 7.0]);
}

/// `ref.mdl`: `ce[t1]=1; ce[tNext]=ecc[tPrev]+1; ecc[t1]=ce[t1]+1;
/// ecc[tNext]=ce[tNext]+1` over the subrange `t1..t3`. As whole variables `ce` and
/// `ecc` read each other, and as elements they have an order:
///   ce[t1]=1, ce[t2]=3, ce[t3]=5, ecc[t1]=2, ecc[t2]=4, ecc[t3]=6
/// (worked out by hand in `ref.dat`).
#[test]
fn ref_mdl_multi_variable_recurrence_simulates() {
    simulate_mdl_path("../../test/sdeverywhere/models/ref/ref.mdl");
}

/// `interleaved.mdl`: `x=1; a[A1]=x; a[A2]=y; y=a[A1]; b[DimA]=a[DimA]`. As whole
/// variables `a` and `y` read each other; element by element `x -> a[A1] -> y ->
/// a[A2]` is an order. Everything is 1.
#[test]
fn interleaved_mdl_element_interleave_simulates() {
    simulate_mdl_path("../../test/sdeverywhere/models/interleaved/interleaved.mdl");
}

/// Two stocks whose initial values are worked out from each other's element by
/// element: `cs[t1]=1; cs[tNext]=ecs[tPrev]+1; ecs[t1]=cs[t1]+1; ecs[tNext]=cs[tNext]+1`.
/// As whole variables they are a circle, as elements they are not, and nothing flows,
/// so they hold what they start at.
#[test]
fn stocks_that_start_from_each_others_elements() {
    simulate_mdl_path("../../test/sdeverywhere/models/init_recurrence/init_recurrence.mdl");
}

/// `ecc[t1] = 1; ecc[tNext] = INITIAL(ecc[tPrev] * 2)`: what a function makes for each
/// element on the way is in the elements' order with them.
#[test]
fn elements_that_start_from_each_other_through_a_function() {
    simulate_mdl_path("../../test/sdeverywhere/models/helper_recurrence/helper_recurrence.mdl");
}

/// Elements that start from each other, by way of a macro that only passes on:
/// `:MACRO: INIT(x) = INITIAL(x)` before the equations of `helper_recurrence.mdl`.
/// The import renames `INITIAL(...)` to `INIT(...)`, which is the macro's name then,
/// and the numbers are the same: `ecc[t1]=1, ecc[t2]=2, ecc[t3]=4`.
#[test]
fn simulates_passthrough_init_macro_element_recurrence() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_init_recurrence/macro_init_recurrence.mdl",
    );
}

/// Nothing is wrong with `ref.mdl` and `interleaved.mdl`, whose variables read each
/// other only as wholes: neither a circle nor a name that is unknown is told.
#[test]
fn ref_interleaved_inter_variable_cycles_simulate_no_circular_no_leak() {
    use simlin_base::common::ErrorCode;
    for path in [
        "../../test/sdeverywhere/models/ref/ref.mdl",
        "../../test/sdeverywhere/models/interleaved/interleaved.mdl",
    ] {
        let mdl =
            std::fs::read_to_string(path).unwrap_or_else(|e| panic!("missing fixture {path}: {e}"));
        let (compile_err, diags) = compile_diags(&mdl);
        assert!(!compile_err, "{path}: {diags:#?}");
        let wrong = |d| {
            matches!(
                diag_code(d),
                Some(
                    ErrorCode::CircularDependency
                        | ErrorCode::UnknownDependency
                        | ErrorCode::DoesNotExist
                )
            )
        };
        assert!(!diags.iter().any(wrong), "{path}: {diags:#?}");
    }
}

/// Issue #559 (end-to-end). A 1D stock whose INTEG rate references a
/// higher-rank flow pinned to one element of the extra dimension
/// (`stock1d[scenario] = INTEG(fluxatm[scenario] - flux2d[scenario, L1], 0)`,
/// `flux2d[scenario, layers]`; C-LEARN's `c_in_mixed_layer` /
/// `heat_in_atmosphere_and_upper_ocean`). The reader keeps the pinned slice in the
/// stock's net flow and does not wire the 2D `flux2d` as a named outflow of it.
/// `fluxatm`(2) - `flux2d[*,L1]`(1) = 1 per step into `stock1d` (init 0): [0, 1].
#[test]
fn simulates_subscript_pinned_higher_rank_flow() {
    use simlin_base::common::ErrorCode;
    let mdl = "\
{UTF-8}
scenario: s1, s2 ~~|
layers: (L1-L4) ~~|
flux2d[scenario, layers] = 1 ~~|
fluxatm[scenario] = 2 ~~|
stock1d[scenario] = INTEG(fluxatm[scenario] - flux2d[scenario, L1], 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (compile_err, diags) = compile_diags(mdl);
    // The bug surfaces specifically as MismatchedDimensions on the 1D
    // stock fed by the mis-wired bare 2D flow.
    assert!(
        !diags
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::MismatchedDimensions)),
        "a subscript-pinned higher-rank flow must not produce \
         MismatchedDimensions on the 1D stock. Diagnostics: {diags:#?}"
    );
    assert!(
        !compile_err,
        "stock1d with a pinned-slice flow must compile (synthetic \
         net-flow preserves the 1D `flux2d[scenario, L1]` slice). \
         Diagnostics: {diags:#?}"
    );
    // It simulates: stock1d[s] = INTEG(fluxatm(2) - flux2d[s,L1](1)) per
    // scenario element, init 0 -> [0, 1] over the 2 steps.
    let r = run_inline_mdl(mdl);
    assert_eq!(r.step_count, 2);
    assert_eq!(element_series(&r, "stock1d[s1]"), vec![0.0, 1.0]);
    assert_eq!(element_series(&r, "stock1d[s2]"), vec![0.0, 1.0]);
}

/// Issue #559 (end-to-end; e.g. C-LEARN's `c_in_deep_ocean_net_flow` /
/// `heat_in_deep_ocean_net_flow`). A 2-D stock over a shift-mapped
/// subrange whose differing per-equation flow lists force a synthesized
/// `<stock>_net_flow`. `build_synthetic_flow_equation` cloned the RAW
/// subrange-sliced rate (`dflux[scenario, upper] - dflux[scenario, lower]`)
/// into every scalar element key instead of resolving it per element, so
/// the dimension checker reported `MismatchedDimensions` on
/// `stock2d_net_flow`.
///
/// After the per-element resolution fix, that `MismatchedDimensions` is
/// gone (the parser-level shape is correct).
///
/// This test asserts ONLY the parser-level symptom removal (no
/// `MismatchedDimensions` on the synthesized net-flow), not simulation
/// values. The C-LEARN deep ocean is a genuine subscript-shift recurrence
/// (`dflux` depends on the stock), resolved by element-level cycle
/// resolution (#559); its values are checked against Vensim's by
/// `simulates_clearn`. This minimal repro's `dflux` is constant, so it has
/// no such cycle.
#[test]
fn simulates_synthetic_net_flow_shape() {
    use simlin_base::common::ErrorCode;
    let mdl = "\
{UTF-8}
scenario: s1, s2 ~~|
layers: (L1-L4) ~~|
upper: (L1-L3) -> lower ~~|
lower: (L2-L4) -> upper ~~|
bottom: L4 ~~|
dflux[scenario, L1] = 5 ~~|
dflux[scenario, lower] = 6 ~~|
stock2d[scenario, upper] = INTEG(dflux[scenario, upper] - dflux[scenario, lower], 0) ~~|
stock2d[scenario, bottom] = INTEG(dflux[scenario, bottom], 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (_compile_err, diags) = compile_diags(mdl);
    // The bug surfaces as MismatchedDimensions on the synthesized
    // `_net_flow` (raw subrange-sliced rate cloned into scalar element
    // keys). After the fix that specific symptom is gone.
    let mismatched: Vec<_> = diags
        .iter()
        .filter(|d| diag_code(d) == Some(ErrorCode::MismatchedDimensions))
        .collect();
    assert!(
        mismatched.is_empty(),
        "the synthesized net-flow must be resolved per element so no \
         MismatchedDimensions remains (parser-level shape fix). Found: \
         {mismatched:#?}"
    );
}

/// Issue #908 (end-to-end): a stock defined PIECEWISE over subranges of a
/// parent dimension whose synthesized `<stock>_net_flow` kept the FIRST
/// arm's subrange dims while carrying `Arrayed` entries for every arm.
/// On the 2-D beer-game shape the extra entries were silently dropped by
/// the compiler (surfaced by the #905 UnknownElementSubscript warning), so
/// those elements integrated an implicit 0 net flow -- plausible-looking
/// but wrong results; on this minimal 1-D fixture the same too-narrow dims
/// instead hard-fail compile with MismatchedDimensions, which the compile
/// assert below catches first. The subrange name deliberately
/// contains a space (`Lower Levels`): the dims promotion compared/resolved
/// FORMATTED names (`Lower_Levels`) against canonical-keyed tables, so it
/// only misfired for non-trivially-named subranges (why the all-lowercase
/// #559 fixtures never caught it).
#[test]
fn simulates_piecewise_subrange_stock_net_flow() {
    use simlin_base::common::ErrorCode;
    let mdl = "\
{UTF-8}
Level: Retailer, Wholesaler, Factory ~~|
Lower Levels: Retailer, Wholesaler ~~|
stk[Lower Levels] = INTEG(10, 1) ~~|
stk[Factory] = INTEG(20, 2) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let (compile_err, diags) = compile_diags(mdl);
    assert!(!compile_err, "must compile; diagnostics: {diags:#?}");
    let unknown: Vec<_> = diags
        .iter()
        .filter(|d| diag_code(d) == Some(ErrorCode::UnknownElementSubscript))
        .collect();
    assert!(
        unknown.is_empty(),
        "the net-flow dims must cover every arm's entries -- no entry may \
         be dropped as an unknown element. Found: {unknown:#?}"
    );

    // Euler, dt=1: stk[lower levels] = 1 + t*10; stk[Factory] = 2 + t*20.
    // Pre-fix the Factory net-flow entry is silently dropped (implicit 0),
    // so stk[Factory] stays at its initial 2.
    let r = run_inline_mdl(mdl);
    assert_eq!(r.step_count, 3);
    assert_eq!(element_series(&r, "stk[retailer]"), vec![1.0, 11.0, 21.0]);
    assert_eq!(element_series(&r, "stk[wholesaler]"), vec![1.0, 11.0, 21.0]);
    assert_eq!(element_series(&r, "stk[factory]"), vec![2.0, 22.0, 42.0]);
}

/// Issue #908 corpus verification: the beer-game model that exposed the
/// piecewise-subrange net-flow bug (`Supply Line[Games,Lower Levels]` +
/// `Supply Line[Games,Factory]` with `Lower Levels` a subrange of `Level`)
/// must import with ZERO UnknownElementSubscript warnings -- every
/// synthesized net-flow entry names a declared element combination.
#[test]
fn beer_game_import_has_no_unknown_element_subscripts() {
    use simlin_base::common::ErrorCode;
    let mdl = std::fs::read_to_string("../../test/metasd/beer-game/RealBeer4-Sterman13.mdl")
        .expect("beer-game model must be readable");
    let (_compile_err, diags) = compile_diags(&mdl);
    let unknown: Vec<_> = diags
        .iter()
        .filter(|d| diag_code(d) == Some(ErrorCode::UnknownElementSubscript))
        .collect();
    assert!(
        unknown.is_empty(),
        "beer-game import must not drop any arrayed-equation entries \
         (`GameN,Factory` of a net flow, say). Found: \
         {unknown:#?}"
    );
}

// -- External data model tests (MDL path with FilesystemDataProvider) --

// `test/sdeverywhere/models/directdata/directdata.mdl` is deliberately not
// covered: it needs Excel data support (the `ext_data` feature), which no test
// target enables.

#[test]
fn simulates_directconst_mdl() {
    simulate_mdl_path_with_data("../../test/sdeverywhere/models/directconst/directconst.mdl");
}

#[test]
fn simulates_directlookups_mdl() {
    simulate_mdl_path_with_data("../../test/sdeverywhere/models/directlookups/directlookups.mdl");
}

#[test]
fn simulates_directsubs_mdl() {
    simulate_mdl_path_with_data("../../test/sdeverywhere/models/directsubs/directsubs.mdl");
}

/// End-to-end test: scalar GET DIRECT DATA from CSV, parsed through MDL
/// pipeline with FilesystemDataProvider.
#[test]
fn simulates_get_direct_data_scalar_csv() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();

    // Write a simple CSV data file
    let csv_path = dir.path().join("scalar_data.csv");
    let mut f = std::fs::File::create(&csv_path).unwrap();
    write!(f, "Year,Value\n2000,100\n2010,200\n2020,300\n").unwrap();

    let mdl = "\
{UTF-8}
x := GET DIRECT DATA('scalar_data.csv', ',', 'A', 'B2') ~~|
y = x * 2 ~~|
INITIAL TIME = 2000 ~~|
FINAL TIME = 2020 ~~|
TIME STEP = 10 ~~|
SAVEPER = TIME STEP ~~|
";
    let provider = FilesystemDataProvider::new(dir.path());
    let datamodel_project = open_vensim_with_data(mdl, Some(&provider))
        .unwrap_or_else(|e| panic!("failed to parse: {e}"));

    let results = simulated(&datamodel_project);

    let get = |name: &str| -> Vec<f64> {
        let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
        let off = results.offsets[&ident];
        results.iter().map(|row| row[off]).collect()
    };

    let x_vals = get("x");
    assert_eq!(x_vals.len(), 3);
    assert!(
        (x_vals[0] - 100.0).abs() < 1e-6,
        "x at t=2000 should be 100"
    );
    assert!(
        (x_vals[1] - 200.0).abs() < 1e-6,
        "x at t=2010 should be 200"
    );
    assert!(
        (x_vals[2] - 300.0).abs() < 1e-6,
        "x at t=2020 should be 300"
    );

    let y_vals = get("y");
    assert!(
        (y_vals[0] - 200.0).abs() < 1e-6,
        "y at t=2000 should be 200"
    );
    assert!(
        (y_vals[2] - 600.0).abs() < 1e-6,
        "y at t=2020 should be 600"
    );
}

/// End-to-end test: scalar GET DIRECT CONSTANTS from CSV.
#[test]
fn simulates_get_direct_constants_scalar_csv() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();

    let csv_path = dir.path().join("const_data.csv");
    let mut f = std::fs::File::create(&csv_path).unwrap();
    write!(f, "label,\n,42\n").unwrap();

    let mdl = "\
{UTF-8}
a = GET DIRECT CONSTANTS('const_data.csv', ',', 'B2') ~~|
b = a + 8 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 1 ~~|
TIME STEP = 1 ~~|
SAVEPER = TIME STEP ~~|
";
    let provider = FilesystemDataProvider::new(dir.path());
    let datamodel_project = open_vensim_with_data(mdl, Some(&provider))
        .unwrap_or_else(|e| panic!("failed to parse: {e}"));

    let results = simulated(&datamodel_project);

    let get = |name: &str| -> f64 {
        let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
        let off = results.offsets[&ident];
        results.iter().next().unwrap()[off]
    };

    assert!((get("a") - 42.0).abs() < 1e-6, "a should be 42");
    assert!((get("b") - 50.0).abs() < 1e-6, "b should be 50");
}

/// End-to-end test: scalar GET DIRECT LOOKUPS from CSV.
#[test]
fn simulates_get_direct_lookups_scalar_csv() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();

    // CSV with time in column 1 and values in column 2:
    // row 1: header
    // row 2+: data pairs (x, y)
    let csv_path = dir.path().join("lookup_data.csv");
    let mut f = std::fs::File::create(&csv_path).unwrap();
    write!(f, "time,value\n0,10\n5,20\n10,30\n").unwrap();

    let mdl = "\
{UTF-8}
x := GET DIRECT LOOKUPS('lookup_data.csv', ',', 'A', 'B2') ~~|
y = x * 2 ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 10 ~~|
TIME STEP = 5 ~~|
SAVEPER = TIME STEP ~~|
";
    let provider = FilesystemDataProvider::new(dir.path());
    let datamodel_project = open_vensim_with_data(mdl, Some(&provider))
        .unwrap_or_else(|e| panic!("failed to parse: {e}"));

    let results = simulated(&datamodel_project);

    let get = |name: &str, step: usize| -> f64 {
        let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
        let off = results.offsets[&ident];
        results.iter().nth(step).unwrap()[off]
    };

    // At time 0: x=10, y=20
    assert!((get("x", 0) - 10.0).abs() < 1e-6, "x at t=0 should be 10");
    assert!((get("y", 0) - 20.0).abs() < 1e-6, "y at t=0 should be 20");
    // At time 5: x=20, y=40
    assert!((get("x", 1) - 20.0).abs() < 1e-6, "x at t=5 should be 20");
    assert!((get("y", 1) - 40.0).abs() < 1e-6, "y at t=5 should be 40");
    // At time 10: x=30, y=60
    assert!((get("x", 2) - 30.0).abs() < 1e-6, "x at t=10 should be 30");
    assert!((get("y", 2) - 60.0).abs() < 1e-6, "y at t=10 should be 60");
}

/// A model that is imported is stored and read again before it is run in the app.
#[test]
fn mark2_mdl_runs_as_it_did_once_it_was_stored() {
    use buffa::Message;

    let contents =
        std::fs::read_to_string("../../test/bobby/vdf/econ/mark2.mdl").expect("read mark2.mdl");
    let project = open_vensim(&contents).expect("parse mark2.mdl");
    let stored = serialize(&project)
        .expect("serialize to protobuf")
        .encode_to_vec();
    let stored = project_io::Project::decode_from_slice(&stored).expect("decode protobuf");
    ensure_results(
        &simulated(&project),
        &simulated(&deserialize(stored).unwrap()),
    );
}

// ===========================================================================
// Single-output macro simulation fixtures and edge cases
//
// Group 1 wires the six bundled `.mdl` macro fixtures into dedicated tests,
// each held to the fixture's `output.tab`.
//
// Group 2 covers the single-output behaviors that have no bundled fixture,
// using a trivial inline `.mdl` string with hand-computed expected values.
// A one-argument MDL call `NAME(arg)` is a table lookup only when the model
// declares a variable `NAME`; otherwise it is a call of the macro or builtin
// of that name (GH #553, `simulates_one_parameter_macro_calls`).
// ===========================================================================

/// Read a scalar variable's value at simulation step `step` (0-based) from a
/// `Results`. Panics with a clear message if the variable is absent.
fn macro_test_value_at(results: &Results, name: &str, step: usize) -> f64 {
    let ident = simlin_base::common::Ident::<simlin_base::common::Canonical>::new(name);
    let off = *results.offsets.get(&ident).unwrap_or_else(|| {
        panic!(
            "variable {name:?} not in results; present: {:?}",
            results.offsets.keys().collect::<Vec<_>>()
        )
    });
    results.iter().nth(step).unwrap_or_else(|| {
        panic!(
            "no step {step} in results (step_count={})",
            results.step_count
        )
    })[off]
}

/// What an inline Vensim `.mdl` string runs to.
fn run_inline_mdl(mdl: &str) -> Results {
    let datamodel_project =
        open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse inline macro mdl: {e}"));
    simulated(&datamodel_project)
}

// --- Group 1: the six bundled `.mdl` fixtures ------------------------------

/// A stockless single-output macro
/// (`EXPRESSION MACRO(input, parameter) = input * parameter`) simulates and
/// matches `output.tab` (`macro output = 5 * 1.1 = 5.5`).
#[test]
fn simulates_macro_expression_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_expression/test_macro_expression.mdl");
}

/// A stock-bearing macro
/// (`EXPRESSION MACRO = INTEG(input, parameter)`) simulates with correct
/// per-invocation integration across the 11-step `output.tab`
/// (init 1.1, +5/step: 1.1, 6.1, 11.1, ... 51.1).
#[test]
fn simulates_macro_stock_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_stock/test_macro_stock.mdl");
}

/// A multi-equation macro body with a macro-local helper
/// (`EXPRESSION MACRO = input * intermediate`, `intermediate = parameter * 3`)
/// simulates correctly (`5 * (1.1 * 3) = 16.5`). Additionally asserts the
/// `intermediate` helper does not leak into the `main` model's namespace.
#[test]
fn simulates_macro_multi_expression_mdl() {
    let path =
        "../../test/test-models/tests/macro_multi_expression/test_macro_multi_expression.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // The `intermediate` helper is a macro-body aux; it must live inside the
    // macro model, never in `main`. `ensure_results` only checks expected
    // columns, so we assert namespace isolation explicitly here.
    let main = datamodel_project
        .get_model("main")
        .expect("project must contain a \"main\" model");
    assert!(
        main.get_variable("intermediate").is_none(),
        "the macro-local `intermediate` helper must not leak into `main`; \
         main variables: {:?}",
        main.variables
            .iter()
            .map(|v| v.get_ident().to_string())
            .collect::<Vec<_>>()
    );

    let results = simulated(&datamodel_project);

    let expected = load_expected_results_for_mdl(path)
        .unwrap_or_else(|| panic!("no reference data found for {path}"));
    ensure_results(&expected, &results);
}

/// A macro that calls another macro
/// (`EXPRESSION MACRO = SECOND MACRO(input, parameter)`,
/// `SECOND MACRO = input / parameter`) expands recursively and simulates
/// (`5 / 1.1 = 4.54545`).
#[test]
fn simulates_macro_cross_reference_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_cross_reference/test_macro_cross_reference.mdl",
    );
}

/// Two independent macros in one model: `macro output` uses
/// `EXPRESSION MACRO` (`5 * 1.1 = 5.5`) and `second macro output` uses
/// `SECOND MACRO` (`5 / 1.1 = 4.54545`).
#[test]
fn simulates_macro_multi_macros_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_multi_macros/test_macro_multi_macros.mdl",
    );
}

/// A macro defined *after* its first use
/// (`macro output = EXPRESSION MACRO(...)` precedes the `:MACRO:` block)
/// still resolves and simulates (`5 * 1.1 = 5.5`).
#[test]
fn simulates_macro_trailing_definition_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_trailing_definition/test_macro_trailing_definition.mdl",
    );
}

// --- Focused C-LEARN-macro isolation fixtures ----------------
//
// Each of C-LEARN's three *invoked* macros (`SAMPLE UNTIL`, `SSHAPE`,
// `RAMP FROM TO`) is exercised by a small focused `.mdl` whose `:MACRO:`
// block is copied VERBATIM from `C-LEARN v77 for Vensim.mdl` and invoked
// with known constant inputs. The expected `output.tab` is hand-computed by
// applying the macro body formula to those inputs (worked out in each
// fixture's README.md, grounded in the engine's `STEP`/`RAMP`/`INTEG`
// semantics). C-LEARN's uninvoked `INIT` macro needs no focused model --
// `corpus_clearn_macros_import` covers a macro that is defined and never invoked.
//
// No Vensim DSS reference `.vdf` is checked in for these focused fixtures
// (authoring one is a documented prerequisite/setup task per the design's
// "Test prerequisites" note, not implementation work); the formula-derived
// `output.tab` is the gate. `simulate_mdl_path` prefers `output.tab`/`.dat`
// already -- if a `.vdf` is later added, a `.vdf`-aware path would prefer it.

/// C-LEARN's `SAMPLE UNTIL` macro (a stock that tracks
/// `input` until `lastTime`, then FREEZES) computes its defined behavior
/// on a *time-varying* input: `SAMPLE UNTIL(4, 5+RAMP(1,0,10), 99)` =
/// `[99, 5, 6, 7, 8, 8, 8, 8, 8]` over t = 0..8 -- it tracks the rising
/// input through t=3, then holds the sampled 8 (distinct from both the
/// init 99 and every later input 9..13, so the freeze is discriminating;
/// see the fixture README for the full derivation).
#[test]
fn simulates_macro_clearn_sample_until_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_clearn_sample_until/test_macro_clearn_sample_until.mdl",
    );
}

/// C-LEARN's `SSHAPE` macro (an S-curve with a macro-local
/// `input = MIN(1, MAX(0, xin))` clamp) computes its defined behavior on
/// both `IF THEN ELSE` branches: `SSHAPE(0.8, 2) = 0.92` (upper),
/// `SSHAPE(0.3, 2) = 0.18` (lower).
#[test]
fn simulates_macro_clearn_sshape_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_clearn_sshape/test_macro_clearn_sshape.mdl",
    );
}

/// C-LEARN's `RAMP FROM TO` macro (a 7-body-variable
/// from/to ramp) computes its defined behavior on the linear branch:
/// `RAMP FROM TO(2, 10, 1, 5, 1)` = `[2, 2, 4, 6, 8, 10, 10]` over
/// t = 0..6 (a clamped linear ramp from 2 to 10).
#[test]
fn simulates_macro_clearn_ramp_from_to_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_clearn_ramp_from_to/test_macro_clearn_ramp_from_to.mdl",
    );
}

/// A macro-marked model's definition, reduced to the parts that must survive
/// a cross-format conversion: its name, its `MacroSpec`, and its body
/// variables as `(ident, equation)` pairs sorted by ident (so the comparison
/// is order-independent).
#[derive(Debug, Clone, PartialEq)]
struct MacroDef {
    name: String,
    spec: simlin_base::datamodel::MacroSpec,
    body: Vec<(String, Option<simlin_base::datamodel::Equation>)>,
}

/// Collect every macro-marked model in `project` as a `MacroDef`, sorted by
/// macro name.
fn collect_macro_defs(project: &simlin_base::datamodel::Project) -> Vec<MacroDef> {
    let mut defs: Vec<MacroDef> = project
        .models
        .iter()
        .filter_map(|m| {
            m.macro_spec.as_ref().map(|spec| {
                let mut body: Vec<(String, Option<simlin_base::datamodel::Equation>)> = m
                    .variables
                    .iter()
                    .map(|v| (v.get_ident().to_string(), v.get_equation().cloned()))
                    .collect();
                body.sort_by(|a, b| a.0.cmp(&b.0));
                MacroDef {
                    name: m.name.clone(),
                    spec: spec.clone(),
                    body,
                }
            })
        })
        .collect();
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    defs
}

/// A single-output macro survives a cross-format conversion
/// `.mdl` -> datamodel -> `.xmile` -> datamodel. We `open_vensim` a
/// single-output macro `.mdl` fixture, convert the resulting
/// `datamodel::Project` to XMILE via `to_xmile`, re-import it via
/// `open_xmile`, and assert the macro definition (the macro-marked `Model` +
/// its `MacroSpec`) and the invocation are preserved -- the
/// cross-format-round-tripped project's macro models and invocation equations
/// match those of the directly-imported `.mdl` project.
#[test]
fn macro_cross_format_mdl_to_xmile_to_datamodel_preserves_macro() {
    let path = "../../test/test-models/tests/macro_expression/test_macro_expression.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));

    // .mdl -> datamodel (the reference shape).
    let from_mdl = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // datamodel -> .xmile -> datamodel (the cross-format round-trip).
    let xmile_str =
        simlin_formats::to_xmile(&from_mdl).unwrap_or_else(|e| panic!("to_xmile failed: {e}"));
    let cross_rt = {
        let mut reader = BufReader::new(xmile_str.as_bytes());
        simlin_formats::open_xmile(&mut reader)
            .unwrap_or_else(|e| panic!("open_xmile of the converted XMILE failed: {e}"))
    };

    let mdl_defs = collect_macro_defs(&from_mdl);
    let rt_defs = collect_macro_defs(&cross_rt);

    // There IS a macro definition, and it is preserved exactly across the
    // cross-format conversion (name, MacroSpec, and body equations).
    assert!(
        !mdl_defs.is_empty(),
        "the .mdl fixture must import at least one macro-marked model"
    );
    assert_eq!(
        mdl_defs, rt_defs,
        "the macro definition (macro-marked Model + MacroSpec + body) must \
         survive the .mdl -> .xmile -> datamodel cross-format conversion"
    );

    // The invocation is preserved: the `main` model's invocation aux reads
    // the same macro call equation before and after the cross-format trip.
    let invocation_eqn = |p: &simlin_base::datamodel::Project| -> String {
        let main = p.get_model("main").expect("project has a `main` model");
        let v = main
            .get_variable("macro output")
            .expect("`main` has the `macro output` invocation variable");
        match v.get_equation() {
            Some(simlin_base::datamodel::Equation::Scalar(s)) => s.clone(),
            other => panic!("expected a scalar invocation equation, got {other:?}"),
        }
    };
    let mdl_inv = invocation_eqn(&from_mdl);
    let rt_inv = invocation_eqn(&cross_rt);
    assert_eq!(
        mdl_inv, rt_inv,
        "the macro invocation equation must survive the cross-format \
         conversion (mdl: {mdl_inv:?}, round-tripped: {rt_inv:?})"
    );
    // And it really is an invocation of the imported macro.
    let macro_name = &mdl_defs[0].name;
    assert!(
        mdl_inv.to_lowercase().contains(macro_name.as_str()),
        "the invocation {mdl_inv:?} must call the macro {macro_name:?}"
    );
}

// --- Group 2: focused tests for behaviors with no bundled fixture ----------

/// The same stock-bearing macro invoked at two call sites with
/// different arguments produces independent per-invocation state -- the two
/// invocations do not share a stock.
///
/// Macro `M(rate, init) = INTEG(rate, init)`.
///   x = M(1, 0):  Euler dt=1, x[k] = init + rate*k = 0 + 1*k = k
///   y = M(2, 10): y[k] = 10 + 2*k
/// (Vensim INTEG: value at step k (t=k) is init + rate*k -- same shape the
/// `macro_stock` fixture confirms: init 1.1, rate 5 -> 1.1, 6.1, ...).
/// With INITIAL TIME=0, FINAL TIME=4, TIME STEP=1: 5 steps, t=0..4.
///   x = [0, 1, 2, 3, 4]   y = [10, 12, 14, 16, 18]
#[test]
fn simulates_macro_independent_invocation_state() {
    let mdl = "\
{UTF-8}
:MACRO: M(rate, init)
M = INTEG(rate, init)
	~	stock
	~	per-invocation independent state
	|
:END OF MACRO:
x= M(1, 0) ~~|
y= M(2, 10) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    let expected_x = [0.0, 1.0, 2.0, 3.0, 4.0];
    let expected_y = [10.0, 12.0, 14.0, 16.0, 18.0];
    for step in 0..5 {
        let x = macro_test_value_at(&results, "x", step);
        let y = macro_test_value_at(&results, "y", step);
        assert!(
            (x - expected_x[step]).abs() < 1e-9,
            "step {step}: x = {x}, expected {} (M(1,0), independent stock)",
            expected_x[step]
        );
        assert!(
            (y - expected_y[step]).abs() < 1e-9,
            "step {step}: y = {y}, expected {} (M(2,10), independent stock)",
            expected_y[step]
        );
    }
}

/// A scalar `INITIAL` capture routed through a trivial
/// passthrough macro (`:MACRO: INIT(x) = INITIAL(x)`) holds its value constant
/// across every saved step.
///
/// The MDL importer renames Vensim `INITIAL` -> `INIT`, so `captured =
/// INIT(growing)` -- written against the `INIT` macro -- and the macro body
/// `INIT = INITIAL(x)` (stored as `init = init(x)`) collide. `INITIAL(growing)`
/// where `growing = Time` captures `INITIAL TIME` at t0, so `captured` MUST be
/// the constant `INITIAL TIME` (here 2) at every saved step.
///
/// Control window: INITIAL TIME=2, FINAL TIME=6, TIME STEP=1, SAVEPER=1 => 5
/// saved steps (t=2,3,4,5,6). `growing` rises 2,3,4,5,6 while `captured` stays
/// pinned at 2, and does not drift with `growing`.
#[test]
fn simulates_passthrough_init_macro_scalar_capture_is_constant() {
    // The importer renames Vensim INITIAL to INIT, so BOTH the macro body
    // (`INIT = INITIAL(x)` -> `init = init(x)`) AND the caller's
    // `captured = INITIAL(growing)` (-> `init(growing)`) collide with the
    // like-named renamed builtin -- the #591-c1 shape. The caller writes the
    // genuine Vensim builtin `INITIAL(...)` (which the importer recognizes
    // and renames), NOT the post-rename `INIT(...)`, so the call reaches
    // macro resolution through the rename, as C-LEARN's does.
    let mdl = "\
{UTF-8}
:MACRO: INIT(x)
INIT = INITIAL(x)
	~	passthrough macro
	~	collides with renamed builtin
	|
:END OF MACRO:
growing = Time ~~|
captured = INITIAL(growing) ~~|
INITIAL TIME = 2 ~~|
FINAL TIME = 6 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);

    // INITIAL TIME = 2; growing = Time; captured = INITIAL(growing) frozen at t0.
    let expected_growing = [2.0, 3.0, 4.0, 5.0, 6.0];
    let captured = element_series(&results, "captured");
    assert_eq!(
        captured.len(),
        expected_growing.len(),
        "expected 5 saved steps (t=2..6), got {}",
        captured.len()
    );
    for (step, &g) in expected_growing.iter().enumerate() {
        let grew = macro_test_value_at(&results, "growing", step);
        assert!(
            (grew - g).abs() < 1e-9,
            "sanity: growing must equal Time ({g}) at step {step}, got {grew}"
        );
        // The capture is INITIAL(growing) = INITIAL TIME = 2 at EVERY step.
        assert!(
            (captured[step] - 2.0).abs() < 1e-9,
            "captured = INIT(growing) must be held constant at INITIAL TIME (2) \
             for every saved step; at step {step} (Time={g}) got {}",
            captured[step]
        );
    }
}

/// A macro invoked with an expression-valued argument
/// (`y = M(a + b, t)`) -- the argument is evaluated in the caller's context.
///
/// Macro `M(in, p) = in * p`. Constants a=3, b=4, t=5.
///   y = (a + b) * t = (3 + 4) * 5 = 35   (constant across all steps)
#[test]
fn simulates_macro_expression_valued_argument() {
    let mdl = "\
{UTF-8}
:MACRO: M(in, p)
M = in * p
	~	product
	~	expression-valued argument
	|
:END OF MACRO:
a= 3 ~~|
b= 4 ~~|
t= 5 ~~|
y= M(a + b, t) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 3 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    // (3 + 4) * 5 = 35
    for step in 0..results.step_count {
        let y = macro_test_value_at(&results, "y", step);
        assert!(
            (y - 35.0).abs() < 1e-9,
            "step {step}: y = {y}, expected 35 = (a+b)*t evaluated in caller context"
        );
    }
}

/// A macro body referencing global time via the `$` escape
/// (`Time$`) simulates with the global time values.
///
/// Macro `M(base, offset) = base + offset + Time$`.
///   y = M(10, 0) = 10 + 0 + Time = 10 + Time
/// With INITIAL TIME=0, FINAL TIME=4, TIME STEP=1: y[k] = 10 + k.
#[test]
fn simulates_macro_time_escape() {
    // The units slot (the first `~`) is parsed as a unit expression, so it
    // must not contain a hyphen (`-` is a unit operator); use a plain token.
    let mdl = "\
{UTF-8}
:MACRO: M(base, offset)
M = base + offset + Time$
	~	dmnl
	~	time access from a macro body via the time form of the dollar escape
	|
:END OF MACRO:
y= M(10, 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    // y = 10 + 0 + Time
    for step in 0..results.step_count {
        let time = macro_test_value_at(&results, "time", step);
        let y = macro_test_value_at(&results, "y", step);
        assert!(
            (y - (10.0 + time)).abs() < 1e-9,
            "step {step}: y = {y}, expected {} = 10 + Time({time})",
            10.0 + time
        );
    }
}

/// A macro's parameter that is named like one of the run's clock names is what the call
/// gives, and the name with a `$` is the run's own: as in the `PINK NOISE` of
/// test/metasd/beer-game/RealBeer4-Sterman13.mdl, whose fourth is `time step`. It is so
/// after a save in either format too.
#[test]
fn a_macros_parameter_named_like_the_clocks_is_its_own() {
    let clocks = [
        ("time step", 0.5),
        ("initial time", 2.0),
        ("final time", 4.0),
        ("saveper", 0.5),
        ("time", 3.5),
        ("dt", 0.5),
    ];
    for (name, at_the_end) in clocks {
        let written = name.to_uppercase();
        // The model's `saveper` cannot be said beside a macro's own.
        let of_model = if name == "saveper" {
            "0".to_string()
        } else {
            format!("{written}$")
        };
        let of_run = match name {
            "dt" => "TIME STEP",
            _ => &written,
        };
        let mdl = format!(
            "{{UTF-8}}
:MACRO: M(x, {name})
M = x + {name} * 100 + twice {name} + {of_model} ~~|
twice {name} = {written} * 2 ~~|
:END OF MACRO:
y = M(1, 7) ~~|
z = {of_run} ~~|
INITIAL TIME = 2 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 0.5 ~~|
TIME STEP = 0.5 ~~|
"
        );
        let project = open_vensim(&mdl).unwrap_or_else(|e| panic!("{name}: {e}"));
        let as_xmile = simlin_formats::to_xmile(&project).unwrap();
        let as_xmile = simlin_formats::open_xmile(&mut as_xmile.as_bytes()).unwrap();
        let as_mdl = simlin_formats::to_mdl(&project).unwrap();
        let as_mdl = open_vensim(&as_mdl).unwrap_or_else(|e| panic!("{name}: {e}\n{as_mdl}"));
        for (how, project) in [("read", project), ("XMILE", as_xmile), ("MDL", as_mdl)] {
            let results = simulated(&project);
            // The step before the last: the clock's `time` is 3.5 there.
            let step = results.step_count - 2;
            let own = 1.0 + 700.0 + 14.0;
            let of_model = if name == "saveper" { 0.0 } else { at_the_end };
            let y = macro_test_value_at(&results, "y", step);
            assert!((y - own - of_model).abs() < 1e-9, "{name}, {how}: y is {y}");
            let z = macro_test_value_at(&results, "z", step);
            assert!((z - at_the_end).abs() < 1e-9, "{name}, {how}: z is {z}");
        }
    }
}

/// An equation reads how long it is between saved rows as `SAVEPER`: Vensim's simulation
/// control parameters "are model variables"
/// (vensim.com/documentation/ref_sim_control_params.html). It is so in a macro too, and
/// after a save in either format; and it is what the project's save step is, whatever a
/// file said. The numbers are worked out by hand: no run of Vensim's under test/ has one.
#[test]
fn an_equation_reads_the_save_step() {
    let mdl = |save: &str, more: &str| {
        format!(
            "{{UTF-8}}
:MACRO: M(a)
M = a + SAVEPER$ * 100 ~~|
:END OF MACRO:
:MACRO: OWN(a, saveper)
OWN = a + saveper ~~|
:END OF MACRO:
x = SAVEPER * 10 ~~|
s = INTEG(Saveper, 0) ~~|
of a macro = M(1) ~~|
own = OWN(1, 7) ~~|
{more}INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = {save} ~~|
TIME STEP = 0.25 ~~|
"
        )
    };
    let hold = |project: &simlin_base::datamodel::Project, save: f64, how: &str| {
        let results = simulated(project);
        assert_eq!(results.step_count, (2.0 / save) as usize + 1, "{how}");
        for row in 0..results.step_count {
            let time = row as f64 * save;
            for (name, want) in [
                ("x", save * 10.0),
                ("s", save * time),
                ("of_a_macro", 1.0 + save * 100.0),
                ("own", 8.0),
            ] {
                let is = macro_test_value_at(&results, name, row);
                assert!(
                    (is - want).abs() < 1e-9,
                    "{how}, {save}: {name} is {is} at {time}"
                );
            }
        }
    };
    for (save, value, written) in [
        ("0.5", 0.5, "0.5 * 10"),
        ("TIME STEP", 0.25, "DT * 10"),
        ("0.25", 0.25, "DT * 10"),
    ] {
        let project = open_vensim(&mdl(save, "")).unwrap();
        hold(&project, value, "read");

        let as_mdl = simlin_formats::to_mdl(&project).unwrap();
        for text in [
            "SAVEPER * 10",
            "s net flow = SAVEPER",
            "SAVEPER$ * 100",
            "a + saveper",
        ] {
            assert!(as_mdl.contains(text), "no {text} in\n{as_mdl}");
        }
        hold(&open_vensim(&as_mdl).unwrap(), value, "saved as Vensim");

        // A save as XMILE no longer follows the save step, which a person is told.
        let respelled = |format| {
            let changes = simlin_save_check::check_save(&project, format).unwrap();
            let changed = changes.into_iter().filter_map(|change| change.variable);
            changed.collect::<Vec<_>>()
        };
        use simlin_save_check::SaveFormat::{Mdl, Xmile};
        assert_eq!(respelled(Mdl), [""; 0]);
        assert_eq!(respelled(Xmile), ["m", "s_net_flow", "x"]);

        // No other tool has a name for it in XMILE.
        let as_xmile = simlin_formats::to_xmile(&project).unwrap();
        assert!(
            as_xmile.contains(&format!("<eqn>{written}</eqn>")),
            "{as_xmile}"
        );
        assert!(!as_xmile.to_lowercase().contains("saveper *"), "{as_xmile}");
        let as_xmile = simlin_formats::open_xmile(&mut as_xmile.as_bytes()).unwrap();
        hold(&as_xmile, value, "saved as XMILE");

        let mut project = project;
        project.sim_specs.save_step = Some(simlin_base::datamodel::Dt::Dt(1.0));
        hold(&project, 1.0, "given another");
    }

    // In a macro with a `saveper` of its own the model's is refused, and not taken for it.
    let both = mdl("0.5", "").replace("a + saveper", "a + saveper + SAVEPER$");
    let why = simlin_engine::Simulation::compile(&open_vensim(&both).unwrap(), "main");
    let why = why.expect_err("it is refused").to_string();
    assert!(
        why.contains("there is no variable named 'saveper$'"),
        "{why}"
    );
}

/// What a model calls `saveper` itself is that, and an XMILE save leaves it so: a variable,
/// a dimension.
#[test]
fn a_models_own_saveper_is_itself() {
    let file = |of_dimension: bool| {
        let (dimensions, variables) = if of_dimension {
            (
                r#"<dimensions><dim name="saveper" size="2"/></dimensions>"#,
                r#"<aux name="a"><dimensions><dim name="saveper"/></dimensions><eqn>saveper * 2</eqn></aux>
<aux name="y"><eqn>SUM(a[*])</eqn></aux>"#,
            )
        } else {
            (
                "",
                r#"<aux name="saveper"><eqn>3</eqn></aux><aux name="y"><eqn>saveper * 2</eqn></aux>"#,
            )
        };
        format!(
            r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><vendor>t</vendor><product version="1">t</product></header>
<sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>{dimensions}
<model><variables>{variables}</variables></model></xmile>"#
        )
    };
    for of_dimension in [false, true] {
        let text = file(of_dimension);
        let project = simlin_formats::open_xmile(&mut text.as_bytes()).unwrap();
        let saved = simlin_formats::to_xmile(&project).unwrap();
        assert!(saved.contains("<eqn>saveper * 2</eqn>"), "{saved}");
        let again = simlin_formats::open_xmile(&mut saved.as_bytes()).unwrap();
        for project in [project, again] {
            assert_eq!(macro_test_value_at(&simulated(&project), "y", 1), 6.0);
        }
    }
}

/// A macro invocation nested inside a larger expression
/// (`y = c + M(x, t)`) expands and simulates correctly.
///
/// Macro `M(a, b) = a * b`. Constants c=100, x=3, t=5.
///   y = c + M(x, t) = 100 + (3 * 5) = 115   (constant across all steps)
#[test]
fn simulates_macro_nested_invocation() {
    let mdl = "\
{UTF-8}
:MACRO: M(a, b)
M = a * b
	~	product
	~	nested invocation inside a larger expression
	|
:END OF MACRO:
c= 100 ~~|
x= 3 ~~|
t= 5 ~~|
y= c + M(x, t) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 3 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    // 100 + (3 * 5) = 115
    for step in 0..results.step_count {
        let y = macro_test_value_at(&results, "y", step);
        assert!(
            (y - 115.0).abs() < 1e-9,
            "step {step}: y = {y}, expected 115 = c + M(x,t)"
        );
    }
}

/// A macro shadowing the `SSHAPE` builtin is
/// resolved to the macro, not the builtin, even though the model also uses
/// other builtins; this confirms it
/// end-to-end through simulation.
///
/// Macro `SSHAPE(x, p) = x + p` (a real `SSHAPE` builtin exists and is a
/// 3-arg S-curve).
///   y = SSHAPE(3, 4) = 3 + 4 = 7    (macro definition, NOT the builtin)
///   z = ABS(-7) = 7                 (an unrelated builtin still works)
#[test]
fn simulates_macro_shadowing_sshape_builtin() {
    let mdl = "\
{UTF-8}
:MACRO: SSHAPE(x, p)
SSHAPE = x + p
	~	shadowing macro
	~	a project macro shadows the SSHAPE builtin
	|
:END OF MACRO:
y= SSHAPE(3, 4) ~~|
z= ABS(-7) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 2 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    // The macro defines SSHAPE(x, p) = x + p, so y = 3 + 4 = 7.
    // The real SSHAPE builtin is a 3-arg S-shaped curve and would NOT
    // produce 7 for these inputs; getting 7 proves the macro shadowed it.
    // z = ABS(-7) = 7 confirms unrelated builtins still resolve normally.
    for step in 0..results.step_count {
        let y = macro_test_value_at(&results, "y", step);
        let z = macro_test_value_at(&results, "z", step);
        assert!(
            (y - 7.0).abs() < 1e-9,
            "step {step}: y = {y}, expected 7 = macro SSHAPE(3,4)=3+4 (not the builtin)"
        );
        assert!(
            (z - 7.0).abs() < 1e-9,
            "step {step}: z = {z}, expected 7 = ABS(-7) (unrelated builtin)"
        );
    }
}

/// GH #553: a one-argument MDL call `NAME(arg)` is a macro invocation unless
/// the model declares a variable `NAME`, in which case it is a call of that
/// table (`calls_a_table` in `mdl/xmile_compat.rs`). Both arms are in one
/// model, and each one-parameter macro is checked by its value: a stockless
/// one with a time-varying argument and a stock-bearing one.
///
///   doubled     = DOUBLE(Time + 1), DOUBLE(x) = x * 2    -> 2 * (Time + 1)
///   accumulated = ACCUM(2), ACCUM(rate) = INTEG(rate, 0) -> 2 * Time
///   looked up   = tbl(Time), tbl through (0,10) and (4,50) -> 10 + 10 * Time
/// With INITIAL TIME=0, FINAL TIME=4, TIME STEP=1: Time = 0..4.
#[test]
fn simulates_one_parameter_macro_calls() {
    let mdl = "\
{UTF-8}
:MACRO: DOUBLE(x)
DOUBLE = x * 2
	~	dmnl
	~	one-parameter stockless macro
	|
:END OF MACRO:
:MACRO: ACCUM(rate)
ACCUM = INTEG(rate, 0)
	~	dmnl
	~	one-parameter stock-bearing macro
	|
:END OF MACRO:
tbl( [(0,0)-(4,50)],(0,10),(4,50) ) ~~|
doubled = DOUBLE(Time + 1) ~~|
accumulated = ACCUM(2) ~~|
looked up = tbl(Time) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    assert_eq!(results.step_count, 5, "expected 5 saved steps (t=0..4)");
    for step in 0..results.step_count {
        let time = macro_test_value_at(&results, "time", step);
        let checks = [
            ("doubled", 2.0 * (time + 1.0)),
            ("accumulated", 2.0 * time),
            ("looked_up", 10.0 + 10.0 * time),
        ];
        for (name, expected) in checks {
            let actual = macro_test_value_at(&results, name, step);
            assert!(
                (actual - expected).abs() < 1e-9,
                "step {step} (Time={time}): {name} = {actual}, expected {expected}"
            );
        }
    }
}

// ===========================================================================
// Multi-output (`:`-list) macro invocation
//
// A multi-output invocation `total = ADD3(in1, in2, in3 : the min, the max)`
// materializes at MDL import as a Variable::Module plus binding Auxes (the
// LHS reads the primary output; the `:`-list names read the additional
// outputs). The fixture is stockless so every value is constant; its
// `output.tab` lists `total`, `the min`, `the max`, and the downstream
// `spread = the max - the min` (the `:`-list names
// are referenceable by a subsequent equation and carry correct values).
//
//   total  = in1 + in2 + in3    = 7 + 2 + 5         = 14
//   the min = MIN(7, MIN(2, 5)) = 2
//   the max = MAX(7, MAX(2, 5)) = 7
//   spread  = the max - the min = 7 - 2             = 5
// ===========================================================================

/// The bundled multi-output fixture parses,
/// materializes, compiles, simulates, and matches its hand-computed
/// `output.tab` (`total`/`the min`/`the max`/`spread`).
#[test]
fn simulates_macro_multi_output_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_multi_output/test_macro_multi_output.mdl",
    );
}

// ===========================================================================
// Arrayed (apply-to-all) macro invocation: `out[Region] = SCALE(inp[Region],
// factor)` is a call of its own for each element.
// ===========================================================================

/// The bundled arrayed fixture parses, expands per-element,
/// compiles, simulates, and matches its hand-computed `output.tab`
/// (`out[R1]=30`, `out[R2]=60`, `out[R3]=90` = `inp[element] * factor`).
#[test]
fn simulates_macro_arrayed_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_arrayed/test_macro_arrayed.mdl");
}

/// An arrayed invocation of a *stock-bearing* macro gives each
/// dimension element its own persistent stock. Macro
/// `ACCUM(rate, init) = INTEG(rate, init)`, invoked
/// `total[Region] = ACCUM(rate[Region], 0)` with `rate = [1, 3]`.
///
/// Vensim INTEG: value at step k (t = k) is `init + rate*k`. With
/// INITIAL TIME=0, FINAL TIME=4, TIME STEP=1 (5 steps, t=0..4):
///   total[R1] = 0, 1, 2, 3, 4    (its own rate = 1)
///   total[R2] = 0, 3, 6, 9, 12   (its own rate = 3)
/// If the elements shared one stock these series could not differ -- each
/// element integrating its OWN rate proves per-element persistent state.
#[test]
fn simulates_arrayed_macro_per_element_independent_stock() {
    let mdl = "\
{UTF-8}
:MACRO: ACCUM(rate, init)
ACCUM = INTEG(rate, init)
	~	dmnl
	~	per-element independent persistent stock
	|
:END OF MACRO:
Region: R1, R2 ~~|
rate[Region]= 1, 3 ~~|
total[Region]= ACCUM(rate[Region], 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|
";
    let results = run_inline_mdl(mdl);
    let expected_r1 = [0.0, 1.0, 2.0, 3.0, 4.0];
    let expected_r2 = [0.0, 3.0, 6.0, 9.0, 12.0];
    for step in 0..5 {
        let r1 = macro_test_value_at(&results, "total[r1]", step);
        let r2 = macro_test_value_at(&results, "total[r2]", step);
        assert!(
            (r1 - expected_r1[step]).abs() < 1e-9,
            "step {step}: total[r1] = {r1}, expected {} (ACCUM with its own rate=1)",
            expected_r1[step]
        );
        assert!(
            (r2 - expected_r2[step]).abs() < 1e-9,
            "step {step}: total[r2] = {r2}, expected {} (ACCUM with its own rate=3)",
            expected_r2[step]
        );
    }
}

// ===========================================================================
// What macros of large models import as (THEIL, SSTATS, C-LEARN).
// ===========================================================================

/// Pure predicate: is `equation` EXACTLY the `{module_ident}.{output}`
/// binding form a materialized multi-output aux carries?
///
/// Materialization emits `Equation::Scalar(format!("{module_ident}.{output}"))`
/// verbatim, where `output` is a bare macro-output identifier
/// (`spec.primary_output` / `spec.additional_outputs[i]`). The match is
/// therefore exact, not a prefix: split on the FIRST ASCII `.`; the part
/// before it must equal `module_ident` exactly, and the remainder must be a
/// *single bare identifier token* -- non-empty and composed solely of
/// canonical-identifier characters (ASCII alphanumeric or `_`).
///
/// The first-period split plus the identifier-only suffix check together
/// reject anything that is not the verbatim binding text: a hypothetical
/// multi-segment reference like `mod.sub.out` (the suffix `sub.out`
/// contains `.`), an unrelated aux that merely *references* a module output
/// inside a larger expression (`mod.out + 1` -- the suffix `out + 1`
/// contains spaces and `+`), and a different module's output
/// (`other_mod.out` -- the prefix is not `module_ident`). This avoids the
/// prior `starts_with("{mi}.")` over-count while making the predicate as
/// precise as the materialized form it recognizes.
fn is_module_output_binding(equation: &str, module_ident: &str) -> bool {
    let Some((prefix, suffix)) = equation.split_once('.') else {
        return false;
    };
    prefix == module_ident
        && !suffix.is_empty()
        && suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Count a model's `Variable::Module`s whose `model_name` is `macro_model`,
/// plus the binding `Aux`es whose Scalar equation is EXACTLY the
/// `<module>.<output>` binding form (ASCII period -- the datamodel
/// separator). Returns `(module_count, binding_aux_count)`.
fn count_materialized_macro(
    project: &simlin_base::datamodel::Project,
    macro_model: &str,
) -> (usize, usize) {
    use simlin_base::datamodel::{Equation, Variable};
    let main = project.get_model("main").expect("project has a main model");
    let module_idents: Vec<String> = main
        .variables
        .iter()
        .filter_map(|v| match v {
            Variable::Module(m) if m.model_name == macro_model => Some(m.ident.clone()),
            _ => None,
        })
        .collect();
    let binding_auxes = main
        .variables
        .iter()
        .filter(|v| match v {
            Variable::Aux(a) => match &a.equation {
                Equation::Scalar(s) => module_idents
                    .iter()
                    .any(|mi| is_module_output_binding(s, mi)),
                _ => false,
            },
            _ => false,
        })
        .count();
    (module_idents.len(), binding_auxes)
}

/// THEIL. The metasd Theil model's 2-input/13-output
/// `THEIL` multi-output invocation materializes (one `Variable::Module` +
/// 1 primary + 13 additional binding `Aux`es), compiles, and runs to the
/// end. ~40ms total, so this is a regular (non-ignored) test.
#[test]
fn corpus_theil_multi_output_materializes_and_simulates() {
    let path = "../../test/metasd/theil-statistics/Theil_2011.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // THEIL macro imported with the correct 2-input/13-output spec.
    let theil = dm
        .models
        .iter()
        .find(|m| m.name == "theil" && m.macro_spec.is_some())
        .expect("THEIL macro must import as a macro-marked model");
    let spec = theil.macro_spec.as_ref().unwrap();
    assert_eq!(spec.parameters, vec!["historical", "simulated"]);
    assert_eq!(
        spec.additional_outputs.len(),
        13,
        "THEIL has 13 `:`-outputs"
    );

    // The multi-output invocation materialized: one Module + (1 primary +
    // 13 additional) binding auxes = 14.
    let (modules, bindings) = count_materialized_macro(&dm, "theil");
    assert_eq!(modules, 1, "exactly one THEIL module instance");
    assert_eq!(
        bindings, 14,
        "1 primary + 13 additional THEIL binding auxes"
    );

    // It compiles and runs to the end.
    let _ = simulated(&dm);
}

/// The metasd COVID model's two 2-input/10-output `SSTATS` invocations each import
/// as one `Variable::Module` + 1 primary + 10 additional binding `Aux`es. The model
/// does not run without its data, `GET XLS DATA` references that no file here gives,
/// and what is wrong with it is of those `*_data` variables alone.
#[test]
fn corpus_sstats_multi_output_materializes() {
    let path = "../../test/metasd/covid19-us-homer/homer v8/Covid19US v8.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // SSTATS macro imported with the correct 2-input/10-output spec.
    let sstats = dm
        .models
        .iter()
        .find(|m| m.name == "sstats" && m.macro_spec.is_some())
        .expect("SSTATS macro must import as a macro-marked model");
    let spec = sstats.macro_spec.as_ref().unwrap();
    assert_eq!(spec.parameters, vec!["historical", "simulated"]);
    assert_eq!(
        spec.additional_outputs.len(),
        10,
        "SSTATS has 10 `:`-outputs"
    );

    // BOTH SSTATS invocations materialized: 2 Module instances, each with
    // 1 primary + 10 additional binding auxes => 2 modules, 22 bindings.
    let (modules, bindings) = count_materialized_macro(&dm, "sstats");
    assert_eq!(
        modules, 2,
        "both SSTATS invocations must materialize as module instances"
    );
    assert_eq!(
        bindings, 22,
        "2 invocations x (1 primary + 10 additional) SSTATS binding auxes"
    );

    for d in diagnostics(&dm) {
        let of_data = d.variable.as_deref().is_some_and(|v| v.contains("_data"));
        let is_error = d.severity == DiagnosticSeverity::Error;
        assert!(of_data || !is_error, "{d:?}");
    }
}

/// C-LEARN's four macros (`SAMPLE UNTIL`, `SSHAPE`, `RAMP FROM TO` and `INIT`,
/// which nothing calls) import as macro-marked models with the parameters that they
/// are declared with, and nothing is wrong with the model.
///
/// The import renames Vensim's `INITIAL` to `INIT`, so the body of
/// `:MACRO: INIT(x) ... INIT = INITIAL(x)` is `init = init(x)`: a call of the
/// builtin and not of the macro itself (#554).
#[test]
fn corpus_clearn_macros_import() {
    let path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // All four C-LEARN macros import as macro-marked models with the
    // correct MacroSpecs, the uninvoked INIT included.
    let expect: &[(&str, &[&str])] = &[
        ("sample_until", &["lasttime", "input", "initval"]),
        ("sshape", &["xin", "profile"]),
        (
            "ramp_from_to",
            &["xfrom", "xto", "tstart", "tend", "islinear"],
        ),
        ("init", &["x"]),
    ];
    for (name, params) in expect {
        let m = dm
            .models
            .iter()
            .find(|m| m.name == *name && m.macro_spec.is_some())
            .unwrap_or_else(|| {
                panic!(
                    "C-LEARN macro {:?} must import as a macro-marked model; \
                     macro models present: {:?}",
                    name,
                    dm.models
                        .iter()
                        .filter(|m| m.macro_spec.is_some())
                        .map(|m| m.name.clone())
                        .collect::<Vec<_>>()
                )
            });
        let spec = m.macro_spec.as_ref().unwrap();
        assert_eq!(
            spec.parameters,
            params.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            "C-LEARN macro {:?} parameter list",
            name
        );
        assert_eq!(
            spec.primary_output, *name,
            "C-LEARN macro {:?} primary output is its own name",
            name
        );
        // All four C-LEARN macros are single-output.
        assert!(
            spec.additional_outputs.is_empty(),
            "C-LEARN macro {:?} is single-output",
            name
        );
    }

    let is_error = |d: &Diagnostic| d.severity == DiagnosticSeverity::Error;
    let wrong: Vec<Diagnostic> = diagnostics(&dm).into_iter().filter(is_error).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The shape of C-LEARN's `emissions_with_stopped_growth` (#591-c1): an arrayed
/// `SAMPLE IF TRUE(cond, SMOOTH(input, dt), init)` whose SMOOTH `input` has a
/// CURRENT-value (dt-phase) dependency back on the variable itself.
///
/// The desugar is `captured[e] = IF cond THEN smth1·output ELSE PREVIOUS(self,
/// init)`. With the always-true condition the SMOOTH branch is taken every
/// step; smoothing a constant yields that constant, so every element must hold
/// its per-element constant (`base[e]`) at every saved step.
///
/// `captured` reads what the smooth holds, which is of the step before, so the smooth
/// is no part of a circle, and its input is worked out before it takes that in. One
/// taken in too early is 0, and an element that has it decays to 0 from the second
/// step on.
///
/// The `input` is a separate `feedback[cop] = ACTIVE INITIAL(captured*0 + base,
/// base)`, exactly C-LEARN's shape (its `CO2 FF emissions = ACTIVE INITIAL(...,
/// RS CO2 FF(...))`): the dt (active) branch carries the feedback on `captured`
/// that triggers the flows-phase bug, while the init branch's deps are only
/// `base` -- so there is NO init-time algebraic cycle (C-LEARN's emissions has
/// none either, which is why its t0 always matched). `captured*0` keeps the
/// numeric value `base` while preserving the structural dt dependency. `apply`
/// gates the SMOOTH input through an `IF THEN ELSE` so a hoisted per-element
/// `arg0` helper is synthesized (the exact C-LEARN shape, where the mis-ordered
/// node was the `arg0` helper feeding the module). Seven elements (a COP-like
/// dimension) make the order-dependent break observable.
#[test]
fn synthetic_module_feedback_input_ordered_before_module() {
    let mdl = "\
{UTF-8}
cop: e0, e1, e2, e3, e4, e5, e6 ~~|
apply= 2 ~~|
base[cop]= 100,200,300,400,500,600,700 ~~|
feedback[cop]= ACTIVE INITIAL(captured[cop]*0 + base[cop], base[cop]) ~~|
captured[cop]= SAMPLE IF TRUE(Time <= 100, SMOOTH(IF THEN ELSE(apply=1, 0, feedback[cop]), TIME STEP), 0) ~~|
INITIAL TIME = 0 ~~|
FINAL TIME = 4 ~~|
SAVEPER = 1 ~~|
TIME STEP = 1 ~~|

\\\\\\---/// Sketch information - do not modify anything except names
V300  Do not put anything below this section - it will be ignored
*View 1
$192-192-192,0,Times New Roman|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|72,72,100,0
10,1,base,150,165,28,8,8,3,0,0,0,0,0,0
10,2,captured,150,200,28,8,8,3,0,0,0,0,0,0
///---\\\\\\
:L<%^E!@
1:Current.vdf
";
    let results = run_inline_mdl(mdl);
    // Each element must hold its per-element constant base[e] across every
    // saved step (smoothing a constant). A mis-ordered module reads a stale 0
    // input and decays to 0 at t>=1 (correct only at t0).
    let elems = ["e0", "e1", "e2", "e3", "e4", "e5", "e6"];
    let expected = [100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 700.0];
    for (e, want) in elems.iter().zip(expected.iter()) {
        let series = element_series(&results, &format!("captured[{e}]"));
        assert_eq!(
            series.len(),
            results.step_count,
            "captured[{e}] should have one value per saved step"
        );
        for (step, &got) in series.iter().enumerate() {
            assert!(
                (got - want).abs() < 1e-9,
                "captured[{e}] must hold the smoothed constant {want} at EVERY \
                 saved step (the SMOOTH input must be ordered before its module \
                 each flows step); at step {step} got {got}, full series \
                 {series:?}"
            );
        }
    }
}

/// Each occurrence of a repeated active dimension reads its OWN axis:
/// `o[D,D] = square[D,D]`, `o[D,D] = square` and `o[D,D] = square[*,*]` are one
/// reference, and none of them is the diagonal.
///
/// This shape is not in the `test/` corpus: Vensim rejects a repeated-dimension
/// declaration outright ("DimA appears more than once on LHS", measured in
/// Vensim DSS 2026-08-04 on `vensim-probes/repeated_dimension.mdl`), so no
/// MDL-imported model carries it. XMILE v1.0 does exemplify the declaration
/// ("A 2D non-apply-to-all array with dimensions X by X, where X is size 2",
/// verified in `docs/reference/xmile-v1.0.html`) and says nothing about what
/// such a REFERENCE means, so the reading is Simlin's to define and this is
/// where it is defined.
#[test]
fn each_occurrence_of_a_repeated_active_dimension_reads_its_own_axis() {
    let datamodel = simlin_engine::test_common::TestProject::new("repeated_active_dim")
        .with_sim_time(0.0, 1.0, 1.0)
        .indexed_dimension("D", 3)
        .array_with_ranges(
            "square[D,D]",
            vec![
                ("1,1", "11"),
                ("1,2", "12"),
                ("1,3", "13"),
                ("2,1", "21"),
                ("2,2", "22"),
                ("2,3", "23"),
                ("3,1", "31"),
                ("3,2", "32"),
                ("3,3", "33"),
            ],
        )
        // The three spellings of one read.
        .array_aux("o_sub[D,D]", "square[D,D]")
        .array_aux("o_bare[D,D]", "square")
        .array_aux("o_star[D,D]", "square[*,*]")
        // Through a temp: the operand is the whole matrix, and each row of it
        // ascends, so every row's sort order is `[0,1,2]`.
        .array_aux("o_sort[D,D]", "VECTOR SORT ORDER(square[D,D], 1)")
        .build_datamodel();

    let expected = simulated(&datamodel);
    let last = expected.iter().next_back().unwrap().to_vec();
    let at = |name: &str| -> f64 {
        let off = *expected
            .offsets
            .get(&simlin_base::common::Ident::new(name))
            .unwrap_or_else(|| panic!("{name} missing from results"));
        last[off]
    };

    for (i, j, value) in [
        (1, 1, 11.0),
        (1, 2, 12.0),
        (1, 3, 13.0),
        (2, 1, 21.0),
        (2, 2, 22.0),
        (2, 3, 23.0),
        (3, 1, 31.0),
        (3, 2, 32.0),
        (3, 3, 33.0),
    ] {
        for var in ["o_sub", "o_bare", "o_star"] {
            assert_eq!(at(&format!("{var}[{i},{j}]")), value, "{var}[{i},{j}]");
        }
        assert_eq!(
            at(&format!("o_sort[{i},{j}]")),
            (j - 1) as f64,
            "o_sort[{i},{j}]: every row of `square` ascends"
        );
    }
}

/// A reference subscripted with a SUBRANGE the equation iterates reads the
/// element that subrange NAMES, matching Vensim.
///
/// `test/test-models/tests/subrange_merge/` ships genuine Vensim output beside
/// its `.mdl`, and nothing simulated it: the corpus list above is built from
/// `.xmile` files and that directory has none, so the model reaches only the MDL
/// round-trip. This is the gate.
///
/// `lower values[lower] = value per layer[lower]` over `lower: Layer2, Layer3,
/// Layer4` and `value per layer[Layers] = 1, 2, 3, 4` reads by ELEMENT NAME:
/// `output.tab` gives `lower values[Layer2] = 2`, `[Layer3] = 3`, `[Layer4] = 4`
/// and `merged lower = 10, 2, 3, 4`. Resolving the subscript to the active
/// element's ORDINAL WITHIN `lower` instead -- 0, 1, 2 indexing `Layers` raw --
/// gives `1, 2, 3`, which is what this engine returned until every
/// dimension-named subscript went through the one mapped-read rule
/// (`DimensionsContext::resolve_mapped_read`: the element's own name on the
/// source axis first).
///
/// `upper values[upper]` over `upper: Layer1, Layer2, Layer3` is the control
/// that says the fixture is not vacuous the other way: there the subrange starts
/// at the parent's first element, so both readings give `1, 2, 3` and the row
/// cannot tell them apart.
#[test]
fn a_subrange_subscript_reads_the_element_it_names() {
    let path = "../../test/test-models/tests/subrange_merge/test_subrange_merge.mdl";
    let contents = std::fs::read_to_string(path).expect("the fixture MDL is checked in");
    let datamodel = open_vensim(&contents).expect("the fixture MDL parses");

    let results = simulated(&datamodel);
    let last = results.iter().next_back().unwrap().to_vec();
    let at = |name: &str| -> f64 {
        let off = *results
            .offsets
            .get(&simlin_base::common::Ident::new(name))
            .unwrap_or_else(|| panic!("{name} missing from results"));
        last[off]
    };

    // Every cell `output.tab`'s header names, in its order.
    for (cell, value) in [
        ("lower values[Layer2]", 2.0),
        ("lower values[Layer3]", 3.0),
        ("lower values[Layer4]", 4.0),
        ("merged lower[Layer1]", 10.0),
        ("merged lower[Layer2]", 2.0),
        ("merged lower[Layer3]", 3.0),
        ("merged lower[Layer4]", 4.0),
        ("merged upper[Layer1]", 1.0),
        ("merged upper[Layer2]", 2.0),
        ("merged upper[Layer3]", 3.0),
        ("merged upper[Layer4]", 40.0),
        ("upper values[Layer1]", 1.0),
        ("upper values[Layer2]", 2.0),
        ("upper values[Layer3]", 3.0),
    ] {
        assert_eq!(at(cell), value, "{cell}: Vensim's own output.tab");
    }
}

/// GH #1029's own model: an apply-to-all over a SUBRANGE reading the parent
/// array by dimension name reads each element by NAME -- `q_dimref[C]` is
/// `src[C]`, 400, not the `Sub`-relative position's `src[B]` -- and the four
/// spellings of the intent agree: `src[Sub]` and `SUM(src[*:Sub])` compile to
/// the named elements, the bare `src` and `src[Parent]` are refused
/// (`MismatchedDimensions`, the whole diagnostic vector), and none reads
/// positionally. Vensim's ground truth for the same read is
/// `a_subrange_subscript_reads_the_element_it_names`; this is the issue's
/// fixture through `open_xmile`.
#[test]
fn a_subrange_dimension_reference_reads_by_name_in_every_spelling() {
    let xmile = |probe: &str| -> simlin_base::datamodel::Project {
        let text = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>gh1029</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
<sim_specs method="Euler"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<dimensions>
    <dim name="Parent"><elem name="A"/><elem name="B"/><elem name="C"/><elem name="D"/></dim>
    <dim name="Sub"><elem name="A"/><elem name="C"/></dim>
</dimensions>
<model><variables>
    <aux name="src">
        <element subscript="A"><eqn>100</eqn></element>
        <element subscript="B"><eqn>200</eqn></element>
        <element subscript="C"><eqn>400</eqn></element>
        <element subscript="D"><eqn>800</eqn></element>
        <dimensions><dim name="Parent"/></dimensions>
    </aux>
    {probe}
</variables></model>
</xmile>"#
        );
        simlin_formats::open_xmile(&mut BufReader::new(text.as_bytes()))
            .unwrap_or_else(|e| panic!("open_xmile: {e}"))
    };

    let datamodel = xmile(
        r#"<aux name="q_dimref"><eqn>src[Sub]</eqn><dimensions><dim name="Sub"/></dimensions></aux>
    <aux name="ctl_a"><eqn>src[A]</eqn></aux>
    <aux name="ctl_c"><eqn>src[C]</eqn></aux>
    <aux name="q_star"><eqn>SUM(src[*:Sub])</eqn></aux>"#,
    );
    let results = simulated(&datamodel);
    let last = results.iter().next_back().unwrap().to_vec();
    let at = |name: &str| -> f64 {
        let off = *results
            .offsets
            .get(&simlin_base::common::Ident::new(name))
            .unwrap_or_else(|| panic!("{name} missing from results"));
        last[off]
    };
    for (cell, value) in [
        ("q_dimref[A]", 100.0),
        ("q_dimref[C]", 400.0),
        ("q_star", 500.0),
        ("ctl_a", 100.0),
        ("ctl_c", 400.0),
    ] {
        assert_eq!(at(cell), value, "{cell}: the element it names");
    }

    for (probe, variable) in [
        (
            r#"<aux name="q_bare"><eqn>src</eqn><dimensions><dim name="Sub"/></dimensions></aux>"#,
            "main.q_bare",
        ),
        (
            r#"<aux name="q_parent"><eqn>src[Parent]</eqn><dimensions><dim name="Sub"/></dimensions></aux>"#,
            "main.q_parent",
        ),
    ] {
        let project = simlin_engine::test_common::TestProject::from_datamodel(xmile(probe));
        assert_eq!(
            project.error_diagnostics(),
            vec![(variable.to_string(), ErrorCode::MismatchedDimensions)],
            "{variable}: refused rather than read positionally"
        );
    }
}

/// What the elements of a recurrence share is worked out before the first of them
/// that reads it, whichever order they run in: here the last is first.
///
/// The three rows are the shapes that have something to share -- a reducer over a
/// computed array, an array function, and the same recurrence in a stock's initial
/// value -- plus one whose operand VARIES with the element, which shares nothing.
#[test]
fn what_elements_share_comes_before_every_one_that_reads_it() {
    let model = |body: &str| -> String {
        format!(
            "{{UTF-8}}\n\
             T: t1, t2, t3, t4 ~~|\n\
             tPrev: t1, t2, t3 -> tNext ~~|\n\
             tNext: t2, t3, t4 ~~|\n\
             {body}\
             INITIAL TIME = 0 ~~|\n\
             FINAL TIME = 2 ~~|\n\
             SAVEPER = 1 ~~|\n\
             TIME STEP = 1 ~~|\n"
        )
    };

    // Every row runs the recurrence x[t4] = 100, x[e] = x[next(e)] * 0.5 + K,
    // so the values fall out of K by three halvings from 100.
    for (what, body, var, expected) in [
        // K = SUM(v * 2) = 2 * (1+2+3+4) = 20, the same computed array in every
        // element: one hoisted temp. 100 -> 70 -> 55 -> 47.5.
        (
            "a reducer over a computed array",
            "v[T] = 1, 2, 3, 4 ~~|\n\
             x[t4] = 100 ~~|\n\
             x[tPrev] = x[tNext] * 0.5 + SUM(v[T!] * 2) ~~|\n",
            "x",
            [47.5, 55.0, 70.0, 100.0],
        ),
        // K = SUM(RANK(v, 1)) = 1+2+3+4 = 10 whatever the values, and the RANK
        // itself is the hoisted temp. 100 -> 60 -> 40 -> 30.
        (
            "an array-producing builtin",
            "v[T] = 3, 1, 4, 2 ~~|\n\
             x[t4] = 100 ~~|\n\
             x[tPrev] = x[tNext] * 0.5 + SUM(RANK(v[T!], 1)) ~~|\n",
            "x",
            [30.0, 40.0, 60.0, 100.0],
        ),
        // The CONTROL: `w[tPrev]` makes the operand differ per element, so it
        // is materialized per element on a recycled id and there is no
        // prologue. With w all 1 the sum is 10, the same arithmetic as the RANK
        // row -- the numbers are a control on the values, not on the mechanism.
        (
            "an element-varying operand (control: no prologue)",
            "v[T] = 1, 2, 3, 4 ~~|\n\
             w[T] = 1, 1, 1, 1 ~~|\n\
             x[t4] = 100 ~~|\n\
             x[tPrev] = x[tNext] * 0.5 + SUM(v[T!] * w[tPrev]) ~~|\n",
            "x",
            [30.0, 40.0, 60.0, 100.0],
        ),
        // The same recurrence in a stock's INIT. The initials phase runs once,
        // so this row is wrong for the WHOLE run when the prologue is misplaced
        // rather than only on the first step.
        (
            "the same recurrence in a stock's INIT",
            "v[T] = 1, 2, 3, 4 ~~|\n\
             s[t4] = INTEG(0, 100) ~~|\n\
             s[tPrev] = INTEG(0, s[tNext] * 0.5 + SUM(v[T!] * 2)) ~~|\n",
            "s",
            [47.5, 55.0, 70.0, 100.0],
        ),
    ] {
        let datamodel = open_vensim(&model(body)).unwrap_or_else(|e| panic!("{what}: {e}"));
        let results = simulated(&datamodel);
        // EVERY step, not just the last: the misplacement showed only on the
        // first one, because the temp region persists across steps.
        for (step, row) in results.iter().enumerate() {
            let row = row.to_vec();
            for (i, want) in expected.iter().enumerate() {
                let cell = format!("{var}[t{}]", i + 1);
                let off = *results
                    .offsets
                    .get(&simlin_base::common::Ident::new(&cell))
                    .unwrap_or_else(|| panic!("{what}: {cell} missing from results"));
                assert_eq!(row[off], *want, "{what}: {cell} at step {step}");
            }
        }
    }
}

/// Two arms of one recurrence, each with an array function of its own, in both
/// element orders.
///
/// Values: the ascending sort order of `[2, 1]` is `[1, 0]`, summing to 1, so
/// the arm without the self-reference is 1 and the other is `1 + 1 = 2`.
#[test]
fn two_arms_with_an_array_function_each_in_both_orders() {
    let model = |d1: &str, d2: &str| -> String {
        format!(
            "{{UTF-8}}\n\
             D: d1, d2 ~~|\n\
             input[D] = 2, 1 ~~|\n\
             a[d1] = {d1} ~~|\n\
             a[d2] = {d2} ~~|\n\
             INITIAL TIME = 0 ~~|\n\
             FINAL TIME = 2 ~~|\n\
             SAVEPER = 1 ~~|\n\
             TIME STEP = 1 ~~|\n"
        )
    };
    for (what, d1, d2, expected) in [
        (
            "forward: a[d2] reads a[d1]",
            "SUM(VECTOR SORT ORDER(input[D!], 1))",
            "a[d1] + SUM(VECTOR SORT ORDER(input[D!], 1) * 1)",
            [1.0, 2.0],
        ),
        (
            "backward: a[d1] reads a[d2]",
            "a[d2] + SUM(VECTOR SORT ORDER(input[D!], 1) * 1)",
            "SUM(VECTOR SORT ORDER(input[D!], 1))",
            [2.0, 1.0],
        ),
    ] {
        let datamodel = open_vensim(&model(d1, d2)).unwrap_or_else(|e| panic!("{what}: {e}"));
        let results = simulated(&datamodel);
        for (step, row) in results.iter().enumerate() {
            let row = row.to_vec();
            for (i, want) in expected.iter().enumerate() {
                let cell = format!("a[d{}]", i + 1);
                let off = *results
                    .offsets
                    .get(&simlin_base::common::Ident::new(&cell))
                    .unwrap_or_else(|| panic!("{what}: {cell} missing from results"));
                assert_eq!(row[off], *want, "{what}: {cell} at step {step}");
            }
        }
    }
}

/// What one element alone works out is no part of what it shares with the others:
/// the first element reads the third through its own array function, or the others
/// read the first through theirs. Neither is a circle.
///
/// Values: every sort order here is `[0, 1, 2]` (the operands ascend), summing
/// to 3, so the first row is `[3 + 3, 3, 3]` and the second `[7, 3, 3]`.
#[test]
fn what_one_element_works_out_is_its_own() {
    for (what, body, expected) in [
        (
            "a private block beside a shared temp, in the first element",
            "D: d1, d2, d3 ~~|\n\
             dRest: d2, d3 ~~|\n\
             v[D] = 1, 2, 3 ~~|\n\
             w[D] = 1, 2, 3 ~~|\n\
             a[d1] = SUM(VECTOR SORT ORDER(v[D!], 1)) + SUM(VECTOR SORT ORDER(w[D!] * a[d3], 1)) ~~|\n\
             a[dRest] = SUM(VECTOR SORT ORDER(v[D!], 1)) ~~|\n",
            [6.0, 3.0, 3.0],
        ),
        (
            "a shared default reading the first element's override",
            "D: d1, d2, d3 ~~|\n\
             dRest: d2, d3 ~~|\n\
             v[D] = 1, 2, 3 ~~|\n\
             a[dRest] = SUM(VECTOR SORT ORDER(v[D!] * a[d1], 1)) ~~|\n\
             a[d1] = 7 ~~|\n",
            [7.0, 3.0, 3.0],
        ),
    ] {
        let mdl = format!(
            "{{UTF-8}}\n{body}INITIAL TIME = 0 ~~|\nFINAL TIME = 2 ~~|\nSAVEPER = 1 ~~|\nTIME STEP = 1 ~~|\n"
        );
        let datamodel = open_vensim(&mdl).unwrap_or_else(|e| panic!("{what}: {e}"));
        let results = simulated(&datamodel);
        for (step, row) in results.iter().enumerate() {
            let row = row.to_vec();
            for (i, want) in expected.iter().enumerate() {
                let cell = format!("a[d{}]", i + 1);
                let off = *results
                    .offsets
                    .get(&simlin_base::common::Ident::new(&cell))
                    .unwrap_or_else(|| panic!("{what}: {cell} missing from results"));
                assert_eq!(row[off], *want, "{what}: {cell} at step {step}");
            }
        }
    }
}

/// An array function's result over another dimension than the equation's is read
/// as an array over that dimension would be: `out[D] = VECTOR SORT ORDER(w[E], 1)`
/// gives `d_i` the element `e_i` under the declared `E -> D`, and two indexed
/// dimensions go together by number. Two named dimensions that declare nothing of
/// each other do not, and the equation is refused.
///
/// `w = [3, 1, 2]` sorts ascending as `[1, 2, 0]`.
#[test]
fn an_array_functions_dimension_that_the_equation_does_not_name() {
    use simlin_engine::test_common::TestProject;
    for (what, project, cells) in [
        (
            "E maps onto D",
            TestProject::new("temp_axis_mapped")
                .with_sim_time(0.0, 1.0, 1.0)
                .named_dimension("D", &["d1", "d2", "d3"])
                .named_dimension_with_mapping("E", &["e1", "e2", "e3"], "D")
                .array_with_ranges("w[E]", vec![("e1", "3"), ("e2", "1"), ("e3", "2")])
                .array_aux("out[D]", "VECTOR SORT ORDER(w[E], 1)"),
            ["out[d1]", "out[d2]", "out[d3]"],
        ),
        (
            "D and E are both indexed",
            TestProject::new("temp_axis_indexed")
                .with_sim_time(0.0, 1.0, 1.0)
                .indexed_dimension("D", 3)
                .indexed_dimension("E", 3)
                .array_with_ranges("w[E]", vec![("1", "3"), ("2", "1"), ("3", "2")])
                .array_aux("out[D]", "VECTOR SORT ORDER(w[*], 1)"),
            ["out[1]", "out[2]", "out[3]"],
        ),
    ] {
        let datamodel = project.build_datamodel();
        let results = simulated(&datamodel);
        let last = results.iter().next_back().unwrap().to_vec();
        for (cell, want) in cells.iter().zip([1.0, 2.0, 0.0]) {
            let off = *results
                .offsets
                .get(&simlin_base::common::Ident::new(cell))
                .unwrap_or_else(|| panic!("{what}: {cell} missing from results"));
            assert_eq!(last[off], want, "{what}: {cell}");
        }
    }

    let unrelated = TestProject::new("temp_axis_unrelated")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("D", &["d1", "d2", "d3"])
        .named_dimension("E", &["e1", "e2", "e3"])
        .array_with_ranges("w[E]", vec![("e1", "3"), ("e2", "1"), ("e3", "2")])
        .array_aux("out[D]", "VECTOR SORT ORDER(w[*], 1)")
        .build_datamodel();
    let refused = diagnostics(&unrelated);
    assert!(
        matches!(&refused[..], [d] if d.variable.as_deref() == Some("out")
            && d.severity == DiagnosticSeverity::Error),
        "{refused:?}"
    );
}
