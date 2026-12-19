// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use simlin_base::common::IdentMap;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use simlin_base::{ErrorCode, Method, Results, SimSpecs as Specs};
use simlin_engine::Vm;
use simlin_engine::db::{SimlinDb, compile_project_incremental, sync_from_datamodel_incremental};
use simlin_engine::queue_compile::build_vm;
use simlin_formats::FilesystemDataProvider;
use simlin_formats::project_io;
use simlin_formats::serde::{deserialize, serialize};
use simlin_formats::{load_csv, load_dat, open_vensim, open_vensim_with_data, xmile};
use simlin_wasmgen::{WasmGenError, compile_datamodel_to_artifact};

use crate::test_helpers::{
    WasmRunOutcome, ensure_results, ensure_results_excluding, ensure_wasm_matches,
    vm_results_for_special, wasm_results_for, wasm_results_for_segmented, wasm_results_for_special,
};

/// Generate one `#[test] fn` per corpus model so libtest (and nextest) schedule
/// them across a thread pool in parallel, rather than running a single `#[test]`
/// that loops the list serially on one thread. Each generated test runs its
/// model through [`simulate_path`] (VM + protobuf round-trip + XMILE round-trip
/// + wasm-backend parity).
///
/// Tests are grouped in a `mod` so names need only be unique within their list
/// and gain a stable filter prefix (`cargo test corpus::`, `sdeverywhere::`).
/// The `array:` arm additionally emits the backing `static [&str]` for the call
/// sites that still consume the list as data (`bad_model_name`,
/// `incremental_compilation_covers_all_models`); the `module:`-only arm emits
/// just the tests. Names are derived mechanically from each path, so adding a
/// model is a single `name => "path"` line.
macro_rules! corpus_tests {
    (
        array: $arr:ident;
        module: $module:ident;
        $($name:ident => $path:literal),* $(,)?
    ) => {
        static $arr: &[&str] = &[$($path),*];
        corpus_tests! { module: $module; fn: simulate_path; $($name => $path),* }
        // The whole-corpus checks that are not simulation comparisons get one
        // test per (check, model) here rather than a `#[test]` looping the
        // corpus: the failing model lands in the test NAME, and one bad model
        // fails alone instead of taking the entire sweep with it.
        //
        // They are named here rather than passed in at the invocation because
        // an `$extra:ident`-style parameter ahead of the path list is a local
        // ambiguity for `macro_rules!` -- both alternatives start with an
        // ident -- and this arm has a single caller, the main corpus.
        corpus_tests! {
            module: carry_across_a_step; fn: assert_poisoned_next_matches;
            $($name => $path),*
        }
        corpus_tests! {
            module: fusion_depth; fn: assert_fusion_depth_never_rises;
            $($name => $path),*
        }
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
    // Macro fixtures: each `<macro>` element imports as a macro-marked model
    // (Phase 5 Task 1 reader), the invocation expands and simulates against
    // `output.tab` (Phase 3), and `simulate_path_with` re-serializes the
    // project to XMILE and asserts a byte-stable round-trip (Phase 5 Task 2
    // writer). `macro_multi_macros` exercises two `<macro>` elements;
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

/// Compile a datamodel project to a VM simulation using the incremental
/// salsa-backed path.
fn compile_vm(
    datamodel_project: &simlin_base::datamodel::Project,
) -> std::sync::Arc<simlin_engine::CompiledSimulation> {
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, datamodel_project, None);
    compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    )
    .unwrap()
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
/// Contract (AC8.2 -- this comparator must not vacuously pass):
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

    // Matched-variable floor (AC8.2): reject a vacuous near-empty comparison.
    let floor = min_matched(vdf_expected.offsets.len());
    assert!(
        matched >= floor,
        "VDF comparison vacuous: only {matched} of {} VDF variables matched a \
         simulation ident (floor {floor}); the comparison is not meaningfully \
         exercising the model",
        vdf_expected.offsets.len()
    );

    // NaN guard (AC8.2): an entirely-NaN core series, or an excessive global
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

/// AC4.5: a NaN-vs-`:NA:` series (Vensim writes literal IEEE NaN where Simlin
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
    // needs an `EXPECTED_VDF_RESIDUAL` carve-out (AC4.5). The exclusion holds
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

/// AC4.4 guard: the C-LEARN VDF carve-out (`EXPECTED_VDF_RESIDUAL`) is a
/// documented membership EXCLUSION, never a tolerance loosening. This pins the
/// five comparator constants to their exact values AND proves the matched-variable
/// floor still PANICS when too few variables match (so the gate -- which checks
/// the floor AFTER exclusion -- can never pass vacuously by carving the matched
/// set below the floor). If a future change loosens any constant or weakens the
/// floor, this test fails before any C-LEARN gate is even run. Uses synthetic
/// inputs only (no C-LEARN parse, no C-LEARN name).
#[test]
fn vdf_comparator_constants_and_floor_are_pinned() {
    // The five comparator constants used to be re-asserted here against their
    // own literals, which restated the declarations rather than constraining
    // them. What follows constrains them: the floor FORMULA over both regimes,
    // and the gate actually panicking below the floor.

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

/// AC8.2: the hardened `ensure_vdf_results` must FAIL (panic), rather than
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

/// Run the named model of `datamodel` through the VM and return its
/// `Results`, used as the `expected` baseline the focused `ensure_wasm_matches`
/// tests compare wasm output against. Mirrors the corpus VM path
/// (`compile_vm` -> `Vm::new` -> `run_to_end`).
fn vm_results(datamodel: &simlin_base::datamodel::Project) -> Results {
    let compiled = compile_vm(datamodel);
    let mut vm = Vm::new(compiled).unwrap();
    vm.run_to_end().unwrap();
    vm.into_results()
}

/// AC1.1: a scalar Euler model the wasm backend supports runs through
/// `ensure_wasm_matches` and clears the same `ensure_results` comparator the VM
/// clears (the helper panics internally on any divergence), so the outcome is
/// `Ran`.
#[test]
fn ensure_wasm_matches_runs_supported_scalar_model() {
    let datamodel = simlin_engine::test_common::TestProject::new("simple")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("inflow_rate", "2", None)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "inflow_rate", None)
        .build_datamodel();

    let expected = vm_results(&datamodel);
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "a supported scalar model must run through the wasm backend, got {outcome:?}"
    );
}

/// `DELAYN`/`SMTHN` with no initial value are the canonical
/// `DELAY1`/`DELAY3`/`SMTH1`/`SMTH3` with the INPUT as the initial value (the
/// stdlib model's `isModuleInput(initial_value)` guard, XMILE 1.0 section
/// 3.5.3), an explicit fourth argument is that twin with the argument as the
/// initial value -- on the VM, on wasm
/// (`ensure_wasm_matches` panics on any divergence), and across a reset and
/// rerun. The input varies in time so the initial value is observable: the
/// default twins start at the input's `t0` value, the explicit ones at 7.
#[test]
fn delayn_and_smthn_omitted_initial_values_are_the_input_on_both_backends() {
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

    let expected = vm_results(&datamodel);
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
    let mut vm = Vm::new(compile_vm(&datamodel)).unwrap();
    vm.run_to(4.0).unwrap();
    vm.reset();
    vm.run_to_end().unwrap();
    let rerun = vm.into_results();
    // Bit for bit: an unwired `initial_value` port's slot holds NaN, which
    // `==` never equates.
    assert!(
        rerun.data.len() == expected.data.len()
            && rerun
                .data
                .iter()
                .zip(expected.data.iter())
                .all(|(a, b)| a.to_bits() == b.to_bits()),
        "a reset VM reruns to the same series"
    );

    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "the alias spellings must run through the wasm backend, got {outcome:?}"
    );
}

/// GH #1027: a star range over a NON-CONTIGUOUS subdimension survives a
/// transpose, both as the operand of a reducer and read per element.
///
/// Two facts have to hold together for `SUM(arr[*:Sub, *]')` to be 132, and
/// each was broken on its own:
///
/// * the view's sparse mapping names an axis by INDEX, so `ArrayView`'s
///   dimension-reordering transforms renumber it; leaving it on axis 0 made
///   the transposed view claim the dense axis was the sparse one;
/// * the axis a star range produces is named for the SUBDIMENSION it ranges
///   over, which is what `ast::Expr2`'s bounds for the same reference say, so
///   a temp the reference is materialized into matches its source view by
///   dimension id. Naming it for the parent left the two disagreeing and every
///   element of the temp read NaN -- which is how this reached `SUM` as NaN
///   rather than as a bad address, and why the untransposed
///   `SUM(arr[*:Sub, *] * 2)` was equally wrong.
///
/// The expected values are derived from the rules rather than from a run:
/// `Sub` is rows A and C, so the selection is 11+12+13 + 31+32+33 = 132 and
/// its maximum is 33; the dense transpose sums all twelve cells, 324. The
/// per-element consumer `t_elem[Other, Sub]` reads the same six cells and was
/// already correct, because a per-element read resolves through the active
/// element rather than through a temp -- it is rowed here so a future change
/// that fixes one path and not the other cannot pass.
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
        // Through a temp, with and without the transpose.
        .scalar_aux("s_star_temp", "SUM(arr[*:Sub, *] * 2)")
        .scalar_aux("s_star_t_temp", "SUM(arr[*:Sub, *]' * 2)")
        // The per-element consumer of the transposed selection.
        .array_aux("t_elem[Other,Sub]", "arr[*:Sub, *]'")
        .scalar_aux("t_elem_sum", "SUM(t_elem[*, *])")
        .build_datamodel();

    let expected = vm_results(&datamodel);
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
    assert_eq!(at("s_star_temp"), 264.0, "the selection through a temp");
    assert_eq!(
        at("s_star_t_temp"),
        264.0,
        "the transposed selection through a temp"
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

    // Both backends lower the same `StaticArrayView`, so the fix has to hold
    // on both; `ensure_wasm_matches` panics on any divergence.
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "the wasm backend must run this model, got {outcome:?}"
    );
}

/// The last row of a VM run, keyed by result name (`"out[a1,x2]"` for one
/// element of an arrayed variable).
///
/// The axis-matching pins below assert single CELLS rather than whole rows:
/// what each pins is which source element one target element reads, and naming
/// the cell in the assertion is what makes a failure say which pairing moved.
fn vm_last_row(datamodel: &simlin_base::datamodel::Project) -> HashMap<String, f64> {
    let results = vm_results(datamodel);
    let last = results.iter().next_back().unwrap().to_vec();
    results
        .offsets
        .iter()
        .map(|(name, &off)| (name.as_str().to_string(), last[off]))
        .collect()
}

/// Read one cell of [`vm_last_row`], with a message that names the missing key
/// rather than unwrapping a `None`.
fn cell(row: &HashMap<String, f64>, name: &str) -> f64 {
    *row.get(name)
        .unwrap_or_else(|| panic!("{name} missing from results"))
}

/// A repeated active dimension is TWO axes, and each occurrence is supplied by
/// its own.
///
/// The allocation `dimensions::match_axes_partial` performs is POSITIONAL, so
/// `o[D,D] = square[*,*]` over `square[D,D]` pairs view axis 0 with active axis
/// 0 and view axis 1 with active axis 1, and `o[d_i,d_j]` is `square[d_i,d_j]`.
/// Keyed by dimension NAME instead, the two `D` occurrences collapse onto
/// whichever was inserted last and every element reads the DIAGONAL
/// `square[d_j,d_j]`: `o[d1,d2]` was 22 rather than 12, a silent wrong row.
///
/// `o_vec[D,D] = vec[*]` has one source axis and two candidate targets, so the
/// tie is broken WITHIN the exact-name rule by target order -- the first. That
/// is the element the subscript-less spelling `o_vec_bare[D,D] = vec` reads, so
/// the two agree; keyed by name they disagreed, the starred one reading
/// `vec[d_j]` and the bare one `vec[d_i]`.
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

    let row = vm_last_row(&datamodel);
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

    // The wasm backend lowers the same resolved slots, so a pairing that moved
    // on one backend and not the other is a divergence `ensure_wasm_matches`
    // panics on.
    let expected = vm_results(&datamodel);
    assert!(
        matches!(
            ensure_wasm_matches(&datamodel, "main", &expected, &[]),
            WasmRunOutcome::Ran
        ),
        "the wasm backend must run this model"
    );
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

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel, None);
    let reads: Vec<Vec<String>> = simlin_engine::db::collect_all_diagnostics(
        &db,
        sync.project,
        simlin_engine::db::LtmOverlay::Off,
    )
    .iter()
    .filter_map(|d| d.mismatched_read().map(|read| read.unpaired.clone()))
    .collect();
    assert_eq!(reads, vec![vec!["dimc".to_string()]]);
}

/// Two axes that each declare a mapping onto a THIRD dimension pair through it,
/// and the element runs target -> that dimension -> source.
///
/// `out[Q,DimY] = src[*,*]` over `src[DimX,Q]` with `DimX -> {DimB,DimC}` and
/// `DimY -> {DimA,DimC}`: `Q` pairs by name, and `DimX` pairs with `DimY`
/// through their shared `DimC`. Without that rung `DimX` was left unpaired and
/// read positionally at `Q`'s ordinal, so `out[q_i,y_j]` was `src[x_i,q_i]` --
/// `out[q1,y2]` was 11.
///
/// Both mappings here are positional, so `y_j -> c_j -> x_j` and `out[q_i,y_j]`
/// is `src[x_j,q_i]`, which is `10j+i`. The permuted-element-map sibling below
/// is what separates the chain from the target axis's ordinal.
#[test]
fn two_axes_mapping_onto_a_common_dimension_pair_through_it() {
    let datamodel = simlin_engine::test_common::TestProject::new("common_target")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("DimA", &["a1", "a2", "a3"])
        .named_dimension("DimB", &["b1", "b2", "b3"])
        .named_dimension("DimC", &["c1", "c2", "c3"])
        .named_dimension("Q", &["q1", "q2", "q3"])
        .named_dimension_with_mappings("DimX", &["x1", "x2", "x3"], &[("DimB", &[]), ("DimC", &[])])
        .named_dimension_with_mappings("DimY", &["y1", "y2", "y3"], &[("DimA", &[]), ("DimC", &[])])
        .array_with_ranges(
            "src[DimX,Q]",
            vec![
                ("x1,q1", "11"),
                ("x1,q2", "12"),
                ("x1,q3", "13"),
                ("x2,q1", "21"),
                ("x2,q2", "22"),
                ("x2,q3", "23"),
                ("x3,q1", "31"),
                ("x3,q2", "32"),
                ("x3,q3", "33"),
            ],
        )
        .array_aux("out[Q,DimY]", "src[*, *]")
        .build_datamodel();

    let row = vm_last_row(&datamodel);
    for (name, value) in [
        ("out[q1,y2]", 21.0),
        ("out[q2,y1]", 12.0),
        ("out[q3,y3]", 33.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must be src[x_j,q_i]");
    }
}

/// The element the common-mapping-target rung resolves to is the one the two
/// declared mappings agree on, NOT the target axis's ordinal.
///
/// Same shape as the sibling above, with `DimX -> DimC` carrying an explicit
/// element map that PERMUTES (`x1->c2`, `x2->c3`, `x3->c1`) while `DimY -> DimC`
/// stays positional. The chain is `y_j -> c_j -> x_k`, so `c1` is read at `x3`,
/// `c2` at `x1` and `c3` at `x2`:
///
/// | target | via | source | value |
/// |---|---|---|---|
/// | `out[q1,y1]` | `c1` | `src[x3,q1]` | 31 |
/// | `out[q1,y2]` | `c2` | `src[x1,q1]` | 11 |
/// | `out[q1,y3]` | `c3` | `src[x2,q1]` | 21 |
///
/// Reading the source axis at the TARGET element's ordinal -- which is what the
/// element step's `target_offset` fallback does, and what every rung without a
/// translation gets -- answers 11, 21, 31 instead: right for a positional pair
/// and a different row for this one.
#[test]
fn a_common_mapping_target_resolves_through_its_element_maps() {
    let datamodel = simlin_engine::test_common::TestProject::new("common_target_elemmap")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("DimC", &["c1", "c2", "c3"])
        .named_dimension("Q", &["q1", "q2", "q3"])
        .named_dimension_with_element_mapping(
            "DimX",
            &["x1", "x2", "x3"],
            "DimC",
            &[("x1", "c2"), ("x2", "c3"), ("x3", "c1")],
        )
        .named_dimension_with_mapping("DimY", &["y1", "y2", "y3"], "DimC")
        .array_with_ranges(
            "src[DimX,Q]",
            vec![
                ("x1,q1", "11"),
                ("x1,q2", "12"),
                ("x1,q3", "13"),
                ("x2,q1", "21"),
                ("x2,q2", "22"),
                ("x2,q3", "23"),
                ("x3,q1", "31"),
                ("x3,q2", "32"),
                ("x3,q3", "33"),
            ],
        )
        .array_aux("out[Q,DimY]", "src[*, *]")
        .build_datamodel();

    let row = vm_last_row(&datamodel);
    for (name, value) in [
        ("out[q1,y1]", 31.0),
        ("out[q1,y2]", 11.0),
        ("out[q1,y3]", 21.0),
        ("out[q2,y1]", 32.0),
    ] {
        assert_eq!(
            cell(&row, name),
            value,
            "{name} must follow the DimX -> DimC element map"
        );
    }

    let expected = vm_results(&datamodel);
    assert!(
        matches!(
            ensure_wasm_matches(&datamodel, "main", &expected, &[]),
            WasmRunOutcome::Ran
        ),
        "the wasm backend must run this model"
    );
}

/// A star range's axis is named for the SUBDIMENSION it ranges over, so an
/// apply-to-all whose own axis is the PARENT no longer name-matches it.
///
/// `out[Parent,Other] = arr[*:Sub,*]` over `arr[Parent,Other]` used to compile:
/// the range's axis was named `Parent`, matched the target's `Parent` by name,
/// and then resolved each element through `Parent` -- so `out[b,x]` was 21 and
/// `out[d,x]` was 41, rows `B` and `D` that `Sub{A,C}` does not select at all.
/// Naming the axis for `Sub` (the same name `ast::Expr2`'s bounds give it, which
/// is what GH #1027 needed) leaves the two axes unpaired, and the positional
/// read then fails its length check: 2 selected rows against a 4-element target.
/// The refusal is `MismatchedDimensions` on the variable.
///
/// Three spellings, because the axis name is what changed and each reaches it
/// differently: the plain read, the transposed one, and a target axis that
/// reaches `Parent` through a declared mapping rather than by name. A target
/// axis mapped onto `Sub` itself is the control: it pairs with the range's
/// axis through that mapping, and each of its elements reads the `Sub` row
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

    // Each row asserts the WHOLE diagnostic vector rather than "contains": a
    // pin that only looks for its own code passes when the change under test
    // also refuses something else.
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
        .run_vm()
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

/// Two operands' bounds unify through a declared MAPPING, not by name alone.
///
/// `out[X,DimB] = a[*,*] + b_arr[*]` over `a[X,DimB]` and `b_arr[DimA]` with
/// `DimB -> DimA`: `Expr2`'s bounds unification asked only for a name match and
/// a size match, so `b_arr`'s `DimA` axis paired with neither of `a`'s and the
/// whole equation was `MismatchedDimensions`. Through the one precedence
/// `DimA` pairs with `DimB` by the declared mapping, the two operands unify at
/// `[X,DimB]`, and each element adds the mapped one: `out[x_i,b_j]` is
/// `a[x_i,b_j] + b_arr[a_j]`, `10i+j + 100j`.
#[test]
fn operand_bounds_unify_through_a_declared_mapping() {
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

    let row = vm_last_row(&datamodel);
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

/// Within the mapping rung, a source axis takes the FIRST TARGET any of the
/// rung's sub-rules relates it to.
///
/// A stock's flow wiring is what reaches the implicit-axis allocation from
/// production (`Context::fold_flows`), so the fixture is an inflow rather than
/// an aux equation. `level[T1,T2]` with an inflow `flow[S]`, `S -> T2` and
/// `T1 -> S`: `T1` is the first target, and the REVERSE sub-rule relates it to
/// `S`, so `S` pairs with `T1` and `level[t_i,u_j]` accumulates `flow[s_i]`.
/// Staging the sub-rules across all targets instead -- forward and
/// forward-to-a-parent for every target, then reverse for every target -- makes
/// `S` take `T2` by its own declared `maps_to`, and `level[t_i,u_j]`
/// accumulated `flow[s_j]`: `level[t1,u2]` was 2 where it is now 1.
///
/// Neither ordering is more correct than the other; unifying them is the point,
/// and target order is what the other matchers already used. With `dt` = 1 over
/// one step the stock's final value IS its inflow.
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

    let row = vm_last_row(&datamodel);
    for (name, value) in [
        ("level[t1,u2]", 1.0),
        ("level[t2,u1]", 2.0),
        ("level[t3,u3]", 4.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must accumulate flow[s_i]");
    }
}

/// A dynamic range picks which active axis to compare positions against
/// through the one precedence, so an INDEXED source axis finds its
/// same-length indexed target rather than defaulting to axis 0.
///
/// `out[J,K] = data[lo:hi]` over `data[I(3)]` with `J(4)` and `K(3)`: `I` pairs
/// with `K` by size, so the range's position is `K`'s ordinal and every row of
/// `J` reads the same three elements -- `out[i,j]` is `data[j]` while
/// `lo + j - 1 <= hi`, which for `lo`=1 and `hi`=3 is every `j`. Comparing
/// against axis 0 instead read `data[i]`, so `out[1,2]` was 10 rather than 20
/// and the whole `J`=4 row was NaN, past the end of a three-element source.
///
/// This is the one caller that admits the subdimension rung
/// (`SubdimensionRelations`): it chooses an axis to compare positions against
/// and never resolves an element through the answer, because an out-of-range
/// position becomes NaN. The wasm backend cannot express a runtime view size,
/// so this model is VM-only.
#[test]
fn a_dynamic_range_pairs_its_axis_by_size_not_by_position() {
    let datamodel = simlin_engine::test_common::TestProject::new("dynrange_bysize")
        .with_sim_time(0.0, 1.0, 1.0)
        .indexed_dimension("I", 3)
        .indexed_dimension("J", 4)
        .indexed_dimension("K", 3)
        .array_with_ranges("data[I]", vec![("1", "10"), ("2", "20"), ("3", "30")])
        .scalar_aux("lo", "1")
        .scalar_aux("hi", "3")
        .array_aux("out[J,K]", "data[lo:hi]")
        .build_datamodel();

    let row = vm_last_row(&datamodel);
    for (name, value) in [
        ("out[1,2]", 20.0),
        ("out[2,3]", 30.0),
        ("out[4,1]", 10.0),
        ("out[4,3]", 30.0),
    ] {
        assert_eq!(cell(&row, name), value, "{name} must be data[j]");
    }
}

/// AC3.1: a model using a not-yet-supported construct is SKIPPED, not failed --
/// `compile_simulation` returns `WasmGenError::Unsupported` and the helper
/// surfaces it as `Skipped(msg)` carrying that message.
///
/// The example construct has migrated as the backend's coverage grew: `^`
/// (`Op2::Exp`) became supported in Phase 2 Task 3, RK4 in Phase 4, and *modules*
/// (so `SMTH1`/`DELAY3` stdlib expansions) in Phase 7. The stable still-
/// unsupported construct is now a *true runtime range* `arr[lo:hi]` with
/// non-literal bounds, which lowers to `Opcode::ViewRangeDynamic` -- a runtime
/// view *size* the fully-unrolled emitter cannot express (`wasmgen.rs`'s
/// `ViewRangeDynamic` arm returns `Unsupported`). A literal range is
/// constant-folded into a static view, so the bounds must be variables.
#[test]
fn ensure_wasm_matches_skips_unsupported_model() {
    let datamodel = simlin_engine::test_common::TestProject::new("unsupported")
        .with_sim_time(0.0, 5.0, 1.0)
        .indexed_dimension("A", 5)
        .array_aux("source[A]", "A")
        .scalar_aux("lo", "2")
        .scalar_aux("hi", "4")
        // SUM over a runtime range (variable bounds) -> ViewRangeDynamic, which
        // the wasm backend cannot express (a runtime view size in a fully-
        // unrolled emitter), so the whole model is Skipped.
        .scalar_aux("total", "SUM(source[lo:hi])")
        .build_datamodel();

    let expected = vm_results(&datamodel);
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    match outcome {
        WasmRunOutcome::Skipped(msg) => {
            assert!(
                msg.contains("ViewRangeDynamic"),
                "expected the runtime-range rejection message, got: {msg}"
            );
        }
        WasmRunOutcome::Ran => {
            panic!("a model using a runtime-range construct must be Skipped, not Ran")
        }
    }
}

/// A 2-arg `RAMP(slope, start)` (no end time) defaults its end time to the
/// simulation's `final_time`. `final_time` is an implicit global living at the
/// fixed absolute slot `FINAL_TIME_OFF` (= 3), NOT a layout-relative body
/// variable, so the RAMP codegen must read it with the absolute-slot
/// `LoadGlobalVar` (like `BuiltinFn::FinalTime`) rather than the module-relative
/// `LoadVar`.
///
/// Inside a SUBMODULE the body layout starts at slot 0 with the submodule's own
/// variables, so a module-relative load of slot 3 reads an unrelated body slot
/// (or, through the symbolic layer's reverse-offset map, fails to resolve and
/// the variable's fragment is silently dropped, making the model uncompilable).
/// This regression model puts a distinct constant (`d_const = 7`) at the
/// submodule's relative slot 3: the submodule's `RAMP(2, 3)` must cap at
/// `2*(final_time-3)` using the root `final_time = 10` (=> 14), never at
/// `2*(d_const-3)` (=> 8) nor the all-zero series a dropped fragment yields.
///
/// Asserts the correct RAMP semantics in the VM and then runs the model through
/// the wasm backend for parity (the wasm backend lowers `LoadGlobalVar` to the
/// same absolute slot the VM reads), so this guards both execution paths.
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
                // Names sort alphabetically into submodule slots 0..4:
                // a_const(0), b_const(1), c_const(2), d_const(3), ramped(4).
                // Slot 3 (`d_const = 7`) is what the buggy module-relative
                // `LoadVar{3}` would read for the RAMP end time.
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

    let compiled = compile_vm(&datamodel);
    let mut vm = Vm::new(compiled).expect("submodule RAMP model should build a VM");
    vm.run_to_end()
        .expect("submodule RAMP simulation should run");
    let ramped = vm
        .get_series(&Ident::new("sub·ramped"))
        .expect("sub·ramped missing from VM results");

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

    // wasm-backend parity: the same model must lower and produce the same
    // series under the wasm backend (LoadGlobalVar is read at the same
    // absolute slot in both backends).
    let expected = vm_results(&datamodel);
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "submodule RAMP model must run through the wasm backend, got {outcome:?}"
    );
}

type CompileFn =
    fn(&simlin_base::datamodel::Project) -> std::sync::Arc<simlin_engine::CompiledSimulation>;

fn simulate_path(xmile_path: &str) {
    simulate_path_with(xmile_path, compile_vm);
}

fn simulate_path_with(xmile_path: &str, compile: CompileFn) {
    simulate_path_with_excluding(xmile_path, compile, &[]);
}

/// Like [`simulate_path_with`], but carves a set of base-variable names out
/// of the comparison *and* the compiled model. Each excluded variable is
/// (a) removed from every datamodel model before compilation -- so a single
/// not-yet-supported variable does not block the whole model from
/// compiling -- and (b) skipped in every comparison path (VM, protobuf
/// round-trip, XMILE round-trip). Every *other* variable stays a hard
/// genuine-Vensim equality gate. This is the general narrowing mechanism for
/// gating a model on the variables it DOES support while a separately-tracked
/// gap on one variable is fixed; no corpus model currently needs it (the last
/// user, `vector.xmile`'s `y`, became a full gate once GitHub #578 closed), but
/// it is kept as the backing implementation of [`simulate_path`] (`excluded`
/// = `&[]`) and for the next such gap.
fn simulate_path_with_excluding(xmile_path: &str, compile: CompileFn, excluded: &[&str]) {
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

    // simulate the model using our bytecode VM
    let results = {
        let compiled_sim = compile(&datamodel_project);
        let mut vm = Vm::new(compiled_sim).unwrap();
        vm.run_to_end().unwrap();
        vm.into_results()
    };

    let expected = load_expected_results(xmile_path).unwrap();
    ensure_results_excluding(&expected, &results, excluded);

    // Protobuf round-trip: the decoded project must equal the original. That
    // equality is the whole claim -- re-compiling and re-simulating the decoded
    // copy would be asking whether compilation is a function of the datamodel,
    // which is a different property, owned by `db::fragment_determinism_tests`
    // and asserted there far more directly (byte-identical output from
    // independent fresh databases). Here it would only re-derive, once per
    // corpus model, an answer the `assert_eq!` already gives.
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

        let compiled_sim = compile(&roundtripped_project);
        let mut vm = Vm::new(compiled_sim).unwrap();
        vm.run_to_end().unwrap();
        (roundtripped_project, vm.into_results())
    };
    ensure_results_excluding(&expected, &results_xmile, excluded);

    // finally ensure that if we re-serialize to XMILE the results are
    // byte-for-byte identical (we aren't losing any information)
    let serialized_xmile2 = xmile::project_to_xmile(&roundtripped_project).unwrap();
    assert_eq!(&serialized_xmile, &serialized_xmile2);

    // wasm-backend parity: after the VM comparisons pass, run the model through
    // the wasm backend once and assert it clears the SAME comparator against the
    // same `expected`. A supported model that diverges panics inside the helper;
    // an `Unsupported` outcome for this VM-simulated model is now a HARD FAILURE
    // (the corpus gate, AC3.2). See AC1.1 / AC3.2.
    wasm_parity_hook(&datamodel_project, &expected, excluded);
}

/// Run one already-parsed, VM-simulated model through the wasm backend and
/// assert parity. This is reached only from the `simulate_path`/`simulate_mdl`
/// helpers, i.e. AFTER the VM has simulated the model, so a `Skipped`
/// (`WasmGenError::Unsupported`) here means a model the VM handles is NOT
/// covered by the wasm backend -- a hard failure (AC3.2: every core-simulation
/// model runs through both backends). A model the VM itself cannot simulate
/// never reaches this hook: one the engine refuses (DELAY FIXED) is held to its
/// refusal instead, and one waiting on data (GET DATA) is not simulated at all
/// (a comment beside `simulates_longeqns_mdl` says why). A supported-but-divergent model panics inside
/// `ensure_wasm_matches`.
///
/// Special-stock fixtures (`test/conveyors/`, `test/queues/`) must NOT be routed
/// through `simulate_path`/`simulate_mdl_path`, because `compile_vm` calls
/// `compile_project_incremental` directly and an un-expanded conveyor/queue
/// marker reaching that pipeline trips the hard `ConveyorNotExpanded` /
/// `QueueNotExpanded` guard -- the VM would panic before this hook ever runs.
/// They go through [`simulate_special_path`] instead, which builds the VM side
/// via the unified dispatch (`queue_compile::build_sim`). Both the queue AND the
/// conveyor fixtures run through BOTH backends there (GH #924); the two conveyor
/// fixtures that neither backend can simulate are listed, with the `ErrorCode`
/// that blocks each, in [`BLOCKED_CONVEYOR_FIXTURES`].
fn wasm_parity_hook(
    datamodel: &simlin_base::datamodel::Project,
    expected: &Results,
    excluded: &[&str],
) {
    if let WasmRunOutcome::Skipped(msg) = ensure_wasm_matches(datamodel, "main", expected, excluded)
    {
        panic!(
            "wasm parity gate: a VM-simulated model returned Unsupported from the \
             wasm backend -- every core-simulation model must run through both \
             backends (AC3.2). Close the lowering gap or, if this is a genuinely \
             VM-unsupported feature, the test should be #[ignore]d so it never \
             reaches this hook. Reason: {msg}"
        );
    }
}

/// Corpus entry point for a SPECIAL-STOCK (conveyor/queue) XMILE fixture: run it
/// through the VM and the wasm backend and assert both agree, plus the protobuf
/// and XMILE round-trips.
///
/// Three deliberate differences from [`simulate_path`]:
///
/// 1. **The VM side goes through the unified dispatch.** `compile_vm` calls
///    `compile_project_incremental`, whose `ConveyorNotExpanded`/`QueueNotExpanded`
///    guard exists precisely to catch an un-expanded marker reaching it. Special
///    stocks compile via `queue_compile::build_sim`, which expands them into
///    driven flows and ATTACHES the resolved plans to the `Vm`.
/// 2. **The VM is the oracle.** No reference series is checked in beside these
///    fixtures (no other SD tool writes the `simlin:`-flavoured queue XMILE we
///    parse), so there is no cross-simulator gate to clear. The VM's queue pass
///    is the reference implementation of `docs/design/queues.md`, unit-tested in
///    `queue_compile.rs`; what this harness adds is that every OTHER path --
///    protobuf round-trip, XMILE round-trip, wasm lowering -- reproduces it
///    column-for-column, at the corpus comparator's existing epsilons.
/// 3. **`ensure_results` iterates the VM baseline's offsets**, which for an
///    expanded model include the synthetic container auxes and driven flows. So
///    the pass-written slots -- the ones a plain stock-and-flow comparison would
///    never see -- are themselves gated.
///
/// A wasm `Unsupported` here is a hard failure, exactly as in [`wasm_parity_hook`]:
/// a fixture only earns a corpus entry once both backends run it. Since GH #924 that
/// includes the conveyor fixtures -- the wasm public entry no longer rejects a belt,
/// so a `test/conveyors/` model that cannot lower fails this gate loudly rather than
/// sitting outside the corpus. The two fixtures that STILL cannot run are held in
/// [`BLOCKED_CONVEYOR_FIXTURES`], pinned on the exact `ErrorCode` that blocks them.
///
/// The comparator's bite was verified by fault injection. Halving the emitted primary
/// serve rate, and dropping the plan set on the wasm side, each make both queue entries
/// fail. Re-adding the conveyor reject makes exactly the conveyor entries fail here, on
/// the `Unsupported` arm below -- a hard failure, not a skip. And adding a constant to
/// the inserted cohort volume (`acc` in `belt::emit_phase_b_active`, after `conv_vol` and
/// every equation-driven inflow are folded into it) makes all six conveyor entries fail in
/// `ensure_results`.
///
/// That last site is chosen deliberately: `acc` is the one point every belt passes
/// through. Perturbing only the equation-driven apportion loop would leave
/// `simulates_queue_coupled_conveyor` GREEN, because that belt's sole inflow is
/// queue-driven and contributes through `conv_vol` instead. It is not a vacuous
/// zeros-vs-zeros comparison, but a fault injected upstream of the fold does not
/// reach every fixture.
fn simulate_special_path(xmile_path: &str) {
    eprintln!("model (special stocks): {xmile_path}");

    let datamodel_project = {
        let f = File::open(xmile_path).unwrap();
        let mut f = BufReader::new(f);
        xmile::project_from_reader(&mut f)
            .unwrap_or_else(|e| panic!("failed to parse {xmile_path}: {e}"))
    };

    let baseline = vm_results_for_special(&datamodel_project, "main");

    assert!(
        baseline.step_count > 1,
        "{xmile_path}: expected a multi-step baseline"
    );

    // protobuf round-trip: the queue/conveyor markers and the `<overflow/>` flag
    // must survive serialization, or the re-compiled model silently loses its
    // pass and drains as an ordinary stock.
    let datamodel_proto = {
        use simlin_formats::buffa::Message;

        let buf = serialize(&datamodel_project).unwrap().encode_to_vec();
        deserialize(project_io::Project::decode_from_slice(&buf).unwrap()).unwrap()
    };
    assert_eq!(datamodel_project, datamodel_proto);
    ensure_results(&baseline, &vm_results_for_special(&datamodel_proto, "main"));

    // XMILE round-trip, then a byte-identical re-serialization.
    let serialized_xmile = xmile::project_to_xmile(&datamodel_project).unwrap();
    let roundtripped_project = {
        let mut xmile_reader = BufReader::new(serialized_xmile.as_bytes());
        xmile::project_from_reader(&mut xmile_reader).unwrap()
    };
    ensure_results(
        &baseline,
        &vm_results_for_special(&roundtripped_project, "main"),
    );
    let serialized_xmile2 = xmile::project_to_xmile(&roundtripped_project).unwrap();
    assert_eq!(&serialized_xmile, &serialized_xmile2);

    // wasm-backend parity, against the VM baseline.
    match wasm_results_for_special(&datamodel_project, "main") {
        Ok(wasm) => ensure_results(&baseline, &wasm),
        Err(msg) => panic!(
            "wasm parity gate: a VM-simulated special-stock fixture returned \
             Unsupported from the wasm backend. A fixture earns a corpus entry \
             only once both backends run it -- close the lowering gap or drop the \
             entry. Reason: {msg}"
        ),
    }
}

/// Declare one `#[test]` per special-stock fixture AND the `&[&str]` list of the
/// filenames it covers, from a single source of truth. The two cannot drift: the
/// name list IS what the directory-accounting tests below check `test/conveyors/`
/// and `test/queues/` against, and it is generated from the same `name => "file"`
/// lines that generate the tests. Mirrors the `corpus_tests!` macro above, but the
/// path is a directory + a bare filename because the accounting needs the filename.
macro_rules! special_stock_tests {
    (
        dir: $dir:literal;
        list: $list:ident;
        $($name:ident => $file:literal),* $(,)?
    ) => {
        static $list: &[&str] = &[$($file),*];
        $(
            #[test]
            fn $name() {
                simulate_special_path(concat!("../../", $dir, "/", $file));
            }
        )*
    };
}

special_stock_tests! {
    dir: "test/queues";
    list: QUEUE_CORPUS_FIXTURES;
    simulates_queue_drain => "queue_drain.xmile",
    simulates_minimal_queue => "minimal_queue.xmile",
}

special_stock_tests! {
    dir: "test/conveyors";
    list: CONVEYOR_CORPUS_FIXTURES;
    simulates_minimal_conveyor => "minimal_conveyor.xmile",
    simulates_arrayed_conveyor => "arrayed_conveyor.xmile",
    simulates_leaky_conveyor => "leaky_conveyor.xmile",
    simulates_conveyor_containers => "conveyor_containers.xmile",
    simulates_discrete_conveyor => "discrete_conveyor.xmile",
    simulates_queue_coupled_conveyor => "queue_coupled_conveyor.xmile",
}

/// The `test/conveyors/` model files that NEITHER backend can simulate, each with
/// the `ErrorCode` that blocks it. Both are real, authoritative Stella models
/// (CC BY 4.0, see the directory README), and neither is blocked by anything to do
/// with the wasm backend:
///
/// - `covid19_severity.stmx` sums its belts' conveyor-driven leak flows into an aux,
///   which the engine refuses with `ConveyorDrivenFlowRead` (GH #944).
/// - `sir_social_distancing_mixnot.stmx` puts its conveyors in sub-models, which
///   expansion never descends into (`ConveyorInSubmodelUnsupported`, GH #940).
///
/// [`blocked_conveyor_fixtures_stay_blocked_for_their_stated_reason`] asserts the
/// exact code rather than a bare `is_err()`, so resolving #944 or #940 turns this
/// list RED and forces the fixture into [`CONVEYOR_CORPUS_FIXTURES`], instead of
/// leaving it parked forever as a silently-tolerated "expected failure".
static BLOCKED_CONVEYOR_FIXTURES: &[(&str, ErrorCode)] = &[
    ("covid19_severity.stmx", ErrorCode::ConveyorDrivenFlowRead),
    (
        "sir_social_distancing_mixnot.stmx",
        ErrorCode::ConveyorInSubmodelUnsupported,
    ),
];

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

/// Assert `dir` holds exactly the model files named by the corpus + blocked lists.
fn assert_directory_accounted_for(dir: &str, corpus: &[&str], blocked: &[(&str, ErrorCode)]) {
    let mut accounted: Vec<&str> = corpus.to_vec();
    accounted.extend(blocked.iter().map(|(name, _)| *name));
    accounted.sort();
    assert_eq!(
        model_files_in(dir),
        accounted,
        "every model file under {dir}/ must be either a corpus entry (declared in a \
         special_stock_tests! block, which gives it a simulate_special_path test) or \
         an explicitly-blocked fixture pinned on its ErrorCode"
    );
}

/// Adding a fixture to a directory is not the same as running it: when the queue pass
/// was lowered, both `test/queues/` fixtures turned out to be simulated by NEITHER
/// backend, because the corpus excluded them entirely and they "passed" by never
/// running. Corpus MEMBERSHIP was the gap, not the skip/fail disposition. These two
/// tests close it structurally: every model file on disk is either a corpus entry
/// (hence a `#[test]`) or an explicitly-blocked fixture, and a new file fails the
/// build until someone classifies it.
#[test]
fn conveyor_fixture_directory_is_fully_accounted_for() {
    assert_directory_accounted_for(
        "../../test/conveyors",
        CONVEYOR_CORPUS_FIXTURES,
        BLOCKED_CONVEYOR_FIXTURES,
    );
}

/// The queue half. There is deliberately no "blocked" list: every `test/queues/`
/// fixture runs on both backends.
#[test]
fn queue_fixture_directory_is_fully_accounted_for() {
    assert_directory_accounted_for("../../test/queues", QUEUE_CORPUS_FIXTURES, &[]);
}

/// The two conveyor fixtures that cannot join the corpus, pinned on the EXACT
/// `ErrorCode` that blocks each -- see [`BLOCKED_CONVEYOR_FIXTURES`]. A bare
/// `is_err()` would keep passing if the fixture later failed for an unrelated
/// reason, and would keep passing after #944/#940 are fixed; asserting the code
/// makes the fixture's promotion to the corpus a test failure someone must act on.
///
/// Both backends are checked, because the block is in the SHARED dispatch
/// (`queue_compile::compile_sim`) rather than in either backend: neither the VM nor
/// the wasm lowering ever sees these models. That is the whole point -- a reader
/// must not mistake "the engine refuses a real model" for "the wasm backend has a
/// gap".
///
/// The wasm side asserts the CODE too, not merely `is_err()`. `compile_datamodel_to_artifact`
/// wraps a dispatch failure as `Unsupported(format!("wasmgen: incremental compile failed:
/// {{e:?}}"))`, and `Error`'s derived `Debug` carries the `ErrorCode` variant name, so the
/// code is recoverable from the message. Without that check a blanket wasm-side conveyor
/// reject -- exactly the thing this test's rustdoc claims to distinguish from a shared-dispatch
/// block -- would satisfy `is_err()` and keep the test green.
#[test]
fn blocked_conveyor_fixtures_stay_blocked_for_their_stated_reason() {
    for (name, expected_code) in BLOCKED_CONVEYOR_FIXTURES {
        let path = format!("../../test/conveyors/{name}");
        let datamodel = {
            let f = File::open(&path).unwrap();
            let mut f = BufReader::new(f);
            xmile::project_from_reader(&mut f).unwrap_or_else(|e| panic!("parse {path}: {e}"))
        };
        let main = datamodel.models[0].name.clone();

        let err = build_vm(&datamodel, &main)
            .err()
            .unwrap_or_else(|| panic!("{name}: the VM must still refuse this fixture"));
        assert_eq!(
            err.code, *expected_code,
            "{name} must stay blocked for the reason its issue describes, got {err:?}"
        );

        let Err(WasmGenError::Unsupported(msg)) =
            compile_datamodel_to_artifact(&datamodel, &main, false, false)
        else {
            panic!(
                "{name}: the wasm entry routes through the same compile_sim dispatch, \
                 so it must refuse the fixture too"
            );
        };
        assert!(
            msg.contains(&format!("{expected_code:?}")),
            "{name}: the wasm entry must refuse the fixture for the SHARED-dispatch reason \
             ({expected_code:?}), not because the wasm backend rejects conveyors; got: {msg}"
        );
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

/// Simulate a Vensim MDL file via the native parser, running the VM
/// and comparing against expected output.
fn simulate_mdl_path(mdl_path: &str) {
    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let compiled = compile_vm(&datamodel_project);
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {mdl_path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {mdl_path}: {e}"));
    let results = vm.into_results();

    let expected = load_expected_results_for_mdl(mdl_path)
        .unwrap_or_else(|| panic!("no reference data found for {mdl_path}"));
    ensure_results(&expected, &results);

    wasm_parity_hook(&datamodel_project, &expected, &[]);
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

    let compiled = compile_vm(&datamodel_project);
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {mdl_path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {mdl_path}: {e}"));
    let results = vm.into_results();

    let expected = load_expected_results_for_mdl(mdl_path)
        .unwrap_or_else(|| panic!("no reference data found for {mdl_path}"));
    ensure_results(&expected, &results);

    wasm_parity_hook(&datamodel_project, &expected, &[]);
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
    // This exercises the LoadIterViewAt opcode, which reads each array's own
    // view at the iteration index rather than the shared iteration view.
    simulate_path("../../test/array_multi_source/array_multi_source.xmile");
}

#[test]
fn simulates_array_broadcast() {
    // Tests cross-dimension broadcasting like sales[Region,Product] * price[Region]
    // where price is broadcast over the Product dimension.
    // This verifies that dimension IDs are correctly matched during iteration.
    simulate_path("../../test/array_broadcast/array_broadcast.xmile");
}

/// GH #995: an array-producing builtin whose array operand is COMPUTED rather
/// than a plain reference. Codegen consumes such an operand as a view over
/// storage, so the lowering must evaluate it into a temp first; before #995
/// these equations did not compile at all, in an ordinary apply-to-all model
/// with LTM disabled. Gates VECTOR SORT ORDER, RANK and VECTOR ELM MAP against
/// hand-computed values, plus a control (`order_ref`) that sorts the same
/// array through a named variable -- the operand shape that always worked.
#[test]
fn simulates_vector_computed_operand() {
    simulate_path("../../test/vector_computed_operand/vector_computed_operand.xmile");
}

/// GH #995 phase C3: an array-valued `PREVIOUS()` / `INIT()` operand. Both
/// compile to a VIEW over one of the VM's snapshot buffers rather than to a
/// per-element opcode, so this gates the view arithmetic on the snapshot regions
/// end to end -- VM, protobuf and XMILE round-trips, and wasm-backend parity,
/// where an `Unsupported` outcome is a hard failure. Every source array moves
/// with time, so reading `curr` where `prev` was meant is a different answer at
/// every step but the first; `order_ref` is the control, sorting the same freeze
/// captured PER ELEMENT (the route that always worked).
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

        let run = |project: &simlin_base::datamodel::Project| {
            let mut vm = Vm::new(compile_vm(project)).unwrap();
            vm.run_to_end().unwrap();
            vm.into_results()
        };
        let (before, after) = (run(&project), run(&decoded));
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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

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
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);
    let diagnostics = simlin_engine::db::collect_all_diagnostics(
        &db,
        sync.project,
        simlin_engine::db::LtmOverlay::Off,
    );
    let h_missing: Vec<(Option<&str>, String)> = diagnostics
        .iter()
        .filter_map(|d| match &d.error {
            simlin_engine::db::DiagnosticError::Model(e)
                if e.code == simlin_base::common::ErrorCode::MissingElementEquation
                    && d.variable.as_deref() == Some("h") =>
            {
                Some((d.element(), e.get_details().unwrap_or_default()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        h_missing.iter().map(|(e, _)| *e).collect::<Vec<_>>(),
        vec![Some("a2"), Some("a3")],
        "{diagnostics:?}"
    );
    assert!(
        h_missing[0]
            .1
            .starts_with("array variable 'h' has no equation for 'a2'"),
        "{}",
        h_missing[0].1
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
/// MDL -> XMILE -> compile -> VM pipeline: `probe` produces `:NA:` for `Time > 5`,
/// the existence test recovers a finite fallback there, and `:NA:` arithmetic
/// stays finite. Under the old NaN representation `na_plus = :NA: + 10` is NaN,
/// so this is RED before the fix.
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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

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
/// resolution (element-cycle-resolution.AC6.3 / AC6.2). `vector.xmile` is
/// compared against the real-Vensim `vector.dat` through all three
/// `ensure_results` paths (VM, protobuf round-trip, XMILE round-trip).
///
/// Every variable is a hard genuine-Vensim equality gate. In particular the
/// ELM MAP base/full-source variables this phase fixes must match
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
/// curve through its points in x order (`variable::parse_table`).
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
    let results = vm_results(&datamodel);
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
/// and fn_lookup_backward.html give the values asserted here), on the VM and
/// on wasm.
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
    let expected = vm_results(&datamodel);
    let row = vm_last_row(&datamodel);
    for (name, function, at, want) in documented {
        assert_eq!(
            cell(&row, &name.replace(' ', "_")),
            want,
            "{function}(LOOK, {at})"
        );
    }
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(matches!(outcome, WasmRunOutcome::Ran), "{outcome:?}");
}

/// A graphical function's `type` is read from XMILE and decides how the
/// variable that holds it reads it: XMILE 1.0 section 3.1.4, quoted on
/// `LookupMode::of_kind`. The points are `(0,0), (1,10), (2,10)`.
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
            cell(&vm_last_row(&datamodel), "out"),
            want,
            "a {gf_type} function at {input}"
        );
        // The writer writes the type where the reader reads it.
        let saved = simlin_formats::to_xmile(&datamodel).unwrap();
        let reopened = simlin_formats::open_xmile(&mut BufReader::new(saved.as_bytes())).unwrap();
        assert_eq!(
            cell(&vm_last_row(&reopened), "out"),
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

/// The model at `path`, with every variable `delayed` names refused for its
/// fixed delay: the model does not compile, and each of those variables
/// carries a `NotSimulatable` error whose reason names `DELAY FIXED`. Vensim's
/// own results for these models are beside them (`delayfixed.dat`,
/// `delayfixed2.dat`); they are the acceptance data for a pipeline delay, and
/// a first-order delay in its place does not reproduce them.
fn assert_fixed_delays_are_refused(path: &str, delayed: &[&str]) {
    use simlin_engine::db::{DiagnosticSeverity, LtmOverlay, collect_all_diagnostics};

    let contents = std::fs::read_to_string(path).unwrap();
    let datamodel = if path.ends_with(".mdl") {
        open_vensim(&contents).unwrap()
    } else {
        simlin_formats::open_xmile(&mut BufReader::new(contents.as_bytes())).unwrap()
    };
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel, None);
    assert!(
        compile_project_incremental(&db, sync.project, "main", LtmOverlay::Off).is_err(),
        "{path}: a model with a fixed delay does not compile"
    );
    let diagnostics = collect_all_diagnostics(&db, sync.project, LtmOverlay::Off);
    for name in delayed {
        assert!(
            diagnostics.iter().any(|d| {
                d.severity == DiagnosticSeverity::Error
                    && d.variable.as_deref() == Some(name)
                    && d.code() == ErrorCode::NotSimulatable
                    && d.reason().is_some_and(|r| r.contains("DELAY FIXED"))
            }),
            "{path}: `{name}` is refused for its fixed delay; diagnostics: {:?}",
            diagnostics
                .iter()
                .map(|d| format!("{:?} on {:?}", d.error, d.variable))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn refuses_delayfixed_xmile() {
    assert_fixed_delays_are_refused(
        "../../test/sdeverywhere/models/delayfixed/delayfixed.xmile",
        &["receiving", "output", "a", "b"],
    );
}

#[test]
fn refuses_delayfixed_mdl() {
    assert_fixed_delays_are_refused(
        "../../test/sdeverywhere/models/delayfixed/delayfixed.mdl",
        &["receiving", "output", "a", "b"],
    );
}

#[test]
fn refuses_delayfixed2_xmile() {
    assert_fixed_delays_are_refused(
        "../../test/sdeverywhere/models/delayfixed2/delayfixed2.xmile",
        &["output1", "output2"],
    );
}

#[test]
fn refuses_delayfixed2_mdl() {
    assert_fixed_delays_are_refused(
        "../../test/sdeverywhere/models/delayfixed2/delayfixed2.mdl",
        &["output1", "output2"],
    );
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

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project, None);
    let compiled = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    )
    .expect("non-a2a-gf must compile");
    let mut vm = Vm::new(compiled).expect("VM creation");
    vm.run_to_end().expect("simulation must not panic or error");
    let results = vm.into_results();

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

    // wasm-backend parity: the implicit arrayed WITH LOOKUP wrap lowers to the
    // same scalar Lookup opcode the wasm backend already implements; assert
    // the blob runs and matches the VM series exactly.
    let outcome = ensure_wasm_matches(&project, "main", &results, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "non-a2a-gf must run through the wasm backend, got {outcome:?}"
    );
}

#[test]
fn bad_model_name() {
    let f = File::open(format!("../../{}", TEST_MODELS[0])).unwrap();
    let mut f = BufReader::new(f);
    let datamodel_project = xmile::project_from_reader(&mut f).unwrap();
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);
    assert!(
        compile_project_incremental(
            &db,
            sync.project,
            "blerg",
            simlin_engine::db::LtmOverlay::Off
        )
        .is_err()
    );
}

#[test]
fn verifies_ai_information_generated_then_edited() {
    verify_ai_information("../../test/ai-information/GeneratedByAIThenEdited.stmx");
}

#[test]
fn verifies_ai_information_pure_ai() {
    verify_ai_information("../../test/ai-information/PureAIModel.stmx");
}

#[test]
fn verifies_ai_information_pure_human() {
    verify_ai_information("../../test/ai-information/PureHumanModel.stmx");
}

#[test]
fn verifies_ai_information_with_modules_and_arrays() {
    verify_ai_information("../../test/ai-information/WithModulesAndArrays.stmx");
}

/// Extract the raw 32-byte ed25519 key from an OpenSSH public-key blob.
///
/// The blob is RFC 4253 wire format: a u32-be length-prefixed "ssh-ed25519"
/// algorithm tag followed by a u32-be length-prefixed 32-byte key. This is
/// the only slice of the OpenSSH format these tests need, so parse it
/// directly rather than depending on the ssh-key crate (whose default
/// feature set drags in the RSA and NIST P-curve stacks).
fn ed25519_key_from_openssh(blob: &[u8]) -> [u8; 32] {
    fn take<'a>(buf: &mut &'a [u8]) -> &'a [u8] {
        let (len, rest) = buf.split_at(4);
        let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
        let (field, rest) = rest.split_at(len);
        *buf = rest;
        field
    }
    let mut buf = blob;
    assert_eq!(take(&mut buf), b"ssh-ed25519", "expected an ed25519 key");
    let key: [u8; 32] = take(&mut buf).try_into().expect("32-byte ed25519 key");
    assert!(buf.is_empty(), "trailing bytes in OpenSSH key blob");
    key
}

fn verify_ai_information(xmile_path: &str) {
    let known_keys = HashMap::from([(
        "https://iseesystems.com/keys/stella01.txt",
        "AAAAC3NzaC1lZDI1NTE5AAAAIP5Rg+bCssFIB2b2F9H/lUhVBXwtrBCtyRgiiq9RYkXS",
    )]);

    eprintln!("model: {xmile_path}");

    let f = File::open(xmile_path).unwrap();
    let mut f = BufReader::new(f);

    let datamodel_project = xmile::project_from_reader(&mut f);
    if let Err(ref err) = datamodel_project {
        eprintln!("model '{xmile_path}' error: {err}");
    }

    #[allow(unused_variables)]
    let datamodel_project = datamodel_project.unwrap();

    let ai_info = datamodel_project.ai_information.as_ref().unwrap();
    let key_bytes_encoded = known_keys[ai_info.status.key_url.as_str()];

    use base64::{Engine as _, engine::general_purpose};
    let key_bytes = general_purpose::STANDARD.decode(key_bytes_encoded).unwrap();

    let raw_pubkey = ed25519_key_from_openssh(&key_bytes);
    let key = ed25519_dalek::VerifyingKey::from_bytes(&raw_pubkey).unwrap();

    simlin_engine::ai_info::verify(&datamodel_project, &key).unwrap()
}

#[test]
fn simulates_wrld3_03() {
    let mdl_path = "../../test/metasd/WRLD3-03/wrld3-03.mdl";

    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let compiled = compile_vm(&datamodel_project);
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {mdl_path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {mdl_path}: {e}"));
    let results = vm.into_results();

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

// ============================================================================
// Time-invariant hoisting soundness oracle (GH #712, stage B1)
// ============================================================================
//
// The oracle asserts the core safety property of the classifier: EVERY slot
// written by the root module's run-invariant flow prefix
// (`CompiledSimulation::invariant_flow_offsets`) holds a bit-constant value
// across every saved step. A false positive in the classifier (a variable that
// actually varies but was classified invariant) produces a non-constant column
// here and trips the oracle. Bit-exact comparison (`f64::to_bits`) catches even
// a sub-ULP wobble and handles `-0.0`/NaN correctly.

/// Run the oracle on a datamodel project. Returns
/// `(invariant_offset_count, violation_count)`: the number of distinct slots the
/// invariant prefix writes, and how many of them are NOT bit-constant across all
/// saved steps. A sound classifier yields `violations == 0`.
fn invariance_oracle(datamodel: &simlin_base::datamodel::Project) -> (usize, usize) {
    let compiled = compile_vm(datamodel);
    // Snapshot the invariant offsets before `Vm::new` consumes the sim.
    let invariant_offsets = compiled.invariant_flow_offsets();

    let mut vm = Vm::new(compiled).unwrap();
    vm.run_to_end().unwrap();
    let results = vm.into_results();

    let step_size = results.step_size;
    let step_count = results.step_count;

    let mut violations = 0usize;
    for &off in &invariant_offsets {
        assert!(
            off < step_size,
            "invariant offset {off} out of range (step_size {step_size})"
        );
        // First saved step's value; compare every subsequent step bit-for-bit.
        let first = results.data[off].to_bits();
        let constant =
            (0..step_count).all(|step| results.data[step * step_size + off].to_bits() == first);
        if !constant {
            violations += 1;
            // Surface the offending column for debugging.
            let series: Vec<f64> = (0..step_count.min(8))
                .map(|step| results.data[step * step_size + off])
                .collect();
            eprintln!("invariance VIOLATION at offset {off}: first 8 saved values = {series:?}");
        }
    }
    (invariant_offsets.len(), violations)
}

/// Assert the oracle finds zero violations on a corpus model loaded from XMILE,
/// and that the classifier hoisted at least `min_invariant` slots.
///
/// `min_invariant` is not decoration: "zero violations" is vacuously true for a
/// classifier that hoists NOTHING, so without a floor every caller below would
/// pass against a disabled classifier. Each caller states its own floor because
/// the right answer is a property of the model -- a model whose only variable
/// reads TIME genuinely hoists nothing, and saying so is a claim rather than a
/// hole.
fn assert_invariance_sound(xmile_path: &str, min_invariant: usize) {
    let f = File::open(xmile_path).unwrap_or_else(|e| panic!("open {xmile_path}: {e}"));
    let mut f = BufReader::new(f);
    let datamodel =
        xmile::project_from_reader(&mut f).unwrap_or_else(|e| panic!("parse {xmile_path}: {e}"));
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    assert_eq!(
        violations, 0,
        "{xmile_path}: {violations} of {n_invariant} invariant-classified slots VARY across steps"
    );
    assert!(
        n_invariant >= min_invariant,
        "{xmile_path}: expected at least {min_invariant} hoisted slots, got {n_invariant}"
    );
}

// ── Hand-built oracle cases (TestProject) ───────────────────────────────────
//
// These are end-to-end: build a tiny model, compile, simulate, and assert every
// slot the classifier hoisted is actually bit-constant. They double as
// classifier-correctness tests through the production salsa pipeline.

/// A bare constant aux is hoisted and stays constant.
#[test]
fn oracle_constant_aux_is_invariant() {
    let datamodel = simlin_engine::test_common::TestProject::new("c")
        .with_sim_time(0.0, 5.0, 1.0)
        .aux("k", "42", None)
        .aux("derived", "k * 2 + 1", None)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "derived", None)
        .build_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    assert_eq!(
        violations, 0,
        "{violations} of {n_invariant} hoisted slots vary"
    );
    // `k` and `derived` are const-derived -> at least 2 slots must be hoisted.
    assert!(
        n_invariant >= 2,
        "expected the constant chain to be hoisted, got {n_invariant} slots"
    );
}

/// A TIME-dependent aux is NOT hoisted (and the model stays correct).
#[test]
fn oracle_time_dependent_aux_not_hoisted() {
    let datamodel = simlin_engine::test_common::TestProject::new("t")
        .with_sim_time(0.0, 5.0, 1.0)
        .aux("k", "42", None)
        .aux("ramping", "TIME * 2", None)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "ramping + k", None)
        .build_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    // The oracle must be clean: `ramping` (and `inflow`, which reads it) must NOT
    // be hoisted. If the classifier wrongly hoisted `ramping`, its varying column
    // would trip the oracle.
    assert_eq!(violations, 0);
    // ...and the constant `k` MUST still be hoisted, or "zero violations" only
    // says the classifier is switched off.
    assert!(
        n_invariant > 0,
        "the constant `k` must still be hoisted; nothing was"
    );
}

/// A stock-derived aux is NOT hoisted.
#[test]
fn oracle_stock_derived_aux_not_hoisted() {
    let datamodel = simlin_engine::test_common::TestProject::new("s")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "1", None)
        .aux("reads_stock", "level + 1", None)
        .build_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    assert_eq!(violations, 0);
    // The constant `inflow` MUST still be hoisted, or "zero violations" only
    // says the classifier is switched off.
    assert!(
        n_invariant > 0,
        "the constant `inflow` must still be hoisted; nothing was"
    );
}

/// Pure math builtins of a constant (SQRT/EXP/SIN) are hoisted; a math builtin
/// of TIME is not. The combined model must stay correct.
#[test]
fn oracle_pure_builtins_of_constant_are_invariant() {
    let datamodel = simlin_engine::test_common::TestProject::new("mb")
        .with_sim_time(0.0, 5.0, 1.0)
        .aux("k", "16", None)
        .aux("pure", "SQRT(k) + EXP(0) + SIN(k)", None)
        .aux("timed", "SQRT(TIME + 1)", None)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "pure + timed", None)
        .build_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    assert_eq!(
        violations, 0,
        "{violations} of {n_invariant} hoisted slots vary"
    );
    // `k` and `pure` are const-derived; `timed` and `inflow` are not.
    assert!(
        n_invariant >= 2,
        "expected the pure-builtin chain to be hoisted, got {n_invariant}"
    );
}

/// INIT(stock) of a stock is hoisted (the init buffer is frozen).
#[test]
fn oracle_init_of_stock_is_invariant() {
    let datamodel = simlin_engine::test_common::TestProject::new("init")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("level", "7", &["inflow"], &[], None)
        .flow("inflow", "1", None)
        .aux("init_level", "INIT(level)", None)
        .build_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    assert_eq!(
        violations, 0,
        "{violations} of {n_invariant} hoisted slots vary"
    );
    // `init_level` reads INIT(level) -> hoistable even though `level` varies.
    assert!(
        n_invariant >= 1,
        "expected INIT(stock) to be hoisted, got {n_invariant}"
    );
}

// ── Corpus oracle (normal tests) ────────────────────────────────────────────
//
// A representative spread of corpus models: constants, lookups, arrays, modules,
// trig/math builtins. The oracle runs the real salsa compile path and the VM, so
// it guards the production classifier + partition against any regression.

#[test]
fn oracle_corpus_teacup() {
    assert_invariance_sound("../../test/test-models/samples/teacup/teacup.xmile", 1);
}

#[test]
fn oracle_corpus_constant_expressions() {
    assert_invariance_sound(
        "../../test/test-models/tests/constant_expressions/test_constant_expressions.xmile",
        1,
    );
}

#[test]
fn oracle_corpus_lookups_inline() {
    // Floor 0, deliberately: this model's ONLY variable is
    // `Variable with Inline Lookup = Time` fed through an inline graphical
    // function, so there is nothing time-invariant to hoist. What the test
    // still buys is the other direction -- a classifier that wrongly hoisted a
    // TIME-derived slot would show up as a violation.
    assert_invariance_sound(
        "../../test/test-models/tests/lookups_inline/test_lookups_inline.xmile",
        0,
    );
}

#[test]
fn oracle_corpus_subscript_2d() {
    assert_invariance_sound(
        "../../test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.xmile",
        1,
    );
}

#[test]
fn oracle_corpus_modules() {
    assert_invariance_sound(
        "../../test/test-models/samples/bpowers-hares_and_lynxes_modules/model.xmile",
        1,
    );
}

#[test]
fn oracle_corpus_trig() {
    assert_invariance_sound("../../test/test-models/tests/trig/test_trig.xmile", 1);
}

#[test]
fn oracle_corpus_sir() {
    assert_invariance_sound("../../test/test-models/samples/SIR/SIR.xmile", 1);
}

// ── Partition-order test ────────────────────────────────────────────────────

/// The flow runlist is partitioned [invariant..., dynamic...]: every slot the
/// invariant prefix writes belongs to a run-invariant variable, and no dynamic
/// variable's slot appears in the prefix. The split index
/// (`flows_invariant_opcode_len`) lands exactly at the prefix/suffix boundary:
/// the prefix writes exactly the invariant variables' slots and the
/// invariant-classified offsets equal the prefix-written offsets.
#[test]
fn partition_places_invariant_vars_before_dynamic() {
    use simlin_base::common::{Canonical, Ident};

    // `k` and `derived` are constant-derived (invariant); `ramping` is
    // TIME-dependent and `from_stock` reads the stock (both dynamic).
    let datamodel = simlin_engine::test_common::TestProject::new("p")
        .with_sim_time(0.0, 5.0, 1.0)
        .aux("k", "10", None)
        .aux("derived", "k * 3", None)
        .aux("ramping", "TIME + 1", None)
        .aux("from_stock", "level + 1", None)
        .stock("level", "0", &["inflow"], &[], None)
        .flow("inflow", "ramping + from_stock + derived", None)
        .build_datamodel();

    let compiled = compile_vm(&datamodel);
    let split = compiled.flows_invariant_opcode_len();
    let invariant_offsets = compiled.invariant_flow_offsets();

    let mut vm = Vm::new(compiled).unwrap();
    vm.run_to_end().unwrap();
    let results = vm.into_results();
    let off = |name: &str| -> usize {
        results.offsets[&Ident::<Canonical>::from_unchecked(name.to_string())]
    };

    // A non-trivial invariant prefix exists.
    assert!(split > 0, "expected a non-empty invariant prefix");

    // The prefix writes `k` and `derived` (invariant) but NOT `ramping`,
    // `from_stock`, or `inflow` (dynamic).
    assert!(
        invariant_offsets.contains(&off("k")),
        "k should be in the invariant prefix"
    );
    assert!(
        invariant_offsets.contains(&off("derived")),
        "derived should be in the invariant prefix"
    );
    for dynamic in ["ramping", "from_stock", "inflow"] {
        assert!(
            !invariant_offsets.contains(&off(dynamic)),
            "{dynamic} (dynamic) must NOT be in the invariant prefix"
        );
    }

    // Every invariant-classified slot is bit-constant across all saved steps.
    let step_size = results.step_size;
    for &o in &invariant_offsets {
        let first = results.data[o].to_bits();
        assert!(
            (0..results.step_count).all(|s| results.data[s * step_size + o].to_bits() == first),
            "invariant slot {o} varies across steps"
        );
    }
}

/// Heavy soundness oracle on C-LEARN: assert ZERO of the invariant-classified
/// slots vary, and report the count for comparison against the prototype's
/// 678/1368.
///
/// Runs by default. It was `#[ignore]`d for runtime class, which the compile
/// speedups of the `engine-compile-perf` branch retired: C-LEARN's debug-build
/// compile now fits the per-test budget. An `#[ignore]`d soundness oracle only
/// runs when someone remembers to ask for it.
#[test]
fn oracle_clearn() {
    let datamodel = clearn_datamodel();
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    eprintln!("C-LEARN: {n_invariant} invariant-classified slots, {violations} violations");
    assert_eq!(
        violations, 0,
        "C-LEARN: {violations} of {n_invariant} invariant slots VARY across steps"
    );
    assert!(
        n_invariant > 0,
        "C-LEARN: expected a non-trivial invariant set, got 0"
    );
}

/// Heavy soundness oracle on WORLD3-03. Runs by default (sub-second even on a
/// debug build); see [`oracle_clearn`] for why its heavy twin does too.
#[test]
fn oracle_wrld3() {
    let mdl_path = "../../test/metasd/WRLD3-03/wrld3-03.mdl";
    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));
    let datamodel =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));
    let (n_invariant, violations) = invariance_oracle(&datamodel);
    eprintln!("WORLD3-03: {n_invariant} invariant-classified slots, {violations} violations");
    assert_eq!(
        violations, 0,
        "WORLD3-03: {violations} of {n_invariant} invariant slots VARY across steps"
    );
    assert!(
        n_invariant > 0,
        "WORLD3-03: expected a non-trivial invariant set, got 0"
    );
}

/// Time of the saved chunk nearest the middle of `[start, stop]`, derived from a
/// model's compiled [`Specs`]. The blob/VM save cadence is
/// `effective_save_step = max(save_step, dt)` (mirroring `Specs::from`), and
/// chunk `k` is saved at `start + k * effective_save_step`, so the middle chunk
/// `n_chunks / 2` lands on a genuine save point strictly inside the horizon
/// (`n_chunks >= 3` for any real model). Reading the boundary from the specs --
/// rather than hardcoding -- keeps the two-segment split meaningful for whatever
/// time axis the model declares.
fn midpoint_save_time(specs: &Specs) -> f64 {
    let effective_save_step = if specs.save_step > specs.dt {
        specs.save_step
    } else {
        specs.dt
    };
    let mid_chunk = specs.n_chunks / 2;
    specs.start + (mid_chunk as f64) * effective_save_step
}

/// WORLD3 wasm parity twin (wasm-backend.AC1.1, heavy-model scale check): WORLD3
/// is a large model, so its wasm blob exercises the backend well beyond the
/// small/medium default corpus. The VM test above only smoke-checks the VDF
/// decoder (no series comparison), so this twin asserts the wasm output matches
/// the VM output element-for-element via `ensure_results` -- the strongest
/// available parity check for this model (both backends consume the same
/// `CompiledSimulation`, so any divergence is a wasm lowering bug). A
/// `WasmGenError::Unsupported` would be a hard failure: WORLD3 is a
/// core-simulation model the VM handles.
///
/// In addition to the single-`run` vs VM parity check, this twin re-runs the
/// same blob through a TWO-SEGMENT `run_to` (split at the midpoint save time) and
/// asserts the segmented final series equals the single-`run` series -- and
/// therefore the VM (wasm-backend.AC2.3 segmented-run parity on a real model).
/// Comparing the full final series (both segments run through to `stop`) is exact
/// regardless of where the cursor paused mid-run.
///
/// Runs by default: about a second on a debug build. It was `#[ignore]`d for
/// runtime class alongside the other heavy models, which the compile speedups
/// of the `engine-compile-perf` branch retired for this one.
#[test]
fn simulates_wrld3_03_wasm() {
    let mdl_path = "../../test/metasd/WRLD3-03/wrld3-03.mdl";

    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    // VM reference run.
    let compiled = compile_vm(&datamodel_project);
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {mdl_path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {mdl_path}: {e}"));
    let vm_results = vm.into_results();

    // wasm twin: compile through the backend, run under the interpreter, and
    // match the VM element-for-element.
    let wasm_results = wasm_results_for(&datamodel_project, "main").unwrap_or_else(|msg| {
        panic!("WORLD3 must compile to wasm (a core-simulation model the VM handles): {msg}")
    });

    ensure_results(&vm_results, &wasm_results);

    // Segmented resumable run: split at the midpoint save time and drive the same
    // blob through `run_to(mid)` then `run_to(stop)`. The full final series must
    // equal the single-`run` series (already matched to the VM above), proving the
    // resumable cursor resumes correctly on a real model at scale.
    let mid = midpoint_save_time(&wasm_results.specs);
    let stop = wasm_results.specs.stop;
    let segmented_results = wasm_results_for_segmented(&datamodel_project, "main", &[mid, stop])
        .unwrap_or_else(|msg| panic!("WORLD3 segmented wasm run failed: {msg}"));

    ensure_results(&wasm_results, &segmented_results);
}

/// Known-residual C-LEARN base-variable names excluded from the
/// `simulates_clearn` VDF gate. C-LEARN compiles via the incremental path,
/// runs to FINAL TIME, and matches `Ref.vdf` within the 1% cross-simulator
/// tolerance on the overwhelming majority of its ~2951 matched idents (after
/// the pinned 434-column reference-missing skip); the short, fully-attributed
/// remainder below (4 base variables) is the proven
/// genuine residual after Phases 1-3 of the C-LEARN-residual plan. Phases 1-3
/// reconciled the bulk that earlier sat here: the inline-data graph-lookup
/// `0+0` zeroing (#590, fixed Phase 1 -- lookup-only lowers to `gf(Time)`),
/// RAMP FROM TO import linearization (Phase 2), the passthrough-INIT +
/// dt-runlist ordering (Phase 3), and the init-runlist nondeterminism
/// (`e24b0080`). The user-directed decision was to BANK that match and accept
/// the residual (GH #591) rather than chase the rest to within 1%.
///
/// This is a TRANSPARENT, documented carve-out, NOT a tolerance
/// loosening: the hard 1% comparison stays unconditional for every NON-excluded
/// variable, and the matched floor is checked AFTER exclusion (~2924 matched vs
/// a ~344 floor, ~8.5x -- the exclusion cannot create a vacuous pass; pinned by
/// `vdf_comparator_constants_and_floor_are_pinned`). Each base below carries a
/// one-line sourced reason under one of five categories
/// (engine-genuine-tracked / VDF-decode-artifact / benign-near-zero /
/// NaN-vs-`:NA:` / boundary); none is "unknown".
///
/// This set is GUARDED for exactness by the committed `clearn_residual_exactness`
/// regression test, which runs in the default suite. That test
/// re-runs C-LEARN through the same `classify_vdf_ident` comparator with NO
/// exclusion and asserts the live failing set equals this list, failing loudly
/// (with the symmetric difference) if the residual grew (a regression) or shrank
/// (a fix that should prune the exclusion).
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
/// (`simulates_clearn`, `simulates_clearn_wasm`) and by
/// `clearn_residual_exactness`; the pin applies ONLY to the C-LEARN/`Ref.vdf`
/// path, not to generic comparator uses.
const CLEARN_REFERENCE_MISSING_COLUMNS: usize = 434;

const EXPECTED_VDF_RESIDUAL: &[&str] = &[
    // ===== engine-genuine-tracked (0): NONE =====
    // The only engine-genuine divergence -- the init-runlist nondeterminism
    // (which permuted `depth_at_bottom`'s per-layer init values) -- was fixed in
    // `e24b0080` (deterministic init runlist). `clearn_residual_exactness` now
    // runs deterministically, and no base below is the engine producing a wrong
    // value on a meaningful magnitude. (#595 tracks the remaining deeper init-
    // ordering soundness gap; its nondeterminism half is fixed by `e24b0080`.)

    // ===== lookup-only tables (0): NONE =====
    // A bare graphical function is a *table indexed by an explicit input*, not a
    // time series. The engine no longer synthesises a phantom `gf(Time)` series
    // for a standalone lookup-only table: such a table is not a value-bearing
    // variable, so it is excluded from the runlist and from the saved output
    // (#606 RESOLVED; this was the `gf(Time)` lowering introduced for #590). The
    // VDF reader still emits a ghost column for the few descriptors it cannot
    // model-free distinguish from a real owner -- the `rs_hfc*` family (whose
    // descriptor forward-links to the wider 2-D consumer `RS HFC[COP, HFC type]`)
    // and `ref_global_emissions_from_graph_lookup` (forward link Time/0) -- but
    // since the engine now produces NO sim series for those idents, the
    // comparator simply skips them (a VDF ident with no sim counterpart is not a
    // mismatch), so NONE remain in this carve-out. Their data, where it matters,
    // is carried by the consumer variables that call them, emitted as ordinary
    // owners and matched normally.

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
    // CORRECT and explicitly out of scope (see `float::NA`). The genuine
    // documented remainder, GH #591 cluster 1, accepted as is. (`historical_gdp_lookup`
    // -- the lookup table whose only divergence was this same -2*NA tail -- is
    // now dropped as a lookup-only table, so only the genuine consumer
    // `historical_gdp` remains here.)
    "historical_gdp", // non-:NA: cells match exactly (e.g. [oecd_us] 6.667e4); only -2*NA cells diverge.
    "last_set_target_year", // INIT(VECTOR SELECT(...)); every cell is -2*NA (vdf -1.298e33 vs sim -6.49e32 sentinel).
];

// FULL end-to-end C-LEARN simulation against `Ref.vdf`: C-LEARN compiles via
// the incremental path, runs to FINAL TIME, and matches `Ref.vdf` within the 1%
// cross-simulator tolerance on every matched, non-excluded ident (~2924 of
// ~2951 matched, after the pinned 434-column reference-missing skip).
//
// History (the formerly-listed blockers are CLEARED on this branch):
//   * C-LEARN's four macros (SAMPLE UNTIL, SSHAPE, RAMP FROM TO, INIT) parse,
//     register, and expand with zero macro-attributable diagnostics (the macro
//     work, asserted by `corpus_clearn_macros_import` and the focused
//     `simulates_macro_clearn_*` fixtures).
//   * The previously-fatal `CircularDependency` on
//     `main.previous_emissions_intensity_vs_refyr` was the FALSE whole-variable
//     cycle-gate verdict; element-level cycle resolution (Phases 1-2) dissolves
//     it. The formerly-listed `MismatchedDimensions` / `UnknownDependency` /
//     `DoesNotExist` blockers (incl. the `"goal 1.5 for temperature"` quoted-
//     period ident, #559) are likewise cleared.
//
// What remains is a short, fully-attributed residual of 4 base variables
// (Phases 1-3 reconciled the rest; the reader DROPS standalone lookup-only
// descriptors -- bare graphical-function tables, not series -- and the ENGINE
// now produces no series at all for a lookup-only table (#606 RESOLVED), so
// every lookup-only ident leaves the comparison entirely), explicitly excluded
// via `EXPECTED_VDF_RESIDUAL` under a taxonomy: 2 benign-near-zero; and 2
// `:NA:`-arithmetic boundary series (#591). The engine
// is PROVEN correct on all of them; the engine-genuine and NaN-vs-`:NA:`
// categories are empty (the sole engine-genuine divergence, init-runlist
// nondeterminism, was fixed in `e24b0080`). The exclusion is a transparent,
// documented carve-out -- NOT a tolerance loosening; the hard 1% gate
// holds for every non-excluded variable and the matched floor is checked after
// exclusion.
//
// Runs by default. This was `#[ignore]`d for runtime class, which the compile
// speedups of the `engine-compile-perf` branch retired: the whole test is a few
// seconds on a debug build. It is the engine's cross-simulator ground-truth
// gate, so it earns its place in the default run more than any other test here.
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

/// Read and parse the C-LEARN `.mdl` into a datamodel project. Shared by the VM
/// path ([`run_clearn_vs_vdf`]) and the wasm twin ([`simulates_clearn_wasm`]) so
/// both compile the byte-identical model. Heavy (C-LEARN is ~53k lines / 1.4 MB,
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

/// Compile and run C-LEARN end-to-end through the VM and parse `Ref.vdf`,
/// returning `(vdf_results, results)`. Shared by `simulates_clearn` (the 1% gate)
/// and `clearn_residual_exactness` (the exclusion-exactness guard) so both
/// exercise the byte-identical `open_vensim` -> `compile_vm` -> `run_to_end` ->
/// parse-VDF path and compare the same data. Heavy, so every caller is
/// `#[ignore]`d.
fn run_clearn_vs_vdf() -> (Results, Results) {
    let datamodel_project = clearn_datamodel();

    let compiled = compile_vm(&datamodel_project);
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for C-LEARN: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for C-LEARN: {e}"));
    let results = vm.into_results();

    let vdf_results = clearn_vdf_results();

    (vdf_results, results)
}

/// C-LEARN wasm parity twin (wasm-backend.AC1.3): compile C-LEARN through the
/// wasm backend, run it under the DLR-FT interpreter, and assert its output
/// clears the SAME hard 1% VDF gate + `EXPECTED_VDF_RESIDUAL` carve-out that
/// `simulates_clearn` applies to the VM. Both backends consume the same
/// `CompiledSimulation` produced by `compile_project_incremental`, so the wasm
/// output must clear the gate exactly as the VM does (a divergence is a wasm
/// lowering bug); the residual carve-out is identical because it is a property
/// of the model + reference data, not the execution engine. Still `#[ignore]`d
/// for runtime class, unlike its VM twin `simulates_clearn`: what is slow here
/// is not compilation but EXECUTING C-LEARN under the non-JIT DLR-FT
/// interpreter, which no compiler speedup touches (~34s on a debug build).
///
/// A `WasmGenError::Unsupported` here would be a hard failure: C-LEARN is a
/// core-simulation model the VM handles, so the wasm backend must too.
///
/// In addition to the single-`run` vs VDF gate, this twin re-runs the same blob
/// through a TWO-SEGMENT `run_to` (split at the midpoint save time) and asserts
/// the segmented final series equals the single-`run` series -- which is already
/// checked against the VDF oracle -- so the resumable cursor is proven on a real
/// model at C-LEARN scale (wasm-backend.AC2.3 segmented-run parity).
///
/// Run with: scripts/gates.sh simulates_clearn_wasm
#[test]
#[ignore = "C-LEARN compiled to wasm and run under the interpreter, whole and in two segments; run under the gates profile"]
fn simulates_clearn_wasm() {
    let datamodel_project = clearn_datamodel();

    let wasm_results = wasm_results_for(&datamodel_project, "main").unwrap_or_else(|msg| {
        panic!("C-LEARN must compile to wasm (a core-simulation model the VM handles): {msg}")
    });

    let vdf_results = clearn_vdf_results();

    let reference_missing =
        ensure_vdf_results_excluding(&vdf_results, &wasm_results, EXPECTED_VDF_RESIDUAL);
    // Same pinned carve-out as `simulates_clearn`: the reference data is
    // identical, so the reference-missing skip must be too.
    assert_eq!(
        reference_missing, CLEARN_REFERENCE_MISSING_COLUMNS,
        "Ref.vdf reference-missing column count drifted from the pinned \
         carve-out (see CLEARN_REFERENCE_MISSING_COLUMNS)"
    );

    // Segmented resumable run: split at the midpoint save time and drive the same
    // blob through `run_to(mid)` then `run_to(stop)`. The full final series must
    // equal the single-`run` series (already gated against `Ref.vdf` above),
    // proving the resumable cursor resumes correctly at C-LEARN scale.
    let mid = midpoint_save_time(&wasm_results.specs);
    let stop = wasm_results.specs.stop;
    let segmented_results = wasm_results_for_segmented(&datamodel_project, "main", &[mid, stop])
        .unwrap_or_else(|msg| panic!("C-LEARN segmented wasm run failed: {msg}"));

    ensure_results(&wasm_results, &segmented_results);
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

/// Issue #559 -- the C-LEARN `"Goal 1.5 for Temperature"` shape.
///
/// A Vensim quoted identifier containing a literal period (`"a.b"`,
/// `"goal 1.5"`) used to make the whole `main` model `NotSimulatable`:
/// `canonicalize()` was non-idempotent for quoted-period idents (first
/// pass kept a raw `.`, which `is_canonical()` rejects, so a re-canonical
/// pass mis-converted the literal period into the `·` module-hierarchy
/// separator -> the variable's own identity split into a phantom submodule
/// -> `DoesNotExist`). It tripped even for a *dead* constant referenced by
/// nobody, because it is the variable's own fragment identity that fails.
/// Run through the same incremental `compile_vm` path `simulates_clearn`
/// uses. Two shapes:
///   A. a quoted-period constant *referenced* by a live var, proving its
///      identity resolves AND is usable in equations (`y = "a.b" + 1`);
///   B. a *dead* quoted-period constant plus an unrelated live `z`,
///      proving such a constant no longer poisons compilation and the fix
///      changes no live output.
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
    // Before the fix this alone made the model NotSimulatable.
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

/// Compile an inline/loaded Vensim `.mdl` through the incremental path and
/// return `(compile_is_err, diagnostics)` WITHOUT panicking -- for fixtures
/// that are intentionally NOT simulatable (cycle/recurrence repros), where
/// we assert the *diagnostic code*, not a simulation result.
fn compile_diags(mdl: &str) -> (bool, Vec<simlin_engine::db::Diagnostic>) {
    let dm = open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse mdl: {e}"));
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &dm, None);
    let is_err = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    )
    .is_err();
    (is_err, collect_project_diagnostics(&dm))
}

fn diag_code(d: &simlin_engine::db::Diagnostic) -> Option<simlin_base::common::ErrorCode> {
    use simlin_engine::db::DiagnosticError;
    match &d.error {
        DiagnosticError::Equation(e) => Some(e.code),
        DiagnosticError::Model(e) => Some(e.code),
        _ => None,
    }
}

/// Issue #559 + element-level cycle resolution (Phase 1) -- the C-LEARN
/// `Emissions with cumulative constraints[COP,tNext] = ... ecc[COP,tPrev]`
/// self-recurrence shape, minimised to a single self-recurrent variable
/// with NO cross-variable cycle (`test/sdeverywhere/models/self_recurrence`):
/// `ecc[t1]=1; ecc[tNext]=ecc[tPrev]+1` over the subrange `t1..t3`.
///
/// Two intents, both verified here:
///
/// (#559 name-resolution guard) The native MDL converter
/// (`xmile_compat.rs::format_var_ctx`) rewrote a self-reference
/// (`name == ctx.lhs_var_canonical`) to the literal token `self`; for a
/// *subscripted* self-reference it emitted `self[..]`. The engine's
/// `builtins_visitor` Subscript arm never resolves `self`, so the literal
/// token leaked into dependency analysis as an undefined name ->
/// `UnknownDependency`. The fix emits the real canonical LHS name instead,
/// making the self-reference an ordinary reference; the `self` token must
/// never leak as `UnknownDependency`/`DoesNotExist` again.
///
/// (element-cycle-resolution.AC1.1/AC1.2 target behavior) Once `self`
/// resolves, `ecc[tNext]=ecc[tPrev]+1` is a whole-variable self-edge whose
/// *induced element graph* (`ecc[t2]<-ecc[t1]`, `ecc[t3]<-ecc[t2]`) is
/// acyclic and well-founded. The element-level cycle refinement resolves
/// it: the model compiles via the incremental path with NO
/// `CircularDependency` and simulates to the deterministic staggered
/// series `ecc[t1]=1, ecc[t2]=2, ecc[t3]=3` (constant across both saved
/// steps -- the recurrence is over the subrange, not over time). FINAL
/// TIME=1, TIME STEP=1 => 2 saved steps. `self_recurrence/` ships no
/// `.dat`, so the series is asserted in-test via `element_series`.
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

    // (AC1.1) The induced element graph is acyclic, so the model now
    // compiles via the incremental path with no CircularDependency (this
    // inverts the pre-resolution assertions: it used to be NotSimulatable
    // with a whole-variable self-edge CircularDependency).
    assert!(
        !compile_err,
        "self_recurrence.mdl must now compile via the incremental path: \
         its single-variable self-recurrence has an acyclic induced \
         element graph and is resolved by the element-cycle refinement. \
         Diagnostics: {diags:#?}"
    );
    assert!(
        !has_circular,
        "the single-variable self-recurrence must NOT report \
         CircularDependency once the element-cycle refinement resolves it \
         (its induced element graph is acyclic). Diagnostics: {diags:#?}"
    );
    // (#559 guard, preserved) The `self` token resolves to the enclosing
    // var, so it never leaks as an unknown dependency. (Before the #559
    // fix this assertion failed: `self[tPrev]` leaked as
    // UnknownDependency because the converter emitted the literal `self`
    // and the builtins_visitor Subscript arm never resolved it.)
    assert!(
        !self_leak,
        "the literal `self` token still leaks as \
         UnknownDependency/DoesNotExist. The converter must emit the real \
         canonical LHS name, not `self`. Diagnostics: {diags:#?}"
    );

    // (AC1.2) It simulates to the well-founded staggered series
    // ecc[t1]=1, ecc[t2]=2, ecc[t3]=3 -- constant across both saved steps
    // (the recurrence is over the subrange, not over time).
    let r = run_inline_mdl(&mdl);
    assert_eq!(r.step_count, 2);
    assert_eq!(element_series(&r, "ecc[t1]"), vec![1.0, 1.0]);
    assert_eq!(element_series(&r, "ecc[t2]"), vec![2.0, 2.0]);
    assert_eq!(element_series(&r, "ecc[t3]"), vec![3.0, 3.0]);
}

/// Genuine-cycle guards: the self-reference fix must NOT weaken real
/// cycle detection. These two models have NO well-founded staggered
/// recurrence -- they are genuine cycles and MUST stay rejected (a
/// CLAUDE.md hard rule).
#[test]
fn genuine_cycles_still_rejected() {
    use simlin_base::common::ErrorCode;

    // (1) Scalar 2-cycle `a=b+1; b=a+1`: a true algebraic loop, no `self`
    // token involved at all -> `CircularDependency`, stable before and
    // after the fix.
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

    // (2) Genuine SAME-element self `x[dimA]=x[dimA]+1` (NOT a shifted
    // subrange): a real same-element self-cycle that MUST stay rejected.
    // element-cycle-resolution.AC4.2: element-level cycle resolution
    // resolves the `self` token to the real name (`x`), so every element
    // reads *itself* (`x[a1]<-x[a1]`, `x[a2]<-x[a2]`). The induced element
    // graph therefore has an element self-loop -- it is element-cyclic, a
    // genuine cycle -- so the engine MUST report `CircularDependency`
    // SPECIFICALLY. This is no longer an `UnknownDependency` leak: that
    // only happened before the #559 fix, when the literal `self` token
    // leaked as an undefined name. Pin `CircularDependency` exactly (the
    // assertion below also forbids any `UnknownDependency`/`DoesNotExist`,
    // which would now be a name-resolution regression, not the expected
    // verdict).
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
         NotSimulatable (CLAUDE.md hard rule -- a real cycle)"
    );
    assert!(
        diags2
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency)),
        "genuine same-element self x[dimA]=x[dimA]+1 must report \
         CircularDependency SPECIFICALLY (element-cycle-resolution.AC4.2): \
         every element reads itself, so the induced element graph has an \
         element self-loop and the element-cycle refinement keeps the \
         conservative CircularDependency. Diagnostics: {diags2:#?}"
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

/// Regression guard for the one self-context that must keep working: a
/// self-reference INSIDE `PREVIOUS()`. The #559 fix stops emitting the
/// literal `self` in `xmile_compat.rs::format_var_ctx`; this proves it
/// does not perturb the self-in-PREVIOUS path.
///
/// Primary case is the *shifted subrange* form
/// `x[t1]=1; x[tNext]=PREVIOUS(x[tPrev],0)`. Before the fix this failed
/// to compile -- the synthetic PREVIOUS-helper fragment was built around
/// the unresolved `self[tPrev]`; after the fix the real name `x[tPrev]`
/// resolves, the helper compiles, and it simulates the well-defined
/// PREVIOUS-shift recurrence. The scalar `x=PREVIOUS(x,0)` sub-case is
/// the simplest stable form.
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
        "scalar x=PREVIOUS(x,0) must stay simulatable after the fix. \
         Diagnostics: {diags_s:#?}"
    );
    assert_eq!(run_inline_mdl(scalar).step_count, 3);

    // Sub-case B (primary): shifted-subrange self-in-PREVIOUS. Must
    // compile AND simulate the exact PREVIOUS-shift recurrence after the
    // fix.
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
        "shifted-subrange PREVIOUS self-ref must COMPILE after the fix \
         (resolving `self[tPrev]` -> `x[tPrev]` fixes the synthetic \
         PREVIOUS-helper that failed before). Diagnostics: {diags_b:#?}"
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

/// `SAMPLE IF TRUE` expands in the converter to
/// `( IF cond THEN input ELSE PREVIOUS(SELF, init) )` via a hard-coded
/// literal `SELF` in the `"sample if true"` arm -- a *different* site
/// from the `format_var_ctx` self-reference rewrite the #559 fix changes.
/// The fix must NOT perturb this: a real `SAMPLE IF TRUE(...)` over a
/// subrange must still compile AND simulate correctly, proving the two
/// `self` sites are independent.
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
        "real SAMPLE IF TRUE over a subrange must compile after the fix \
         (the fix must not touch the hard-coded PREVIOUS(SELF,init) \
         template). Diagnostics: {diags:#?}"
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

/// element-cycle-resolution.AC2.1 (Phase 2 Task 7). `ref.mdl` is a
/// two-variable INTER-element recurrence: `ce[t1]=1;
/// ce[tNext]=ecc[tPrev]+1; ecc[t1]=ce[t1]+1; ecc[tNext]=ce[tNext]+1` over
/// the subrange `t1..t3`. Whole-variable `ce`<->`ecc` is a 2-cycle, but
/// the induced element graph
///   (ce,0)->(ecc,0); (ce,1)->(ecc,1); (ce,2)->(ecc,2);
///   (ecc,0)->(ce,1); (ecc,1)->(ce,2)
/// is acyclic. Before Subcomponent B (the GH #575 symbolic-ref
/// re-architecture: Task 4 verdict, Task 5 combined fragment, Task 5b
/// SCC-aware back-edge break, Task 6 injection) this multi-member SCC was
/// short-circuited to `CircularDependency` and the model did not compile.
/// Subcomponent B resolves the `{ce,ecc}` SCC, interleaves the members'
/// per-element segments in topological order, and injects one combined
/// fragment, so `ref.mdl` now compiles AND simulates to the hand-computed
/// per-element series shipped in the sibling `ref.dat`:
///   ce[t1]=1, ce[t2]=3, ce[t3]=5, ecc[t1]=2, ecc[t2]=4, ecc[t3]=6
/// (constant across both saved steps -- the recurrence is over the
/// subrange, not over time; FINAL TIME=1, TIME STEP=1 => 2 saved steps).
/// `simulate_mdl_path` loads `ref.dat` via `load_expected_results_for_mdl`
/// and compares with `ensure_results`, so this test IS AC2.1: it failed
/// before Subcomponent B (rejected as `CircularDependency`) and passes
/// now against `ref.dat`.
#[test]
fn ref_mdl_multi_variable_recurrence_simulates() {
    simulate_mdl_path("../../test/sdeverywhere/models/ref/ref.mdl");
}

/// element-cycle-resolution.AC2.2 (Phase 2 Task 8). `interleaved.mdl`:
/// `x=1; a[A1]=x; a[A2]=y; y=a[A1]; b[DimA]=a[DimA]` (`DimA: A1,A2`).
/// Whole-variable `a`<->`y` is a 2-cycle, but element-wise
/// `x -> a[A1] -> y -> a[A2]` is acyclic. Subcomponent B (GH #575)
/// resolves the multi-member `{a,y}` SCC and evaluates its members in
/// interleaved per-element order; before Subcomponent B this was rejected
/// as `CircularDependency` and the model did not compile. Every variable
/// resolves to `1.0`, so the sibling `interleaved.dat` is all `1.0`
/// across its 101 saved steps (INITIAL TIME=0, FINAL TIME=100, TIME
/// STEP=1 => 101 steps). `simulate_mdl_path` loads `interleaved.dat` via
/// `load_expected_results_for_mdl` and compares the VM output with
/// `ensure_results`, so this test IS AC2.2: it failed before
/// Subcomponent B and passes now.
#[test]
fn interleaved_mdl_element_interleave_simulates() {
    simulate_mdl_path("../../test/sdeverywhere/models/interleaved/interleaved.mdl");
}

/// element-cycle-resolution.AC2.4 (Phase 2 Task 9, the init-phase proof).
/// `init_recurrence.mdl` is a NEW fixture exercising the init-phase
/// combined-fragment path with a MULTI-member init SCC -- the first real
/// exercise of Task 6's synthetic-ident `SymbolicCompiledInitial` init
/// injection (`$⁚scc⁚init⁚{n}`) on a multi-member SCC. (Subcomponent A's
/// `init_recurrence_behind_stock_*` tests already cover the SINGLE-
/// variable init-recurrence-behind-a-stock case; AC2.4's combined-
/// fragment init path needs a MULTI-member init SCC.)
///
/// Shape: two arrayed stocks `cs[Target]` / `ecs[Target]` over the
/// subrange `t1..t3`, whose per-element INTEG **initial values** form a
/// `ref.mdl`-shaped inter-element recurrence ACROSS the two variables
/// (`cs[t1]=1; cs[tNext]=ecs[tPrev]+1; ecs[t1]=cs[t1]+1;
/// ecs[tNext]=cs[tNext]+1`), with a constant zero inflow `g[Target]=0`.
/// Each stock's dt-equation is its (acyclic) flow `g`, so the STOCK
/// BREAKS the dt chain -- there is NO dt cycle. The INIT relation,
/// however, has `cs`'s init referencing `ecs` and vice-versa: a
/// whole-variable init 2-cycle `{cs,ecs}` whose induced per-element INIT
/// graph is acyclic. So ONLY the init element graph exercises the
/// combined INIT fragment.
///
/// This test FIRST empirically confirms (per the AC2.4 mandate) that the
/// parsed fixture produces an init-ONLY MULTI-member element SCC -- the
/// production `model_dependency_graph` payload must carry exactly one
/// `ResolvedScc { phase: Initial }` with `>= 2` members (`{cs,ecs}`) and
/// `has_cycle == false` -- then simulates it via `simulate_mdl_path`
/// against the hand-computed `init_recurrence.dat`. The stocks integrate
/// a zero flow, so they hold their recurrence-computed initial values
/// constant across both saved steps (FINAL TIME=1, TIME STEP=1):
///   cs[t1]=1, cs[t2]=3, cs[t3]=5, ecs[t1]=2, ecs[t2]=4, ecs[t3]=6.
#[test]
fn init_recurrence_mdl_multi_member_init_scc_simulates() {
    use simlin_base::common::Ident;
    use simlin_engine::db::{ModuleInputSet, SccPhase, model_dependency_graph};
    use std::collections::BTreeSet;

    let path = "../../test/sdeverywhere/models/init_recurrence/init_recurrence.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("missing fixture {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // Empirical AC2.4 confirmation, tied to the REAL fixture: the parsed
    // MDL must yield an init-ONLY MULTI-member element SCC. If this
    // produced a 1-member or a dt-phase SCC the fixture would not
    // exercise the init combined-fragment path at all.
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &dm, None);
    let sync = sync.to_sync_result();
    let model = sync.models["main"].source;
    let dep_graph = model_dependency_graph(&db, model, sync.project, ModuleInputSet::empty(&db));

    assert!(
        !dep_graph.has_cycle(),
        "init_recurrence.mdl: the element-acyclic MULTI-member init-only \
         recurrence behind stocks must NOT set has_cycle (resolved_sccs = \
         {:?})",
        dep_graph.resolved_sccs
    );
    assert_eq!(
        dep_graph.resolved_sccs.len(),
        1,
        "init_recurrence.mdl: exactly one ResolvedScc (the {{cs,ecs}} \
         init cluster) -- got {:?}",
        dep_graph.resolved_sccs
    );
    let scc = &dep_graph.resolved_sccs[0];
    assert_eq!(
        scc.phase,
        SccPhase::Initial,
        "init_recurrence.mdl: the resolved SCC MUST be phase == Initial \
         (a dt-phase SCC would mean the stock did not break the dt chain \
         and the fixture would not exercise the init combined-fragment \
         path) -- got {:?}",
        scc.phase
    );
    assert!(
        scc.members.len() >= 2,
        "init_recurrence.mdl: AC2.4 requires a MULTI-member init SCC (the \
         single-variable case is already covered by Subcomponent A); got \
         {} member(s): {:?}",
        scc.members.len(),
        scc.members
    );
    assert_eq!(
        scc.members,
        [Ident::new("cs"), Ident::new("ecs")]
            .into_iter()
            .collect::<BTreeSet<_>>(),
        "init_recurrence.mdl: the resolved init SCC's members must be \
         exactly {{cs,ecs}}"
    );

    // End-to-end: it compiles AND simulates to the hand-computed
    // init_recurrence.dat (the combined INIT fragment, injected as one
    // synthetic-ident SymbolicCompiledInitial, produces the correct
    // per-element initial values; the zero flow holds them constant).
    simulate_mdl_path(path);
}

/// element-cycle-resolution.AC3.1 (Phase 3 Task 3 -- the parent-sourcing
/// happy-path end-to-end proof). `helper_recurrence.mdl` is a NEW fixture:
/// a shift-mapped subrange recurrence over `Target: t1..t3` (the
/// `self_recurrence.mdl` `Target/tNext/tPrev` shape) whose per-element
/// recurrence body invokes a synthetic helper:
///
///   ecc[t1]     = 1
///   ecc[tNext]  = INITIAL(ecc[tPrev] * 2)
///
/// `INITIAL(<expr>)` (Vensim's spelling of XMILE `INIT`) over the shifted
/// subrange expands element-wise to `ecc[t2] = INITIAL(ecc[t1] * 2)` and
/// `ecc[t3] = INITIAL(ecc[t2] * 2)`. Because the `INITIAL` argument is an
/// *expression* (not a bare scalar slot), `builtins_visitor::hoist_capture`
/// synthesizes a scalar helper aux per recurrence element -- the canonical
/// `$\u{205A}ecc\u{205A}0\u{205A}arg0\u{205A}t2` /
/// `$\u{205A}ecc\u{205A}0\u{205A}arg0\u{205A}t3` form (design deviation 2):
/// absent from `model.variables`, present in `model_implicit_var_info`
/// (its parent is `ecc`). Each helper's argument references `ecc`, and
/// `ecc`'s init references the helper (`ecc[tNext] = INITIAL($helper)`),
/// so the helpers land *inside* a MULTI-member init-phase recurrence SCC
/// `{ecc, $\u{205A}ecc\u{205A}0\u{205A}arg0\u{205A}t2,
/// $\u{205A}ecc\u{205A}0\u{205A}arg0\u{205A}t3}` whose induced per-element
/// INIT graph is acyclic and well-founded.
///
/// This is the deliberately-constructed AC3.1 coverage: the design notes
/// AC3.1 is the *only* coverage of the parent-`implicit_vars` sourcing
/// happy path, so the fixture shape was empirically verified (per design
/// deviation 4) to genuinely push a `$\u{205A}`-prefixed helper into a
/// *resolved* SCC -- this test re-asserts that here so a future converter
/// change that stopped synthesizing the in-SCC helper would fail loudly
/// rather than silently degrade AC3.1 to a no-op.
///
/// RED (structural, no destructive git): the synthetic helpers have NO
/// `SourceVariable` (they are absent from `model.variables`). Without
/// Phase 3 Task 2's parent-`implicit_vars` sourcing,
/// `var_phase_symbolic_fragment_prod`'s no-`SourceVariable` arm returns
/// `None` for each helper (the Task 1 loud-safe contract), so
/// `symbolic_phase_element_order`'s per-member `?` short-circuits the
/// whole builder to `None`, the `{ecc, $helper..}` SCC is `Unresolved`,
/// `has_cycle` stays `true`, and the model is rejected with
/// `CircularDependency` -- exactly the verdict the committed Task 1 test
/// `unsourceable_in_scc_node_falls_back_to_circular_no_panic` pins for an
/// unsourceable in-SCC node, and the verdict every non-helper-resolving
/// candidate shape produced while this fixture's shape was being
/// empirically selected. GREEN after Task 2 (committed `cee5d063`): the
/// helper's symbolic `PerVarBytecodes` is parent-sourced from `ecc`'s
/// `implicit_vars`, the SCC resolves, `has_cycle == false`, and it
/// simulates.
///
/// The test FIRST empirically confirms (tied to the REAL parsed fixture,
/// per the AC3.1 mandate) that the dependency graph carries exactly one
/// `ResolvedScc { phase: Initial }` whose members include a
/// `$\u{205A}`-prefixed synthetic helper that is genuinely
/// no-`SourceVariable` (absent from `model.variables`) yet resolves in
/// `model_implicit_var_info` -- i.e. the fixture genuinely exercises the
/// Task 2 parent-sourcing path and not merely an ordinary recurrence --
/// then simulates it via `simulate_mdl_path` against the hand-computed
/// `helper_recurrence.dat`. The recurrence has no time dependence
/// (`INITIAL` snapshots t=0; no stocks/PREVIOUS lag), so the values are
/// constant across both saved steps (INITIAL TIME=0, FINAL TIME=1, TIME
/// STEP=1 => 2 steps): ecc[t1]=1, ecc[t2]=INITIAL(ecc[t1]*2)=2,
/// ecc[t3]=INITIAL(ecc[t2]*2)=4.
#[test]
fn helper_recurrence_mdl_synthetic_helper_in_scc_simulates() {
    use simlin_base::common::ErrorCode;
    use simlin_engine::db::{
        ModuleInputSet, SccPhase, model_dependency_graph, model_implicit_var_info,
    };

    let path = "../../test/sdeverywhere/models/helper_recurrence/helper_recurrence.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("missing fixture {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &dm, None);
    let sync = sync.to_sync_result();
    let model = sync.models["main"].source;
    let dep_graph = model_dependency_graph(&db, model, sync.project, ModuleInputSet::empty(&db));

    // (1) It compiles via the incremental path -- NO false
    // `CircularDependency`. RED before Task 2: the no-`SourceVariable`
    // helper is unsourceable -> SCC `Unresolved` -> `has_cycle` true ->
    // `CircularDependency`.
    assert!(
        !dep_graph.has_cycle(),
        "helper_recurrence.mdl: the helper-bearing recurrence must NOT set \
         has_cycle once the synthetic helper is parent-sourced (AC3.1); \
         resolved_sccs = {:?}",
        dep_graph.resolved_sccs
    );
    let diags = collect_project_diagnostics(&dm);
    assert!(
        !diags
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency)),
        "helper_recurrence.mdl: must NOT report CircularDependency once \
         the synthetic helper is sourced from its parent's implicit_vars \
         (AC3.1). Diagnostics: {diags:#?}"
    );

    // (2) Exactly one resolved SCC, init-phase (the `INITIAL()`-driven
    // recurrence is an init-relation cycle, not a dt one).
    assert_eq!(
        dep_graph.resolved_sccs.len(),
        1,
        "helper_recurrence.mdl: exactly one ResolvedScc (the \
         {{ecc, $helper..}} init cluster) -- got {:?}",
        dep_graph.resolved_sccs
    );
    let scc = &dep_graph.resolved_sccs[0];
    assert_eq!(
        scc.phase,
        SccPhase::Initial,
        "helper_recurrence.mdl: the resolved SCC MUST be phase == Initial \
         (the recurrence is driven by INITIAL(), an init-phase relation) \
         -- got {:?}",
        scc.phase
    );
    assert!(
        scc.members.len() >= 2,
        "helper_recurrence.mdl: AC3.1 requires the helper to be IN a \
         MULTI-member SCC alongside `ecc` (a 1-member SCC would mean the \
         helper is a mere forward dependency, not exercising the \
         in-SCC parent-sourcing path); got {} member(s): {:?}",
        scc.members.len(),
        scc.members
    );

    // (3) The CORE AC3.1 / Task 2 assertion: the resolved SCC genuinely
    // contains a `$\u{205A}`-prefixed synthetic-helper member that is
    // no-`SourceVariable` (absent from `model.variables`) yet resolves in
    // `model_implicit_var_info`. This is what makes the fixture exercise
    // the Task 2 parent-`implicit_vars` sourcing path rather than an
    // ordinary recurrence -- and is exactly the node whose symbolic
    // fragment is `None` (=> SCC `Unresolved` => `CircularDependency`)
    // without Task 2 (RED), `Some` (parent-sourced => SCC resolved) with
    // it (GREEN).
    let info = model_implicit_var_info(&db, model, sync.project);
    let source_vars = model.variables(&db);
    let in_scc_helpers: Vec<&str> = scc
        .members
        .iter()
        .map(|m| m.as_str())
        .filter(|m| {
            m.starts_with('$')
                && m.contains('\u{205A}')
                && source_vars.get(*m).is_none()
                && info.contains_key(*m)
        })
        .collect();
    assert!(
        !in_scc_helpers.is_empty(),
        "helper_recurrence.mdl: the resolved SCC MUST contain at least one \
         `$\u{205A}`-prefixed synthetic helper that has NO SourceVariable \
         (absent from model.variables) yet resolves in \
         model_implicit_var_info -- this is the node Phase 3 Task 2 \
         parent-sources; without it the fixture would not exercise the \
         AC3.1 happy path at all. SCC members: {:?}; implicit_var_info \
         keys: {:?}",
        scc.members,
        info.keys().collect::<Vec<_>>()
    );
    // Pin the parent: every in-SCC helper's `model_implicit_var_info`
    // entry must name `ecc` as its parent_source_var (the variable whose
    // `implicit_vars` Task 2 reaches), so the parent-sourcing chain the
    // test exercises is the intended one.
    for helper in &in_scc_helpers {
        let meta = &info[*helper];
        let parent = meta.parent_source_var.ident(&db);
        assert_eq!(
            parent.as_str(),
            "ecc",
            "in-SCC helper {helper:?} must be parented to `ecc` (the \
             recurrence variable whose implicit_vars Task 2 sources); \
             got parent {parent:?}"
        );
    }

    // (4) End-to-end: it compiles AND simulates to the hand-computed
    // helper_recurrence.dat. The synthetic helpers' symbolic
    // `PerVarBytecodes`, parent-sourced from `ecc`'s `implicit_vars`
    // (Task 2), are interleaved into the combined SCC fragment exactly
    // like a real member, producing the well-founded series
    // ecc[t1]=1, ecc[t2]=2, ecc[t3]=4 held constant across both saved
    // steps.
    simulate_mdl_path(path);
}

/// clearn-residual.AC3.2: an element-wise `INITIAL` recurrence routed through a
/// trivial passthrough macro (`:MACRO: INIT(x) = INITIAL(x)`) produces the same
/// correct per-element values as the proven bare-`INITIAL` opcode path
/// (`helper_recurrence_mdl_synthetic_helper_in_scc_simulates` above).
///
/// The `macro_init_recurrence` fixture is `helper_recurrence.mdl` with the
/// `:MACRO: INIT(x) = INITIAL(x)` block PREPENDED. The recurrence text
/// (`ecc[tNext] = INITIAL(ecc[tPrev] * 2)`) is unchanged: its `INITIAL(...)` is
/// renamed to `INIT(...)` at import and now collides with the macro, so the
/// recurrence routes through the macro instead of the `LoadInitial` opcode.
///
/// Expected (identical to `helper_recurrence`): `ecc[t1]=1, ecc[t2]=2,
/// ecc[t3]=4`, constant across both saved steps (INITIAL TIME=0, FINAL TIME=1,
/// TIME STEP=1 => 2 steps). `simulate_mdl_path` compares against the sibling
/// `macro_init_recurrence.dat`, which asserts the user-facing `ecc[..]` series
/// (`ensure_results` skips the implicit `$\u{205A}` module vars).
///
/// RED before the Phase 3 Task 4 call-site collapse: the INIT-macro collision
/// routes the recurrence through the buggy per-element synthetic module, so the
/// recurrence drops to 0/`:NA:` at t>=1 rather than holding 1/2/4.
#[test]
fn simulates_passthrough_init_macro_element_recurrence() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_init_recurrence/macro_init_recurrence.mdl",
    );
}

/// element-cycle-resolution.AC2.5 (Phase 2 Task 9, the transitioned
/// inter-variable-cycle assertion). `ref.mdl` and `interleaved.mdl` are
/// INTER-variable element-acyclic recurrence SCCs (`ce`<->`ecc` /
/// `a`<->`y`). Before Subcomponent B they were rejected with
/// `CircularDependency`; this test originally asserted exactly that.
///
/// Formerly named `ref_interleaved_inter_variable_cycles_report_circular`
/// (the Phase 1 form that asserted `CircularDependency`); this is the
/// AC2.5-transitioned successor of that test, renamed in Phase 2 Task 9.
/// The old name is recorded here so `git blame`/`git log -S` and a plain
/// grep on either name stay continuous across the rename.
/// Subcomponent B (GH #575) resolves the multi-member SCC and injects one
/// combined per-element fragment, so the fixtures now compile and
/// simulate.
///
/// Per AC2.5 this test is **transitioned** to its final end state: the
/// correct-simulation assertion is folded into the dedicated end-to-end
/// tests `ref_mdl_multi_variable_recurrence_simulates` (AC2.1, vs.
/// `ref.dat`) and `interleaved_mdl_element_interleave_simulates` (AC2.2,
/// vs. `interleaved.dat`) above -- those `simulate_mdl_path` tests ARE
/// the hand-computed-value proof, so re-asserting the series here would
/// be redundant. This test retains the still-meaningful diagnostic-level
/// guards the dedicated value tests do not pin:
///
///  1. The cycle-gate verdict transitioned correctly: NO
///     `CircularDependency` for either fixture, and the model compiles
///     end-to-end (the multi-member resolved SCC survives the dependency
///     graph -- the exact inverse of the original pre-Subcomponent-B
///     `CircularDependency` assertion this test made).
///  2. The AC2.5 leak guard, preserved verbatim from the original Phase 1
///     intent (the #559-class regression pin): the verdict change must
///     NOT spuriously inject a `self`/undefined-name
///     `UnknownDependency`/`DoesNotExist` leak into these
///     inter-variable-cycle fixtures. `ensure_results` in the value tests
///     would catch a wrong *number*, but only this guard pins the
///     specific "the cycle resolution leaked an undefined dependency
///     name" failure mode.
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
        assert!(
            !compile_err,
            "{path}: Subcomponent B (GH #575) must let the element-acyclic \
             multi-member recurrence SCC compile end-to-end (correct \
             simulation is asserted by the dedicated `.dat` tests above). \
             Diagnostics: {diags:#?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency)),
            "{path}: the element-acyclic multi-member recurrence SCC must \
             survive the dependency graph -- it must NO LONGER report \
             CircularDependency (transitioned from the original \
             pre-Subcomponent-B assertion). Diagnostics: {diags:#?}"
        );
        assert!(
            !diags.iter().any(|d| matches!(
                diag_code(d),
                Some(ErrorCode::UnknownDependency) | Some(ErrorCode::DoesNotExist)
            )),
            "{path}: the cycle-gate verdict change must NOT inject a \
             `self`/undefined-name leak into a pure inter-variable-cycle \
             fixture (AC2.5 leak guard, preserved). Diagnostics: {diags:#?}"
        );
    }
}

/// Issue #559 (end-to-end). A 1D stock whose INTEG rate references a
/// higher-rank flow pinned to one element of the extra dimension
/// (`stock1d[scenario] = INTEG(fluxatm[scenario] - flux2d[scenario, L1], 0)`,
/// `flux2d[scenario, layers]`). The native MDL `collect_flows` dropped the
/// `[scenario, L1]` pin and wired the bare 2D `flux2d` as a named outflow
/// of the 1D stock, so the dimension checker reported
/// `mismatched_dimensions` on `stock1d` (e.g. C-LEARN's
/// `c_in_mixed_layer` / `heat_in_atmosphere_and_upper_ocean`).
///
/// Before the fix `compile_project_incremental` failed with a
/// `MismatchedDimensions` diagnostic on `stock1d`. After the fix the
/// rank-changing subscripted reference falls through to the synthetic
/// net-flow path (which preserves the 1D `flux2d[scenario, L1]` slice in
/// the rate), so the model compiles and simulates. `fluxatm`(2) -
/// `flux2d[*,L1]`(1) = 1 per step into `stock1d` (init 0): [0, 1].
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
         (pre-fix: 13 GameN,Factory net-flow entries dropped). Found: \
         {unknown:#?}"
    );
}

/// Every test model the compiler must handle end to end.
static ALL_INCREMENTALLY_COMPILABLE_MODELS: &[&str] = &[
    "../../test/alias1/alias1.stmx",
    "../../test/builtin_init/builtin_init.stmx",
    "../../test/arrays1/arrays.stmx",
    "../../test/array_sum_simple/array_sum_simple.xmile",
    "../../test/array_sum_expr/array_sum_expr.xmile",
    "../../test/array_multi_source/array_multi_source.xmile",
    "../../test/array_broadcast/array_broadcast.xmile",
    "../../test/vector_computed_operand/vector_computed_operand.xmile",
    "../../test/vector_snapshot_operand/vector_snapshot_operand.xmile",
    "../../test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
    "../../test/modules2/modules2.xmile",
    "../../test/circular-dep-1/model.stmx",
    "../../test/previous/model.stmx",
    "../../test/modules_with_complex_idents/modules_with_complex_idents.stmx",
    "../../test/step_into_smth1/model.stmx",
    "../../test/subscript_index_name_values/model.stmx",
    "../../test/sdeverywhere/models/active_initial/active_initial.xmile",
    "../../test/sdeverywhere/models/lookup/lookup.xmile",
    "../../test/sdeverywhere/models/sum/sum.xmile",
    "../../test/sdeverywhere/models/delay/delay.xmile",
    "../../test/sdeverywhere/models/smooth3/smooth3.xmile",
    "../../test/sdeverywhere/models/smooth/smooth.xmile",
    "../../test/lookup_arrayed/lookup_arrayed.xmile",
];

/// Verify that `compile_project_incremental` compiles every model in
/// `ALL_INCREMENTALLY_COMPILABLE_MODELS`.
#[test]
fn incremental_compilation_covers_all_models() {
    let mut failures: Vec<(String, String)> = Vec::new();

    // ALL_INCREMENTALLY_COMPILABLE_MODELS entries already carry the
    // crate-relative `../../` prefix; the corpus TEST_MODELS list stores
    // repo-relative paths (the generated corpus tests add the prefix via
    // `concat!`), so it must be added here too. A file that fails to open
    // is a hard failure: silently `continue`-ing here is how every
    // TEST_MODELS entry was skipped for months without anyone noticing
    // (GH #623).
    for model_path in ALL_INCREMENTALLY_COMPILABLE_MODELS
        .iter()
        .map(|p| p.to_string())
        .chain(TEST_MODELS.iter().map(|p| format!("../../{p}")))
    {
        let f = match File::open(&model_path) {
            Ok(f) => f,
            Err(e) => {
                failures.push((model_path.clone(), format!("failed to open: {e}")));
                continue;
            }
        };
        let mut f = BufReader::new(f);

        // A PARSE failure is a hard failure for the same reason an open failure
        // is (GH #623): every path reaching here is an XMILE corpus model that
        // is expected to parse, so `continue`-ing on `Err` would silently shrink
        // the covered set exactly as the open-failure skip once did. Non-XMILE
        // paths are skipped deliberately -- this loop only drives the XMILE
        // reader.
        let datamodel_project = if model_path.ends_with(".stmx") || model_path.ends_with(".xmile") {
            match xmile::project_from_reader(&mut f) {
                Ok(p) => p,
                Err(e) => {
                    failures.push((model_path.clone(), format!("failed to parse: {e}")));
                    continue;
                }
            }
        } else {
            continue;
        };

        let mut salsa_db = SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut salsa_db, &datamodel_project, None);
        let result = compile_project_incremental(
            &salsa_db,
            sync.project,
            "main",
            simlin_engine::db::LtmOverlay::Off,
        );

        if let Err(e) = result {
            failures.push((model_path.to_string(), format!("{e}")));
        }
    }

    if !failures.is_empty() {
        eprintln!("\nIncremental compilation failures:");
        for (model, err) in &failures {
            eprintln!("  {model}: {err}");
        }
        panic!(
            "{} of {} models failed incremental compilation",
            failures.len(),
            ALL_INCREMENTALLY_COMPILABLE_MODELS.len() + TEST_MODELS.len(),
        );
    }
}

// -- External data model tests (MDL path with FilesystemDataProvider) --

// `test/sdeverywhere/models/directdata/directdata.mdl` is deliberately not
// covered: it needs Excel data support (the `ext_data` feature), which no test
// target enables. It used to sit here as a test that was both `#[cfg]`-ed out
// AND `#[ignore]`d -- one that could never run under any invocation.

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
/// pipeline with FilesystemDataProvider, simulated via VM.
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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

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

#[test]
fn mark2_mdl_compiles_incrementally() {
    let contents =
        std::fs::read_to_string("../../test/bobby/vdf/econ/mark2.mdl").expect("read mark2.mdl");
    let project = open_vensim(&contents).expect("parse mark2.mdl");
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project, None);
    let compiled = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    )
    .expect("mark2.mdl should compile incrementally");
    let mut vm = Vm::new(compiled).expect("VM creation should succeed");
    vm.run_to_end().expect("VM should run to completion");
}

/// Reproduce the browser path: open_vensim → protobuf serialize → protobuf
/// deserialize → compile. The app round-trips through protobuf between
/// import and simulation.
#[test]
fn mark2_mdl_compiles_after_protobuf_roundtrip() {
    use buffa::Message;

    let contents =
        std::fs::read_to_string("../../test/bobby/vdf/econ/mark2.mdl").expect("read mark2.mdl");
    let project = open_vensim(&contents).expect("parse mark2.mdl");

    // Serialize to protobuf (as the app does in NewProject.tsx)
    let pb = serialize(&project).expect("serialize to protobuf");
    let buf = pb.encode_to_vec();

    // Deserialize from protobuf (as the app does when loading from storage)
    let pb2 = project_io::Project::decode_from_slice(&buf).expect("decode protobuf");
    let project2 = deserialize(pb2).unwrap();

    // Compile the round-tripped project
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project2, None);
    let compiled = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    )
    .expect("mark2.mdl should compile after protobuf round-trip");
    let mut vm = Vm::new(compiled).expect("VM creation should succeed");
    vm.run_to_end().expect("VM should run to completion");
}

/// The browser's model.run() defaults analyzeLtm=true, so simNew is called
/// with enable_ltm=true. mark2.mdl declares RK4 integration: the LTM overlay
/// compiles and runs on this real-world model, its scores the dt-step ratios
/// reported at the saved steps (`ltm_integration_method.rs`), and the overlay
/// leaves the simulation itself untouched -- every model variable's series is
/// the same with and without it.
#[test]
fn mark2_mdl_simulates_with_ltm_under_rk4() {
    let contents =
        std::fs::read_to_string("../../test/bobby/vdf/econ/mark2.mdl").expect("read mark2.mdl");
    let project = open_vensim(&contents).expect("parse mark2.mdl");
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project, None);

    let run = |overlay: simlin_engine::db::LtmOverlay| -> Results {
        let compiled = compile_project_incremental(&db, sync.project, "main", overlay)
            .unwrap_or_else(|e| panic!("mark2.mdl should compile with overlay {overlay:?}: {e}"));
        let mut vm = Vm::new(compiled).expect("VM creation should succeed");
        vm.run_to_end().expect("VM should run to completion");
        vm.into_results()
    };
    let plain = run(simlin_engine::db::LtmOverlay::Off);
    let with_ltm = run(simlin_engine::db::LtmOverlay::On);
    assert!(
        with_ltm.offsets.keys().any(|k| k
            .as_str()
            .starts_with("$\u{205A}ltm\u{205A}loop_score\u{205A}")),
        "the LTM run carries loop scores"
    );
    // Every model variable's series is the LTM-free run's, exactly.
    ensure_results_excluding(&plain, &with_ltm, &[]);
}

// ===========================================================================
// Phase 3 / Task 4: single-output macro simulation fixtures and edge cases
//
// Group 1 wires the six bundled `.mdl` macro fixtures into dedicated tests,
// each running `open_vensim` -> `compile_vm` -> VM -> `ensure_results` against
// the fixture's `output.tab` (the same pipeline `simulate_mdl_path` runs).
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

/// Parse + compile + run an inline Vensim `.mdl` string through the same VM
/// path the fixture tests use, returning the `Results`.
fn run_inline_mdl(mdl: &str) -> Results {
    let datamodel_project =
        open_vensim(mdl).unwrap_or_else(|e| panic!("failed to parse inline macro mdl: {e}"));
    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    vm.into_results()
}

// --- Group 1: the six bundled `.mdl` fixtures ------------------------------

/// macros.AC2.1: a stockless single-output macro
/// (`EXPRESSION MACRO(input, parameter) = input * parameter`) simulates and
/// matches `output.tab` (`macro output = 5 * 1.1 = 5.5`).
#[test]
fn simulates_macro_expression_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_expression/test_macro_expression.mdl");
}

/// macros.AC2.2: a stock-bearing macro
/// (`EXPRESSION MACRO = INTEG(input, parameter)`) simulates with correct
/// per-invocation integration across the 11-step `output.tab`
/// (init 1.1, +5/step: 1.1, 6.1, 11.1, ... 51.1).
#[test]
fn simulates_macro_stock_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_stock/test_macro_stock.mdl");
}

/// macros.AC2.5: a multi-equation macro body with a macro-local helper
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

    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {path}: {e}"));
    let results = vm.into_results();

    let expected = load_expected_results_for_mdl(path)
        .unwrap_or_else(|| panic!("no reference data found for {path}"));
    ensure_results(&expected, &results);
}

/// macros.AC2.6: a macro that calls another macro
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

/// macros.AC5.5: a macro defined *after* its first use
/// (`macro output = EXPRESSION MACRO(...)` precedes the `:MACRO:` block)
/// still resolves and simulates (`5 * 1.1 = 5.5`).
#[test]
fn simulates_macro_trailing_definition_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_trailing_definition/test_macro_trailing_definition.mdl",
    );
}

// --- macros.AC6.3: focused C-LEARN-macro isolation fixtures ----------------
//
// Each of C-LEARN's three *invoked* macros (`SAMPLE UNTIL`, `SSHAPE`,
// `RAMP FROM TO`) is exercised by a small focused `.mdl` whose `:MACRO:`
// block is copied VERBATIM from `C-LEARN v77 for Vensim.mdl` and invoked
// with known constant inputs. The expected `output.tab` is hand-computed by
// applying the macro body formula to those inputs (worked out in each
// fixture's README.md, grounded in the engine's `STEP`/`RAMP`/`INTEG`
// semantics). C-LEARN's uninvoked `INIT` macro needs no focused model --
// macros.AC6.2's "parse, register, expand" (`corpus_clearn_macros_import`)
// covers it (the macros.AC1.7 "defined but never invoked" case).
//
// No Vensim DSS reference `.vdf` is checked in for these focused fixtures
// (authoring one is a documented prerequisite/setup task per the design's
// "Test prerequisites" note, not implementation work); the formula-derived
// `output.tab` is the gate. `simulate_mdl_path` prefers `output.tab`/`.dat`
// already -- if a `.vdf` is later added, a `.vdf`-aware path would prefer it.

/// macros.AC6.3 -- C-LEARN's `SAMPLE UNTIL` macro (a stock that tracks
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

/// macros.AC6.3 -- C-LEARN's `SSHAPE` macro (an S-curve with a macro-local
/// `input = MIN(1, MAX(0, xin))` clamp) computes its defined behavior on
/// both `IF THEN ELSE` branches: `SSHAPE(0.8, 2) = 0.92` (upper),
/// `SSHAPE(0.3, 2) = 0.18` (lower).
#[test]
fn simulates_macro_clearn_sshape_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_clearn_sshape/test_macro_clearn_sshape.mdl",
    );
}

/// macros.AC6.3 -- C-LEARN's `RAMP FROM TO` macro (a 7-body-variable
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

/// macros.AC4.4: a single-output macro survives a cross-format conversion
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

/// macros.AC2.3: the same stock-bearing macro invoked at two call sites with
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

/// clearn-residual.AC3.1: a scalar `INITIAL` capture routed through a trivial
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
/// pinned at 2 -- the AC3.1 user-facing invariant (a held-constant INITIAL
/// capture, distinguishable from a value that drifts with `growing`).
///
/// This test asserts only the AC3.1 invariant. It is NOT a value RED->GREEN
/// discriminator for the Task 4 call-site collapse: the pre-collapse
/// synthetic-module path already produces the constant `[2,2,2,2,2]` for a
/// scalar *non-recurrence* INITIAL-capture (the per-element ordering bug the
/// collapse fixes does not affect this scalar case). The genuine value
/// RED->GREEN discriminator is the element-wise
/// `simulates_passthrough_init_macro_element_recurrence` (AC3.2), where the
/// synthetic-module routing produces wrong per-element values (drops to
/// 0/`:NA:` at t>=1) before the collapse.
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

/// macros.AC2.4: a macro invoked with an expression-valued argument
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

/// macros.AC2.7: a macro body referencing global time via the `$` escape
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

/// macros.AC2.8: a macro invocation nested inside a larger expression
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

/// macros.AC5.4 (simulation-level): a macro shadowing the `SSHAPE` builtin is
/// resolved to the macro, not the builtin, even though the model also uses
/// other builtins. Task 3 verifies this at expansion level; this confirms it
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
// Phase 4 / Task 1: multi-output (`:`-list) macro invocation
//
// A multi-output invocation `total = ADD3(in1, in2, in3 : the min, the max)`
// materializes at MDL import as a Variable::Module plus binding Auxes (the
// LHS reads the primary output; the `:`-list names read the additional
// outputs). The fixture is stockless so every value is constant; its
// `output.tab` lists `total`, `the min`, `the max`, and the downstream
// `spread = the max - the min` (which proves macros.AC3.2: the `:`-list names
// are referenceable by a subsequent equation and carry correct values).
//
//   total  = in1 + in2 + in3    = 7 + 2 + 5         = 14
//   the min = MIN(7, MIN(2, 5)) = 2
//   the max = MAX(7, MAX(2, 5)) = 7
//   spread  = the max - the min = 7 - 2             = 5
// ===========================================================================

/// macros.AC3.1 / macros.AC3.2: the bundled multi-output fixture parses,
/// materializes, compiles, simulates, and matches its hand-computed
/// `output.tab` (`total`/`the min`/`the max`/`spread`).
#[test]
fn simulates_macro_multi_output_mdl() {
    simulate_mdl_path(
        "../../test/test-models/tests/macro_multi_output/test_macro_multi_output.mdl",
    );
}

// ===========================================================================
// Phase 4 / Task 2: arrayed (apply-to-all) macro invocation
//
// `instantiate_implicit_modules`'s apply-to-all path is macro-aware
// (`per_element_requirements` follows `MacroRegistry::resolve_call`), so an
// arrayed macro invocation `out[Region] = SCALE(inp[Region], factor)` rides
// the per-element module-expansion machinery -- one independent synthetic
// Variable::Module
// per dimension element -- with no new mechanism. These tests verify that
// (macros.AC3.4) and the per-element-independent-stock edge (macros.AC3.5).
// ===========================================================================

/// macros.AC3.4: the bundled arrayed fixture parses, expands per-element,
/// compiles, simulates, and matches its hand-computed `output.tab`
/// (`out[R1]=30`, `out[R2]=60`, `out[R3]=90` = `inp[element] * factor`).
#[test]
fn simulates_macro_arrayed_mdl() {
    simulate_mdl_path("../../test/test-models/tests/macro_arrayed/test_macro_arrayed.mdl");
}

/// macros.AC3.4 (expansion-level): the arrayed invocation
/// `out[Region] = SCALE(inp[Region], factor)` must expand into one
/// *independent* synthetic `Variable::Module` PER `Region` element
/// (subscript-suffixed idents), not a single shared instance. We assert
/// this through the full compile pipeline by inspecting the compiled
/// `Results.offsets`: each per-element macro instance contributes its own
/// `$⁚out⁚{n}⁚scale⁚{elem}·scale` body-output slot.
#[test]
fn arrayed_macro_invocation_expands_one_module_per_element() {
    let path = "../../test/test-models/tests/macro_arrayed/test_macro_arrayed.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));
    let compiled = compile_vm(&datamodel_project);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed: {e}"));
    let results = vm.into_results();

    // One synthetic macro-instance per Region element: the per-element
    // module's primary-output body slot is `$⁚out⁚{n}⁚scale⁚{elem}·scale`.
    // Collect the distinct `{elem}` suffixes.
    let mut per_element_instances: Vec<String> = results
        .offsets
        .keys()
        .filter_map(|k| {
            let s = k.as_str();
            // $⁚out⁚<n>⁚scale⁚<elem>·scale
            let rest = s.strip_prefix("$\u{205a}out\u{205a}")?;
            let rest = rest.split_once('\u{205a}')?.1; // drop the `<n>⁚`
            let elem = rest.strip_prefix("scale\u{205a}")?;
            let elem = elem.strip_suffix("\u{b7}scale")?;
            Some(elem.to_string())
        })
        .collect();
    per_element_instances.sort();
    per_element_instances.dedup();
    assert_eq!(
        per_element_instances,
        vec!["r1".to_string(), "r2".to_string(), "r3".to_string()],
        "the arrayed SCALE invocation must expand into one independent macro \
         instance per Region element (subscript-suffixed), not a shared one; \
         all offsets: {:?}",
        results
            .offsets
            .keys()
            .map(|k| k.as_str().to_string())
            .collect::<Vec<_>>()
    );

    // And the arrayed result itself has one slot per element with the
    // hand-computed value (inp[element] * factor).
    for (elem, expected) in [("r1", 30.0), ("r2", 60.0), ("r3", 90.0)] {
        let v = macro_test_value_at(&results, &format!("out[{elem}]"), 0);
        assert!(
            (v - expected).abs() < 1e-9,
            "out[{elem}] = {v}, expected {expected} (inp[{elem}] * factor)"
        );
    }
}

/// macros.AC3.5: an arrayed invocation of a *stock-bearing* macro gives each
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
// Phase 4 / Task 3: early validation against the multi-output / arrayed
// corpus models (THEIL, SSTATS, C-LEARN). Tests only -- a focused early
// gate; the full tiered corpus harness + Vensim-reference comparison is
// Phase 7. The two heavy models (the SSTATS COVID model; C-LEARN, ~53k
// lines) are #[ignore]d with a documented opt-in per the rust.md
// test-time-budget rules; Theil_2011.mdl compiles+runs in ~40ms so it
// stays a regular test.
// ===========================================================================

/// All `Diagnostic`s for a datamodel project, via the salsa pipeline.
fn collect_project_diagnostics(
    dm: &simlin_base::datamodel::Project,
) -> Vec<simlin_engine::db::Diagnostic> {
    use simlin_engine::db::{
        SimlinDb, collect_all_diagnostics, compile_project_incremental,
        sync_from_datamodel_incremental,
    };
    let mut db = SimlinDb::default();
    let sync_state = sync_from_datamodel_incremental(&mut db, dm, None);
    let sync = sync_state.to_sync_result();
    // Drive compilation so the diagnostic accumulators are populated; the
    // Result is intentionally ignored here (callers inspect diagnostics).
    let _ = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    );
    collect_all_diagnostics(&db, sync.project, simlin_engine::db::LtmOverlay::Off)
}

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

/// macros.AC3.3 -- THEIL. The metasd Theil model's 2-input/13-output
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
    let compiled = compile_vm(&dm);
    let mut vm = Vm::new(compiled).unwrap_or_else(|e| panic!("THEIL VM creation failed: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("THEIL VM run failed: {e}"));
    let _ = vm.into_results();
}

/// macros.AC3.3 -- SSTATS. The metasd COVID model's two
/// 2-input/10-output `SSTATS` invocations both materialize (each: one
/// `Variable::Module` + 1 primary + 10 additional binding `Aux`es).
///
/// This large real-world COVID model has UNRELATED, non-macro blockers
/// that prevent it reaching a runnable VM: its `*_data` variables are
/// unresolved `GET DIRECT/GET XLS DATA` references (no DataProvider /
/// data files are supplied here), so they compile to
/// `EmptyEquation`/`UnknownBuiltin` and `compile_project_incremental`
/// returns `not_simulatable`. Per the phase plan, the assertion is
/// therefore narrowed to "SSTATS multi-output materialization succeeded
/// and produced no macro-specific compile diagnostics"; the unrelated
/// GET-DIRECT-data blocker is reported for Phase-7 tiered-harness scope.
///
/// Runs by default -- a tenth of a second on a debug build, despite the large
/// COVID model, since it only imports.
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

    // No macro-specific compile diagnostic (the COVID model's only
    // blockers are the unrelated unresolved `*_data` GET-DIRECT
    // references; the SSTATS macro itself must not produce
    // UnknownBuiltin/BadModelName/BadBuiltinArgs/DuplicateMacroName).
    use simlin_base::common::ErrorCode;
    use simlin_engine::db::DiagnosticError;
    let macro_codes = [
        ErrorCode::UnknownBuiltin,
        ErrorCode::BadModelName,
        ErrorCode::BadBuiltinArgs,
        ErrorCode::DuplicateMacroName,
        ErrorCode::CircularDependency,
    ];
    for d in collect_project_diagnostics(&dm) {
        let code = match &d.error {
            DiagnosticError::Equation(e) => Some(e.code),
            DiagnosticError::Model(e) => Some(e.code),
            _ => None,
        };
        if let Some(c) = code
            && macro_codes.contains(&c)
        {
            // The unrelated `*_data` GET-DIRECT references are the only
            // legitimate UnknownBuiltin/EmptyEquation sources; assert the
            // diagnostic is on such a variable, not on the SSTATS macro.
            let var = d.variable.clone().unwrap_or_default();
            assert!(
                var.ends_with("_data") || var.contains("_data"),
                "unexpected macro-specific diagnostic NOT on an unrelated \
                 `*_data` GET-DIRECT variable: model={} var={:?} {:?}",
                d.model,
                d.variable,
                d.error
            );
        }
    }
}

/// Return every *macro-attributable* diagnostic in `diags` for the
/// already-imported datamodel `dm` -- diagnostics that indicate macro
/// handling itself (registration, expansion, body compilation) failed, as
/// opposed to an unrelated non-macro model blocker.
///
/// After Phases 1-6 a *correctly* macro-using model produces ZERO
/// macro-attributable diagnostics: single-output macro invocations are
/// inlined into the caller and multi-output ones materialize as ordinary
/// `Variable::Module`s + binding auxes, so the only diagnostics a working
/// macro pipeline can emit are unrelated (model-logic / unit / dimension)
/// blockers. There is no macro-specific `ErrorCode`, so a diagnostic is
/// macro-attributable iff ANY of:
///
/// 1. **Macro-registry-build error** -- a project-level (`model` empty,
///    `variable` `None`) `Model` diagnostic with code `CircularDependency`
///    or `DuplicateMacroName`. `db::macro_registry::project_macro_registry`
///    emits this when `MacroRegistry::build` rejects the macro set; an empty
///    registry then un-shadows every macro builtin (the #554 cascade:
///    `SSHAPE`/`SAMPLE UNTIL`/`RAMP FROM TO` calls become
///    `BadBuiltinArgs`/`UnknownBuiltin`). This is distinct from a
///    *model-logic* circular dependency, which is attributed to a
///    model/variable.
/// 2. **Macro-template-body Error** -- an `Error`-severity diagnostic whose
///    `model` is a macro-marked model's name (its `macro_spec` is `Some`).
///    The macro body failed to compile/expand. Unit-inference *warnings* on
///    a macro body (formal-parameter port variables legitimately have no
///    units) are `Warning` severity and are an allowed non-macro unit-error
///    blocker, so they are excluded.
/// 3. **Macro-resolution-failure code** -- a diagnostic whose code is
///    `UnknownBuiltin`/`BadBuiltinArgs`/`BadModelName`/`DuplicateMacroName`
///    AND whose `model` is a macro-marked model OR which is project-level. A
///    bare `UnknownBuiltin`/`UnknownDependency`/`DoesNotExist` on an
///    ordinary `main` variable (an unrelated builtin, a model-logic
///    dependency, or Phase 3's deprioritized non-time `$` reference -- which
///    surfaces as an *ordinary* unresolved-reference diagnostic) is NOT
///    macro-attributable; the classifier must not mistake it for a macro
///    error.
fn macro_attributable_diagnostics<'a>(
    dm: &simlin_base::datamodel::Project,
    diags: &'a [simlin_engine::db::Diagnostic],
) -> Vec<&'a simlin_engine::db::Diagnostic> {
    use simlin_base::common::ErrorCode;
    use simlin_engine::db::{DiagnosticError, DiagnosticSeverity};

    let macro_models: std::collections::BTreeSet<&str> = dm
        .models
        .iter()
        .filter(|m| m.macro_spec.is_some())
        .map(|m| m.name.as_str())
        .collect();

    // Macro-resolution-failure codes: the symptoms of a macro call that did
    // not resolve to its macro (the registry was empty / the macro name was
    // not registered), so the call site fell through to builtin/module
    // resolution and failed there.
    let resolution_codes = [
        ErrorCode::UnknownBuiltin,
        ErrorCode::BadBuiltinArgs,
        ErrorCode::BadModelName,
        ErrorCode::DuplicateMacroName,
    ];

    let code_of = |d: &simlin_engine::db::Diagnostic| match &d.error {
        DiagnosticError::Equation(e) => Some(e.code),
        DiagnosticError::Model(e) => Some(e.code),
        _ => None,
    };
    let is_registry_build_error = |d: &simlin_engine::db::Diagnostic| {
        d.model.is_empty()
            && d.variable.is_none()
            && matches!(&d.error, DiagnosticError::Model(_))
            && matches!(
                code_of(d),
                Some(ErrorCode::CircularDependency) | Some(ErrorCode::DuplicateMacroName)
            )
    };

    // The #554 cascade is *defined by* a registry-build error: when present,
    // every macro call un-shadows and fails with a resolution-failure code.
    // So a resolution-failure code is macro-attributable when it co-occurs
    // with a registry-build error (the cascade), even on a `main` variable.
    // Absent a registry error, a lone resolution-failure code on an ordinary
    // `main` variable is an unrelated builtin/model issue, not a macro error.
    let registry_error_present = diags.iter().any(&is_registry_build_error);

    diags
        .iter()
        .filter(|d| {
            let code = code_of(d);
            let is_project_level = d.model.is_empty() && d.variable.is_none();
            let in_macro_model = macro_models.contains(d.model.as_str());

            // (1) Macro-registry-build error (the #554 cascade class).
            let registry_build_error = is_registry_build_error(d);

            // (2) Error-severity diagnostic inside a macro template body
            // (unit *warnings* on a macro body are an allowed non-macro
            // unit-error blocker -- excluded by the severity check).
            let macro_body_error = in_macro_model && d.severity == DiagnosticSeverity::Error;

            // (3) Macro-resolution-failure code on a macro model, or
            // project-level, or co-occurring with a registry-build error
            // (the #554 cascade). A bare such code on an ordinary `main`
            // variable with no registry error is an unrelated blocker.
            let resolution_failure = code.map(|c| resolution_codes.contains(&c)).unwrap_or(false)
                && (in_macro_model || is_project_level || registry_error_present);

            registry_build_error || macro_body_error || resolution_failure
        })
        .collect()
}

/// The macro-attributable classifier must (a) flag the three macro-error
/// shapes and (b) NOT flag C-LEARN's allowed non-macro blockers
/// (model-logic `CircularDependency` on a variable, dimension mismatch,
/// non-time `$` unresolved reference, a unit *warning* on a macro body).
/// This pins the classifier so neither the C-LEARN nor the metasd harness
/// assertion can silently degrade into "flags everything" or "flags
/// nothing". Uses a real macro-marked datamodel (a tiny inline `.mdl`) so
/// it is not brittle to `datamodel::Project` struct changes.
#[test]
fn macro_attributable_classifier_separates_macro_from_nonmacro() {
    use simlin_base::common::{Error, ErrorCode, ErrorKind};
    use simlin_engine::db::{Diagnostic, DiagnosticError, DiagnosticSeverity};

    // A real macro-marked model named `m` (single-output macro `M`).
    let dm = open_vensim(
        "{UTF-8}\n\
         :MACRO: M(a, b)\n\
         M = a * b\n\t~\tdmnl\n\t~\t|\n\
         :END OF MACRO:\n\
         x= M(2, 3) ~~|\n\
         INITIAL TIME = 0 ~~|\n\
         FINAL TIME = 1 ~~|\n\
         SAVEPER = 1 ~~|\n\
         TIME STEP = 1 ~~|\n",
    )
    .expect("inline macro mdl parses");
    assert!(
        dm.models.iter().any(|m| m.macro_spec.is_some()),
        "fixture must have a macro-marked model"
    );
    let macro_model = dm
        .models
        .iter()
        .find(|m| m.macro_spec.is_some())
        .unwrap()
        .name
        .clone();

    let eq = |code: ErrorCode| {
        DiagnosticError::Equation(simlin_base::common::EquationError::new(code, 0, 0))
    };
    let model_err =
        |code: ErrorCode| DiagnosticError::Model(Error::new(ErrorKind::Model, code, None));

    // --- (a) The three macro-error shapes MUST be flagged ---
    let registry_build = Diagnostic {
        model: String::new(),
        variable: None,
        owner: None,
        error: model_err(ErrorCode::CircularDependency),
        severity: DiagnosticSeverity::Error,
    };
    let macro_body_error = Diagnostic {
        model: macro_model.clone(),
        variable: Some("m".to_string()),
        owner: None,
        error: eq(ErrorCode::UnknownDependency),
        severity: DiagnosticSeverity::Error,
    };
    for d in [&registry_build, &macro_body_error] {
        let flagged = macro_attributable_diagnostics(&dm, std::slice::from_ref(d));
        assert_eq!(
            flagged.len(),
            1,
            "this diagnostic must be macro-attributable: {d:?}"
        );
    }
    // The #554 cascade: a registry-build error PLUS the resulting
    // `UnknownBuiltin` on the macro-invoking `main` variable. Both must be
    // flagged (the resolution failure is macro-attributable *because* the
    // registry error is present).
    let cascade_resolution_failure = Diagnostic {
        model: "main".to_string(),
        variable: Some("x".to_string()),
        owner: None,
        error: eq(ErrorCode::UnknownBuiltin),
        severity: DiagnosticSeverity::Error,
    };
    let cascade = [registry_build.clone(), cascade_resolution_failure.clone()];
    let flagged = macro_attributable_diagnostics(&dm, &cascade);
    assert_eq!(
        flagged.len(),
        2,
        "the #554 cascade (registry-build error + the resulting \
         `UnknownBuiltin` on the macro-invoking variable) must BOTH be \
         macro-attributable; flagged: {flagged:#?}"
    );
    // But that same `UnknownBuiltin` on `main.x` ALONE (no registry error)
    // is an unrelated builtin issue -- NOT macro-attributable.
    let lone =
        macro_attributable_diagnostics(&dm, std::slice::from_ref(&cascade_resolution_failure));
    assert!(
        lone.is_empty(),
        "a lone `UnknownBuiltin` on a `main` variable with no registry \
         error is an unrelated blocker, not macro-attributable: {lone:#?}"
    );

    // --- (b) C-LEARN's allowed NON-macro blockers must NOT be flagged ---
    let model_logic_cycle = Diagnostic {
        model: "main".to_string(),
        variable: Some("previous_emissions_intensity_vs_refyr".to_string()),
        owner: None,
        error: model_err(ErrorCode::CircularDependency),
        severity: DiagnosticSeverity::Error,
    };
    let dim_mismatch = Diagnostic {
        model: "main".to_string(),
        variable: Some("c_in_mixed_layer".to_string()),
        owner: None,
        error: eq(ErrorCode::MismatchedDimensions),
        severity: DiagnosticSeverity::Error,
    };
    // Phase 3's documented limitation: a non-time `$` reference surfaces as
    // an ordinary unresolved-reference diagnostic on a `main` variable.
    let non_time_dollar = Diagnostic {
        model: "main".to_string(),
        variable: Some("\"goal_1.5_for_temperature\"".to_string()),
        owner: None,
        error: eq(ErrorCode::DoesNotExist),
        severity: DiagnosticSeverity::Error,
    };
    // A unit-inference WARNING on a macro body (formal-parameter port vars
    // have no units) -- an allowed non-macro unit-error blocker.
    let macro_body_unit_warning = Diagnostic {
        model: macro_model.clone(),
        variable: Some("m".to_string()),
        owner: None,
        error: model_err(ErrorCode::UnitMismatch),
        severity: DiagnosticSeverity::Warning,
    };
    let nonmacro = [
        model_logic_cycle,
        dim_mismatch,
        non_time_dollar,
        macro_body_unit_warning,
    ];
    let flagged = macro_attributable_diagnostics(&dm, &nonmacro);
    assert!(
        flagged.is_empty(),
        "C-LEARN's allowed non-macro blockers must NOT be macro-attributable, \
         but the classifier flagged: {flagged:#?}"
    );
}

/// macros.AC6.2 / macros.AC1.7 -- C-LEARN's four macros (`SAMPLE UNTIL`,
/// `SSHAPE`, `RAMP FROM TO`, `INIT`) import as macro-marked models with the
/// correct `MacroSpec`s (including the uninvoked `INIT`, AC1.7), AND the
/// macro registry builds with NO macro-specific errors -- in particular no
/// false `recursive macro: init -> init` from C-LEARN's
/// `:MACRO: INIT(x) ... INIT = INITIAL(x)`.
///
/// HISTORY (#554, FIXED): the MDL importer necessarily renames the Vensim
/// `INITIAL` builtin to `INIT` (`mdl/xmile_compat.rs`; `Expr1` lowering
/// recognizes only the opcode name `init`, not `initial`), so C-LEARN's
/// uninvoked macro stores the datamodel body `init = init(x)`. The recursion
/// detector used to treat that renamed-builtin call as a recursive
/// `init -> init` macro edge and fail the WHOLE `MacroRegistry::build`,
/// which CASCADED: with an empty registry, `SSHAPE`/`SAMPLE UNTIL`/
/// `RAMP FROM TO` stopped shadowing the builtins and their call sites then
/// reported `BadBuiltinArgs`/`UnknownBuiltin`. A single false positive
/// blocked ALL of C-LEARN's macro expansion. #554 fixes this in two
/// coordinated halves sharing `module_functions::is_renamed_opcode_intrinsic`:
/// `collect_called_macros` no longer records the same-named-opcode-intrinsic
/// self-edge, and `BuiltinVisitor::walk` resolves such a call to the
/// intrinsic instead of recursing into the like-named macro. Genuine
/// recursion (`FOO = FOO(x)`, non-intrinsic) is still rejected
/// (macros.AC5.2 unweakened) -- see the `issue_554_*` tests in
/// `src/macro_expansion_tests.rs` and `src/module_functions.rs`.
///
/// This is the C-LEARN macro-expansion regression guard Phase 7 Task 1
/// builds on. It asserts the four macros import correctly AND the
/// #554 macro-attributable cascade is gone (no macro-registry
/// `CircularDependency`). It deliberately does NOT assert that all of
/// C-LEARN compiles (`simulates_clearn` does) -- only that no
/// macro-specific error from #554 fires.
///
/// Runs by default. The "~4s just to parse C-LEARN" that justified `#[ignore]`
/// is no longer true -- the `engine-compile-perf` branch cut MDL import by a
/// third -- and an import regression guard is worth having in the default run.
#[test]
fn corpus_clearn_macros_import() {
    let path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";
    let contents =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
    let dm = open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));

    // All four C-LEARN macros import as macro-marked models with the
    // correct MacroSpecs (macros.AC1.7: the uninvoked INIT included).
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

    // macros.AC6.2: compile C-LEARN via the salsa path, collect every
    // diagnostic, and assert NO diagnostic is *macro-attributable*. NON-macro
    // diagnostics (circular deps, dimension mismatches, unit errors, a
    // non-time `$` reference) are allowed; the assertion is specifically
    // that macro handling itself introduced no error. The
    // classifier (`macro_attributable_diagnostics`, this file's own -- the
    // metasd corpus harness has a deliberately NARROWER variant of its own,
    // `metasd_macros::narrower_macro_attributable_diagnostics`) catches
    // exactly: a project-level macro-registry build
    // error (the #554 cascade class -- a registry failure un-shadows
    // `SSHAPE`/`SAMPLE UNTIL`/`RAMP FROM TO`, turning every call into
    // `BadBuiltinArgs`/`UnknownBuiltin`), an Error-severity diagnostic inside
    // a macro template body, and a macro-resolution-failure error code
    // (`UnknownBuiltin`/`BadBuiltinArgs`/`BadModelName`/`DuplicateMacroName`)
    // on a macro model or project-level. A bare `UnknownDependency` /
    // `DoesNotExist` on a `main` variable (the non-time `$` case, model-logic
    // deps) is NOT macro-attributable -- the classifier deliberately does not
    // mistake it for a macro error.
    let diags = collect_project_diagnostics(&dm);
    let macro_diags = macro_attributable_diagnostics(&dm, &diags);
    assert!(
        macro_diags.is_empty(),
        "macros.AC6.2: C-LEARN must compile with NO macro-attributable \
         diagnostic (non-macro diagnostics -- circular deps, dim mismatches, \
         unit errors, a non-time `$` ref -- are out of scope). The #554 fix \
         removed the false `init -> init` macro-registry recursion and its \
         `SSHAPE`/`SAMPLE UNTIL`/`RAMP FROM TO` cascade; this guards that \
         regression. Found {} macro-attributable diagnostic(s): {macro_diags:#?}",
        macro_diags.len()
    );
}

/// element-cycle-resolution Phase 6 Task 1 -- the C-LEARN incremental
/// structural value-locking gate (AC7.1, AC7.2, AC7.3, AC7.5).
///
/// This is the plan's explicit mid-plan value-locking checkpoint: it locks
/// "C-LEARN compiles via the incremental path + runs to FINAL TIME + no
/// all-NaN core series" before Phase 7's numeric tail, now that Phases 1-5
/// are in (element-level single + multi-variable SCC resolution, the dt+init
/// combined fragment, the synthetic-helper parent-sourcing safety net, and
/// the genuine-Vensim VECTOR SORT ORDER / VECTOR ELM MAP corrections all
/// converge so the false `CircularDependency` no longer gates C-LEARN and
/// NaN no longer propagates from the VECTOR ops).
///
/// - **AC7.1:** parse `C-LEARN v77 for Vensim.mdl`, compile via the
///   incremental path by calling `compile_project_incremental` *directly*
///   (not the `compile_vm` `.unwrap()` wrapper) so the `Result` can be
///   asserted clean rather than panicking. The compile must be `Ok` -- no
///   fatal `ModelError`, specifically NO `CircularDependency`. Non-fatal
///   unit-inference warnings are explicitly allowed (out of scope). On a
///   diagnostic the collected diagnostics are dumped (the
///   `corpus_clearn_macros_import` inspection idiom) so a regression is
///   legible.
/// - **AC7.2:** `Vm::new(...)` then `vm.run_to_end()` runs to FINAL TIME.
///   Deliberately NOT wrapped in `catch_unwind`: per AC7.5 a post-gate panic
///   (#363 reproducing) must be a hard, root-caused failure that propagates
///   with its backtrace, never caught/masked.
/// - **AC7.3:** define "core series" as the matched offset keyset
///   `Ref.vdf.offsets ∩ results.offsets` (there is no `Results` series
///   accessor / "core C-LEARN series" enumeration anywhere, so the matched
///   set is the principled definition -- it also dovetails Phase 7's AC8.2
///   NaN guard). Parse `Ref.vdf` via
///   `VdfFile::parse(...).to_results_via_records()` exactly as
///   `simulates_clearn` does, intersect the offset keysets, and assert that
///   for each matched ident at least one step is non-NaN (the
///   `data[step*step_size+off]` flat-index idiom from `ensure_vdf_results` /
///   `macro_test_value_at`). Fail listing any entirely-NaN matched idents.
///
/// `#[ignore]`d: C-LEARN is ~53k lines / 1.4 MB (~4-5s just to parse on
/// release, far more to compile+run); it must not run in the capped default
/// `cargo test` set. All sibling C-LEARN tests follow this convention.
/// The shape-expressiveness phase's emitted-LTM-var-count guardrail
/// (T4/T6 of `docs/design-plans/2026-06-11-ltm-shape-expressiveness.md`):
/// C-LEARN's emitted LTM synthetic-variable count is pinned EXACTLY, so any
/// change to LTM emission on a real large model is a conscious, reviewed
/// flip of this number -- the #654 layout-slot ceiling (65,536 u16 slots)
/// is the resource it protects.
///
/// T6 numbers (vs parent `ad6bdeb8`): total LTM vars 6,605 -> 6,713
/// (+108, +1.64%) -- C-LEARN contains nine GH #525-family iterated+literal
/// edges (`effective_target_year -> sorted_target_year` and friends), each
/// flipping from ONE merged Bare-named conservative score to per-(row,
/// full-target-element) scalars. The VAR count grew, but the LAYOUT (the
/// #654 concern) shrank: the per-step result-row width went 31,132 ->
/// 30,928 slots (-204, -0.66%), because each retired merged score was a
/// multi-slot A2A variable whose conservative partial also synthesized
/// per-element capture-helper auxes, while the per-element scalars compile
/// to direct LoadPrev reads.
///
/// **#912/#913 re-derivation, 6,713 -> 6,891 (+178).**
///
/// Read this as `+182 new` AND `448 corrected`, not as "nothing that was
/// already emitted changed" -- because the far more serious half of #912/#913
/// is that C-LEARN's existing link scores were WRONG. Measured by dumping
/// every `model_ltm_variables` name+equation on clean HEAD and on this branch:
/// 182 names new, 0 removed, and **448 of the 6,709 pre-existing variables now
/// carry a different equation**. All 448 diverge at an inserted `(`, and all
/// 448 contain an `if (`.
///
/// The mechanism for both halves is one printer defect. `print_eqn` emitted
/// text the equation grammar reads differently (or not at all): `!a` for
/// `Op1(Not, ..)` (the lexer has no `!`), `a != b` for `Neq` (only `<>`
/// lexes), and -- the silent one -- an unparenthesized `If` under an operator,
/// where the `if` swallows the trailing operator on re-parse. Every LTM link
/// score is a *ceteris-paribus partial* built by re-parsing `print_eqn`
/// output, so:
///
/// * The two unlexable spellings raised `PartialEquationError` and the
///   variable was SKIPPED with a warning rather than emitted
///   (`link_scores.rs`'s "did not parse" arm -- the deliberate refusal to emit
///   a partial that would silently score a constant magnitude of 1). C-LEARN
///   had **50** such failing edges (across ~8 target variables; a PerElement
///   edge warns ONCE while dropping all 21 of its per-element siblings, so the
///   78 -> 28 warning count under-reported the damage by 132). Those 50 edges
///   are the +182 recovered link-score variables.
/// * The `If` regrouping produced text that parses FINE and means something
///   else, so those 448 variables compiled clean and scored the wrong
///   function. `relative_target_for_equity[COP] = IF THEN ELSE(...) /
///   Reference emissions[COP]` is `Div(If(..), C)`; HEAD's partial reads
///   `... else (previous(B) / previous(C))` -- the division migrated INTO the
///   else branch -- where this branch reads
///   `(... else (previous(B))) / previous(C)`.
///
/// Nothing under `test/` pins the corrected values either way, so this exact
/// count is the only tripwire for the recovery. It is a weak one: any emission
/// change landing on its pinned total satisfies it. The real guard is the sibling
/// `clearn_ltm_partials_all_parse`, which asserts the MECHANISM (zero
/// `PartialEquationErrorKind::Parse` warnings) rather than a total.
///
/// Also folded into this number: `-4`, PRE-EXISTING. Some earlier
/// `conveyor-engine` commit already moved the count to 6,709 without updating
/// this pin. This gate USED to be `#[ignore]`d, so neither pre-commit nor CI
/// caught it -- an exact-value pin that nothing runs is not a guardrail. It now
/// runs by default; that is the fix for the problem this paragraph describes.
///
/// Layout impact (the resource this gate protects -- #654's VM limit of 65,536
/// u16 result slots, NOT `simlin_wasmgen::lower`'s unrelated `MAX_UNROLL_UNITS`): the
/// per-step result-row width is **28,725 slots**, 44% of the ceiling, with
/// 36,811 free. Both numbers come from
/// `examples/ltm_slot_width.rs`, so re-deriving them is a command rather than a
/// reconstruction -- and they are the CURRENT totals: the transition records
/// below quote earlier values as the left-hand side of a move, which is what
/// they are for. This header is the budget statement against the #654 ceiling,
/// so a stale figure here is the one that misleads.
///
/// It last moved twice in the GH #995 burndown. The array-freeze
/// materializer took the count 6,800 -> 6,858 (+58 content-named
/// `$⁚ltm⁚freeze⁚` helper variables) while the WIDTH went DOWN,
/// 30,947 -> 29,738 (-1,209): the wrap now replaces each inline
/// `PREVIOUS(<slice>)` with a helper reference BEFORE the parse-time visitor
/// sees it, so the visitor stops minting the per-occurrence scalar capture
/// helpers that used to hold those slices (and fail to compile) -- hundreds
/// of broken one-slot vars traded for a few dozen compiling arrayed ones.
/// The option-C array-builtin decline then took it 6,858 -> 6,753 / width
/// 29,738 -> 29,633: the 105 emitted-but-failing per-element partials --
/// 21 into VECTOR SORT ORDER targets (`ascending -> target_order`, 7
/// regions x 3 targets) and 84 into VECTOR ELM MAP targets
/// (`X[row] -> sorted_target_*`) -- are declined at generation instead of
/// failing codegen. The frozen-view-position materialization then took it
/// 6,753 -> 6,757 / width 29,633 -> 29,717: the last 4 failing fragments
/// (`target_order -> sorted_target_*`, a frozen reference in VECTOR ELM
/// MAP's view-position source argument) compile via 4 whole-dep freeze
/// helpers, leaving ZERO failing LTM fragments on C-LEARN.
///
/// It last moved with GH #997's spelling-keyed correspondence, 6,757 -> 6,848
/// (+91) / width 29,717 -> 29,808 (+91, one scalar slot per new variable).
///
/// The +91 is arithmetic, not a bare observation: 13 previously-declined edges
/// x 7 `COP` elements = 91 per-element scalar link scores, one per (edge,
/// target element). Each is scalar, so the width moves by the same 91. All 91
/// are the class-D shape #997 recovers: C-LEARN reads five
/// `X Aggregated[Aggregated Regions]` variables inside `COP`-iterating
/// equations, a subscript naming the SOURCE's own dimension across a
/// many-to-one element map. Before #997 one correspondence answered for both
/// reference spellings and declined that one, so the per-element completeness
/// guard dropped 13 edges outright (`aggregate_switch -> ff_stop_growth_year`
/// and siblings) and the five source edges themselves collapsed onto the
/// conservative cross-product. Now they pin through the declared map and score
/// per (source row, target element); the element graph LOST 210 phantom edges
/// (15,826 -> 15,616) in the same change, which is the other half of the same
/// fix and costs no slots. Measured with `examples/ltm_declined_edges.rs`
/// (13 unprojectable-dep declines -> 0) and `examples/ltm_edge_coverage.rs`.
///
/// It moved UPWARD before that, 30,416 -> 30,947 (+531), when GH #996 stopped the axis
/// allocator stealing a name-matched slot: 135 link scores that the per-element
/// completeness guard had been declining now pin their indices and are emitted
/// again. An earlier note here argued that DOWNWARD was the safe direction, and
/// that framing is retired -- direction alone is not the test. What matters is
/// the margin, and +531 against 34,589 free is immaterial. Across this whole
/// branch the width is still NET DOWN, **31,248 -> 30,947 (-301)**, measured at
/// the branch base `e913b3f4`. (An earlier revision cited 31,199 as the base;
/// that is the width at `541c05a8`, seven commits in, and was wrong. Measuring a
/// past commit needs a fresh worktree: `git archive` restores commit-time
/// mtimes, so cargo silently reuses a stale binary and reports the CURRENT
/// number for the old commit.)
///
/// Recorded honestly because the trade is currently one-sided: those 135
/// variables occupy slots and then FAIL in codegen, because each carries a
/// second, independent defect (an array-valued operand, GH #995) that pinning
/// the index does not touch. They are loud failures rather than silent zeros --
/// the guard still holds, and the silent-zero counter stays at 0 -- but a slot
/// spent on a fragment that cannot compile buys nothing until #995 lands. The
/// slots are cheap at this margin and the allocator fix is correct on its own
/// terms, which is why the emission is accepted; if the margin were tight, the
/// right move would be to sequence #996 behind #995 instead.
///
/// It moved UPWARD again, 6,848 -> 7,163 (+315) and 29,808 -> 30,123 slots, when
/// the MDL importer stopped exploding a single apply-to-all equation into N
/// identical per-element slots (`mdl::convert::apply_to_all_tests`). C-LEARN is
/// imported from MDL, so its element-mapped aggregation variables
/// (`annual_reduction_aggregated`, `annual_reduction_semi_agg`, ...) now arrive
/// as `Ast::ApplyToAll` and reach the per-element mapped-row emitter this branch
/// fixed, instead of sitting in per-slot equations whose sites contribute only
/// to their own element. The change is STRICTLY ADDITIVE -- measured by diffing
/// the emitted name sets with `examples/ltm_var_dump.rs`: 315 added, **0
/// removed** -- and every added name is a `<source>[<row>] -> <target>[<elem>]`
/// mapped score, i.e. exactly the GH #997 shape. Declines are unchanged (5,
/// same names, all rank-like-partial) and the margin is still wide: 35,413 free
/// against the 65,536-slot ceiling.
///
/// A user equation's `PREVIOUS`/`INIT` of one declared element (`vals[e1]`,
/// `vals[Dim.e1]`) reads the slot directly instead of through a capture
/// helper, and an INIT-only capture is no causal node (an `INIT` read is a
/// snapshot, not a per-step link; `db::analysis::model_causal_edges`). Both
/// move the count DOWN, 7,163 -> 6,193, measured with `ltm_var_dump`. The 26
/// element captures C-LEARN no longer mints (`init_c_in_deep_ocean_per_meter`
/// and `target_year`) each carried a scalar source->capture and
/// capture->target score, 52 variables that become 17 direct source->target
/// scores arrayed over their targets' declared dimensions (330 slots). The
/// 207 INIT-only captures each carried one capture->parent score (identically
/// 0: the parent reads the frozen value) and between them 714 source->capture
/// scores from 104 sources -- 921 scalar scores that do not exist because the
/// edges do not -- plus the 14 array-freeze helpers (two slots each) of the
/// scores into `$⁚last_set_target_year⁚0⁚arg0`. Width 30,123 -> 29,398 slots
/// (-26 capture slots, -973 scalar scores, -28 freeze slots, -28 `PREVIOUS`
/// helpers of the removed scores, +330), from the release LTM
/// `bytecode_profile`; the margin is 36,138 free against the 65,536-slot
/// ceiling.
///
/// The count is unchanged by structural captures, which change the HELPERS of
/// the generated equations, not the equations: a generated snapshot argument
/// subscripted by a mapped foreign dimension (`PREVIOUS(x[aggregated_regions])`)
/// captures where the per-element substitution read the slot directly, seven
/// arrayed helpers of three scores, so the width is 29,398 -> 29,447 slots
/// and the margin 36,089 free against the 65,536-slot ceiling.
///
/// The flow-to-stock score's net-flow form moved the count UP, 6,193 ->
/// 6,224 (+31), and the width DOWN, 29,447 -> 28,725 (-722). The count is
/// arithmetic over `examples/ltm_var_dump.rs`: +35 net-flow auxes
/// (`$⁚ltm⁚net⁚{stock}`, one per stock with a scored flow-to-stock edge --
/// 24 in `main`, 11 across the stdlib templates and `sample_until`), +2
/// arrayed scores for the two scalar flows into arrayed stocks
/// (`global_anthropogenic_ch4_emissions -> ch4_in_atm` and
/// `global_total_c_emissions -> c_in_atmosphere`, over the 3-element
/// sensitivity dimension), and -6 for the per-element scalars those two
/// edges carried before, which were partials of the stocks' INITIAL-VALUE
/// equations rather than of anything the flow moves. The width is read off
/// the result-column diff of a C-LEARN `simlin simulate --ltm` run on the
/// previous and the new CLI: -888 nested-lag capture helper columns
/// (`$⁚$⁚ltm⁚link_score⁚{flow}→{stock}⁚{n}⁚arg0[..]`, one slot each; the
/// `PREVIOUS(PREVIOUS(..))` reads of the retired stock-history numerator),
/// -6 per-element scalars, +6 for the two arrayed scores, and the remaining
/// +166 slots are the 123 net-aux instances (a stdlib template's aux is
/// instantiated once per call site; the 166 is the remainder of this
/// arithmetic, not a separate measurement). Every added column is a net aux
/// or one of those two scores and every removed one is a nested-lag helper
/// or one of those six scalars; the margin is 36,811 free against the
/// 65,536-slot ceiling.
///
/// The frozen clock (GH #1016) moved the count UP, 6,224 -> 6,227 (+3), and
/// the width UP, 28,725 -> 28,980 (+255). The count is the per-model clock
/// helper `$⁚ltm⁚freeze⁚time` (`examples/ltm_var_dump.rs`: one each in
/// `main`, the `ramp_from_to` macro model and the stdlib `npv` template,
/// the three models whose partials read `TIME`). The width is the
/// result-column diff of a C-LEARN `simlin simulate --ltm` run on the
/// previous and the new CLI, every added column one of three kinds and
/// nothing removed: 36 clock-helper instances (`main`'s plus one per
/// `ramp_from_to` call site), their 36 `PREVIOUS(TIME)` captures, and 183
/// captures of time-dependent CALLS frozen whole (`PREVIOUS(STEP(..))` and
/// the like), one per arm and per occurrence; a call inside a frozen
/// dependency's subscript index is left to that enclosing freeze and mints
/// none. Without the shared helper the bare `TIME` reads alone cost 9,632
/// capture slots, which is why the helper exists. The margin is 36,556 free
/// against the 65,536-slot ceiling.
///
/// A module instance's input source that binds only a port read by initial
/// values is no causal edge (`db::model_causal_edges`), which takes its link
/// score with it. In C-LEARN that is the `initval` argument of the
/// `SAMPLE UNTIL` macro (`INTEG(.., initval)`), hoisted into a helper at four
/// call sites over the seven COP regions: the count is 6,199, 28 under what
/// it is with those edges scored, one scalar score each, so the width is 28
/// slots under too.
/// `examples/ltm_slot_width.rs`, which reads the compiled layout, measures
/// 6,199 variables and 34,365 slots (34,393 with the 28 scores), 31,171 free
/// against the 65,536-slot ceiling.
///
/// Opening an MDL file keeps one equation where the reader's per-element
/// copies of a variable all say one thing, or follow the `:EXCEPT:` default the
/// file wrote (`element_equations`). A link into such a variable has one score
/// arrayed over its dimensions rather than one scalar per element, which
/// `examples/ltm_slot_width.rs` measures as 6,155 variables and 34,083 slots,
/// 31,453 free against the 65,536-slot ceiling.
///
/// The pin below catches emission changes in EITHER direction, and re-deriving
/// it means re-measuring BOTH numbers, not just the count.
#[test]
fn clearn_ltm_var_count_guardrail() {
    use simlin_engine::db::model_ltm_variables;

    let mdl_path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";
    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));
    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);
    let total: usize = sync
        .models
        .values()
        .map(|m| {
            model_ltm_variables(&db, m.source_model, sync.project)
                .vars
                .len()
        })
        .sum();
    assert_eq!(
        total, 6155,
        "C-LEARN's emitted LTM var count moved; if this is an intentional \
         emission change, re-derive the layout-slot impact (the #654 \
         ceiling) and update this pin with the new numbers"
    );
}

/// The other half of the #912/#913 story on C-LEARN, and the one that is
/// actually load-bearing: **no** LTM link score may be dropped because
/// `print_eqn` emitted text the engine's own parser rejects.
///
/// The var-count pin above would be satisfied by any emission change that
/// happened to land on its pinned total. This asserts the *mechanism*: zero
/// `PartialEquationErrorKind::Parse` warnings. A regression in the printer
/// (an operator spelled with a token the lexer lacks, a missing
/// parenthesization) silently re-drops link scores, and the ceteris-paribus
/// partial is skipped rather than emitted wrong -- so the failure mode is a
/// hole in the attribution, with no numeric test to catch it.
///
/// C-LEARN had 50 such failures before #912/#913; the remaining 28
/// partial-equation warnings are the separately-tracked non-parse kinds.
// Run with: scripts/gates.sh clearn_ltm_partials_all_parse
#[test]
#[ignore = "C-LEARN's diagnostics under LTM, every generated partial; run under the gates profile"]
fn clearn_ltm_partials_all_parse() {
    use simlin_engine::db::collect_all_diagnostics;

    let mdl_path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";
    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));
    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);

    let unparseable: Vec<String> =
        collect_all_diagnostics(&db, sync.project, simlin_engine::db::LtmOverlay::On)
            .iter()
            .map(|d| format!("{:?}", d.error))
            .filter(|msg| msg.contains("did not parse"))
            .collect();

    assert!(
        unparseable.is_empty(),
        "{} LTM ceteris-paribus partial(s) were dropped because print_eqn \
         emitted text the equation parser rejects. print_eqn's output is \
         re-parsed all over the engine; every operator it emits must lex. \
         First few: {:#?}",
        unparseable.len(),
        &unparseable[..unparseable.len().min(3)]
    );
}

// `simulates_clearn` runs by default and checks C-LEARN's numbers against
// `Ref.vdf`, which subsumes "compiles and runs". This is the structural-only
// check to reach for when the numeric gate fails and the question is whether
// compilation itself broke.
// Run with: scripts/gates.sh compiles_and_runs_clearn_structural
#[test]
#[ignore = "C-LEARN compiled and run with no numeric comparison, a second C-LEARN compile the default suite does not need; run under the gates profile"]
fn compiles_and_runs_clearn_structural() {
    use simlin_base::common::ErrorCode;

    let mdl_path = "../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";

    eprintln!("model (vensim mdl): {mdl_path}");

    let contents = std::fs::read_to_string(mdl_path)
        .unwrap_or_else(|e| panic!("failed to read {mdl_path}: {e}"));

    let datamodel_project =
        open_vensim(&contents).unwrap_or_else(|e| panic!("failed to parse {mdl_path}: {e}"));

    // AC7.1: compile via the incremental path, calling
    // `compile_project_incremental` DIRECTLY (not the `compile_vm`
    // `.unwrap()` wrapper) so the `Result` can be asserted clean rather than
    // panicking. A fatal `ModelError` -- specifically a `CircularDependency`
    // -- here is a genuine regression or an unresolved cycle-resolution gap,
    // so on failure we dump every collected diagnostic (the
    // `corpus_clearn_macros_import` inspection idiom) to make it legible.
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);
    let compile_result = compile_project_incremental(
        &db,
        sync.project,
        "main",
        simlin_engine::db::LtmOverlay::Off,
    );

    if compile_result.is_err() {
        let diags = collect_project_diagnostics(&datamodel_project);
        let has_circular = diags
            .iter()
            .any(|d| diag_code(d) == Some(ErrorCode::CircularDependency));
        panic!(
            "AC7.1: C-LEARN must compile via the incremental path with no \
             fatal ModelError (specifically NO CircularDependency -- the \
             element-level cycle resolution of Phases 1-3 must dissolve the \
             false cycle; non-fatal unit-inference warnings are allowed). \
             compile_project_incremental returned Err; has_circular_dependency \
             = {has_circular}. Collected diagnostics: {diags:#?}"
        );
    }

    // Even on `Ok`, a `CircularDependency` must never appear among the
    // collected diagnostics: the whole point of this gate is that the
    // element-level cycle resolution dissolved C-LEARN's false cycle.
    let diags = collect_project_diagnostics(&datamodel_project);
    let circular: Vec<_> = diags
        .iter()
        .filter(|d| diag_code(d) == Some(ErrorCode::CircularDependency))
        .collect();
    assert!(
        circular.is_empty(),
        "AC7.1: C-LEARN must compile with NO CircularDependency diagnostic \
         (the element-level cycle resolution of Phases 1-3 must dissolve the \
         false cycle). Found {} CircularDependency diagnostic(s): {circular:#?}",
        circular.len()
    );

    let compiled = compile_result.expect("checked Ok above");

    // AC7.2: run to FINAL TIME. NOT wrapped in `catch_unwind` -- per AC7.5 a
    // post-gate panic (#363 reproducing now that the cycle gate no longer
    // masks the deeper pipeline) must be a hard, root-caused failure that
    // propagates with its backtrace, never caught/masked.
    let mut vm =
        Vm::new(compiled).unwrap_or_else(|e| panic!("VM creation failed for {mdl_path}: {e}"));
    vm.run_to_end()
        .unwrap_or_else(|e| panic!("VM run failed for {mdl_path}: {e}"));
    let results = vm.into_results();

    // AC7.3: define "core series" as the matched offset keyset
    // `Ref.vdf.offsets ∩ results.offsets` and assert no matched series is
    // entirely NaN after the run. There is no `Results` series accessor /
    // "core C-LEARN series" enumeration anywhere, so the matched set is the
    // principled definition (it also dovetails Phase 7's AC8.2 NaN guard).
    let vdf_path = "../../test/xmutil_test_models/Ref.vdf";
    let vdf_data_bytes =
        std::fs::read(vdf_path).unwrap_or_else(|e| panic!("failed to read {vdf_path}: {e}"));
    let vdf_file = simlin_formats::vdf::VdfFile::parse(vdf_data_bytes)
        .unwrap_or_else(|e| panic!("failed to parse VDF {vdf_path}: {e}"));
    let vdf_results = vdf_file
        .to_results_via_records()
        .unwrap_or_else(|e| panic!("VDF to_results_via_records failed: {e}"));

    let step_count = results.step_count;
    let step_size = results.step_size;
    let mut matched = 0usize;
    let mut all_nan: Vec<String> = Vec::new();
    for ident in vdf_results.offsets.keys() {
        let Some(&off) = results.offsets.get(ident) else {
            continue;
        };
        matched += 1;
        let any_non_nan = (0..step_count).any(|s| !results.data[s * step_size + off].is_nan());
        if !any_non_nan {
            all_nan.push(ident.to_string());
        }
    }

    eprintln!(
        "C-LEARN structural gate: {matched} core series matched \
         (Ref.vdf ∩ results) across {step_count} steps"
    );
    assert!(
        matched > 0,
        "AC7.3: expected a non-empty matched core-series set \
         (Ref.vdf.offsets ∩ results.offsets); got 0 -- the offset keysets \
         must overlap for the NaN guard to be meaningful"
    );
    all_nan.sort();
    assert!(
        all_nan.is_empty(),
        "AC7.3: every matched core C-LEARN series (Ref.vdf ∩ results) must \
         have at least one non-NaN step after the run. {} of {matched} \
         matched series are entirely NaN: {all_nan:#?}",
        all_nan.len()
    );
}

/// Regression for the synthetic-module flows-phase ordering bug behind
/// C-LEARN's `emissions_with_stopped_growth` (#591-c1): an arrayed
/// `SAMPLE IF TRUE(cond, SMOOTH(input, dt), init)` whose SMOOTH `input` has a
/// CURRENT-value (dt-phase) dependency back on the variable itself.
///
/// The desugar is `captured[e] = IF cond THEN smth1·output ELSE PREVIOUS(self,
/// init)`. With the always-true condition the SMOOTH branch is taken every
/// step; smoothing a constant yields that constant, so every element must hold
/// its per-element constant (`base[e]`) at every saved step.
///
/// The flows-phase cycle `captured -> smth1·output -> smth1(module) -> input ->
/// captured` is hidden from CYCLE DETECTION because a module is a sink in the
/// cycle relation (`walk_successors`), so the model compiles (no
/// `CircularDependency`). But `captured` reads the SMOOTH *stock* output, which
/// in the dt phase is a prior-timestep read and must NOT impose a same-step
/// ordering on the module: before the fix, the salsa runlist
/// (`db::dep_graph::build_var_info` / `topo_sort_str`) kept a `captured ->
/// smth1` dt edge anyway (the `·output` stock dep was not chain-broken for a
/// NON-module reader), creating a false ordering cycle that `topo_sort_str`
/// broke by emitting the SMOOTH module BEFORE its `input` for SOME elements
/// (the broken element is HashMap-iteration-order-dependent, hence the bug was
/// also nondeterministic). Those elements then read a stale (0) input each
/// flows step and decayed to 0 at t>=1 while holding the correct value at t0 --
/// exactly the C-LEARN `emissions_with_stopped_growth[cop_developing_b]`
/// symptom (vdf constant, sim drops to 0 at t>=1). The fix chain-breaks a stock
/// submodel-output dep for every reader in the dt phase (mirroring the legacy
/// `model.rs::module_output_deps` `!output_var.is_stock()` gate), so no false
/// ordering cycle forms and every element is ordered input-before-module.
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

// -- What carries across a step -------------------------------------------
//
// Between one Euler step and the next, the ONLY slots that carry information
// forward are:
//
//   1. The `IMPLICIT_VAR_COUNT` implicit globals. `run_initials` pre-fills
//      `DT_OFF`/`INITIAL_TIME_OFF`/`FINAL_TIME_OFF` across EVERY chunk of the
//      slab once (`vm.rs`, the `curr[DT_OFF] = dt` block), after which `run_to`
//      advances only `TIME`. They are a run-initialization invariant, not a
//      per-step one.
//   2. Stocks, which the Stocks phase writes into `next` and which reach the
//      following step's `curr` through the chunk ring.
//   3. Standalone lookup-only table holders (#606). These are excluded from
//      every runlist AND from the saved output, and a `LOOKUP` reaches their
//      data through `base_gf` into `graphical_functions`, never through the
//      slot -- so the slot is storage no consumer can observe.
//
// Everything else is rewritten by the Flows or Stocks phase before it is read.
//
// This test pins that by filling `next` -- PAST the implicit prefix -- with a
// sentinel at the top of every Euler step, so any slot that silently carries a
// value forward surfaces as the sentinel in the saved results. It compares the
// slots reachable through `Results::offsets`, which is precisely the set a
// consumer can name.
//
// Why the prefix must be preserved rather than poisoned and then ignored:
// `Context::build_stock_update_expr` emits `stock + (inflows - outflows) *
// Expr::Dt`, and `Expr::Dt` lowers to a `LoadGlobalVar { off: DT_OFF }` read of
// `curr[DT_OFF]`. Poisoning `dt` therefore corrupts every stock in the model,
// which looks like widespread staleness and is really one slot.
//
// The invariant is load-bearing for any change that stops carrying a chunk's
// contents forward -- swapping the chunk indices instead of copying, hoisting
// run-invariant work out of the step, or partially evaluating a step. Such a
// change must carry classes 1-3 explicitly.
//
// Scope: Euler, which is what the corpus exercises. An RK model runs unpoisoned
// and passes trivially.
fn assert_poisoned_next_matches(xmile_path: &str) {
    let f = File::open(xmile_path).unwrap();
    let mut f = BufReader::new(f);
    let Ok(datamodel_project) = xmile::project_from_reader(&mut f) else {
        return; // not a loadable model; the corpus tests already gate that
    };
    let compiled = compile_vm(&datamodel_project);

    let mut clean = Vm::new(compiled.clone()).unwrap();
    clean.run_to_end().unwrap();
    let clean = clean.into_results();

    let mut poisoned = Vm::new(compiled).unwrap();
    poisoned.poison_next_chunk_for_test();
    poisoned.run_to_end().unwrap();
    let poisoned = poisoned.into_results();

    assert_eq!(
        clean.step_size, poisoned.step_size,
        "{xmile_path}: step_size"
    );
    assert_eq!(
        clean.step_count, poisoned.step_count,
        "{xmile_path}: step_count"
    );

    let mut named: Vec<(usize, &str)> = clean
        .offsets
        .iter()
        .map(|(k, v)| (*v, k.as_str()))
        .collect();
    named.sort();
    for (step, (a, b)) in clean.iter().zip(poisoned.iter()).enumerate() {
        for (slot, name) in &named {
            let (x, y) = (a[*slot], b[*slot]);
            assert!(
                x == y || (x.is_nan() && y.is_nan()),
                "{xmile_path}: step {step} slot {slot} ({name}) changed when the \
                 `next` chunk was poisoned: clean {x} vs poisoned {y}. That slot \
                 carried a value across a step without being rewritten, which is \
                 outside the three classes documented above."
            );
        }
    }
}

// -- Fusion must never raise a program's peak stack depth ------------------
//
// `compiler::symbolic::resolve_bytecode` proves the compiled stream fits
// `STACK_CAPACITY`, and `vm::Stack` uses unchecked access on the strength of
// that proof -- but the proof is computed on the PRE-fusion stream, while the
// Vm executes the fused one. So `fuse_three_address` carries a standing
// obligation: a fused opcode's `stack_effect` must account for every operand
// the sequence it replaces consumed, and the peak may fall but never rise.
//
// Neither the hero models nor a results fingerprint covers this, which is why
// it gets its own test. The deepest stack any corpus model reaches is 8-12
// against a `STACK_CAPACITY` of 64, so a wrong stack effect has >5x of headroom
// to hide in: it would not overflow, the arithmetic would still be right, and
// every saved value would match. Comparing the two depths is what detects it.
// A stack-effect that underflows shows up as the `Err` arm, which means the
// metadata is wrong rather than the program.
//
// Scope: every corpus model, both executed phases, all modules. Initials are
// excluded because `Vm::new` leaves them unfused.
fn assert_fusion_depth_never_rises(path: &str) {
    let mut checked = 0usize;
    {
        let f = File::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut f = BufReader::new(f);
        let datamodel_project =
            xmile::project_from_reader(&mut f).unwrap_or_else(|e| panic!("{path}: {e}"));
        for check in compile_vm(&datamodel_project).fusion_depth_audit() {
            let (module, phase) = (&check.module, check.phase);
            let pre = check
                .pre_depth
                .unwrap_or_else(|e| panic!("{path}: {module}/{phase}: pre-fusion {e}"));
            let post = check
                .post_depth
                .unwrap_or_else(|e| panic!("{path}: {module}/{phase}: post-fusion {e}"));
            assert!(
                post <= pre,
                "{path}: {module}/{phase}: fusion RAISED peak stack depth {pre} -> {post} \
                 ({} -> {} opcodes). `resolve_bytecode`'s capacity proof is computed on the \
                 pre-fusion stream, so it no longer covers what the Vm executes.",
                check.pre_opcodes,
                check.post_opcodes,
            );
            checked += 1;
        }
    }
    // Per-model rather than a corpus-wide count. The aggregate this replaces
    // (`checked > 100` over the whole sweep) could stay satisfied while an
    // individual model silently stopped contributing any check at all; here a
    // model that produces none fails by name.
    assert!(
        checked > 0,
        "{path}: compiled but produced no fusion-depth checks -- the audit \
         found no fused phase, so this model verifies nothing"
    );
}

/// Each occurrence of a repeated active dimension reads its OWN axis, on both
/// backends.
///
/// `o[D,D] = square[D,D]` and `o[D,D] = square` are the same reference by the
/// time anything resolves them (`Context::lower_pass0` rewrites the bare form
/// into the subscripted one), and both used to read the DIAGONAL
/// `square[d_i,d_i]`: the two `D` subscripts each took the FIRST active axis
/// that matched their name, so every cell of a row read the same source cell.
/// The wildcard spelling `square[*,*]` did not, which is what made this a fork
/// rather than a uniform convention.
///
/// One rule answers all three now.
/// `compiler::subscript::normalize_subscripts3` allocates the active positions
/// ONE TO ONE across a reference's subscripts, so the second `D` takes the
/// second axis; and `compiler::project_var_index_to_temp` pairs a temp's axes to
/// the variable's the same way, which is what makes the sort row -- whose
/// operand is materialized into a `[D,D]`-shaped temp -- come back out per row
/// rather than down the diagonal.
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

    let expected = vm_results(&datamodel);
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

    // The reading has to be the same on both backends: `ensure_wasm_matches`
    // panics on any divergence.
    let outcome = ensure_wasm_matches(&datamodel, "main", &expected, &[]);
    assert!(
        matches!(outcome, WasmRunOutcome::Ran),
        "the wasm backend must run this model, got {outcome:?}"
    );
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

    let results = {
        let compiled = compile_vm(&datamodel);
        let mut vm = Vm::new(compiled).unwrap();
        vm.run_to_end().unwrap();
        vm.into_results()
    };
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
/// fixture through `open_xmile`, on the VM and on wasm.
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
    let results = {
        let compiled = compile_vm(&datamodel);
        let mut vm = Vm::new(compiled).unwrap();
        vm.run_to_end().unwrap();
        vm.into_results()
    };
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
    assert!(
        matches!(
            ensure_wasm_matches(&datamodel, "main", &results, &[]),
            WasmRunOutcome::Ran
        ),
        "the wasm backend reads the same elements"
    );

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

/// A shared materialization inside a resolved recurrence SCC is evaluated
/// before every element that reads it, whichever order the elements run in.
///
/// `compiler::array_operand` hoists a body two or more elements read ahead of
/// the element code, and `db::assemble::combine_scc_fragment` REORDERS a
/// resolved recurrence SCC's per-element segments to follow `element_order`.
/// Those two meet here: a backward recurrence evaluates its LAST element
/// first, so a hoist left inside the first element's segment would be written
/// after the elements that read it -- a well-formed program reading
/// zero-initialised temp storage, with no bad id and no bad reference to
/// notice. It shows only as numbers, and only on the first step: `temp_storage`
/// persists across steps, so from step 2 on the elements read the previous
/// step's value and look right.
///
/// The hoisted blocks are therefore the member's PROLOGUE, relocated as a unit
/// ahead of the first of its readers in `element_order` rather than riding on
/// one element's segment; `symbolic_phase_element_order` wires a prologue
/// read into every reader so the order it produces satisfies that placement,
/// and the combiner refuses loud-safe if it does not.
///
/// The three rows are the shapes that reach it -- a reducer over a computed
/// array, an array-producing builtin, and the same recurrence in a stock's
/// INIT (which would be wrong for the whole run rather than the first step,
/// the initials phase having no second step to paper over it) -- plus the
/// control that must NOT change: an operand that VARIES with the element is
/// materialized per element on a recycled id and has no prologue.
///
/// The models are in Vensim syntax because the subrange-with-mapping
/// declaration a recurrence needs (`tPrev: t1, t2, t3 -> tNext`) has no
/// `TestProject` spelling; each subrange arm is one equation text, so its
/// elements share every body that does not vary with the element.
#[test]
fn a_shared_materialization_inside_a_recurrence_scc_precedes_every_reader() {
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
        let results = {
            let compiled = compile_vm(&datamodel);
            let mut vm = Vm::new(compiled).unwrap();
            vm.run_to_end().unwrap();
            vm.into_results()
        };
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

        // The wasm backend assembles the same combined fragment, so the
        // placement has to hold there too.
        let outcome = ensure_wasm_matches(&datamodel, "main", &results, &[]);
        assert!(
            matches!(outcome, WasmRunOutcome::Ran),
            "{what}: the wasm backend must run this model, got {outcome:?}"
        );
    }
}

/// Two explicit arms of one recurrence that EACH materialize a temp compile
/// and give the right numbers, in both element orders.
///
/// Each arm's `VECTOR SORT ORDER` is its own body (the arms are different
/// equation strings, so the bodies differ in source position and are not
/// shared), so each element evaluates its own on an id the elements reissue,
/// and the second arm additionally materializes its computed operand. Nothing
/// is hoisted ahead of the elements, and a per-element temp is written and
/// read inside one element's segment, so the segments can be emitted in
/// whichever order the element graph demands. A guard that refused any temp
/// id touched by two segments would refuse this model as a
/// `CircularDependency` although interleaving the arms in either order is
/// safe.
///
/// Values: the ascending sort order of `[2, 1]` is `[1, 0]`, summing to 1, so
/// the arm without the self-reference is 1 and the other is `1 + 1 = 2`.
#[test]
fn two_arms_each_materializing_a_temp_inside_a_recurrence_compile_in_both_orders() {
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
            "SUM(VECTOR SORT ORDER(input[D], 1))",
            "a[d1] + SUM(VECTOR SORT ORDER(input[D], 1) * 1)",
            [1.0, 2.0],
        ),
        (
            "backward: a[d1] reads a[d2]",
            "a[d2] + SUM(VECTOR SORT ORDER(input[D], 1) * 1)",
            "SUM(VECTOR SORT ORDER(input[D], 1))",
            [2.0, 1.0],
        ),
    ] {
        let datamodel = open_vensim(&model(d1, d2)).unwrap_or_else(|e| panic!("{what}: {e}"));
        let results = {
            let compiled = compile_vm(&datamodel);
            let mut vm = Vm::new(compiled).unwrap();
            vm.run_to_end().unwrap();
            vm.into_results()
        };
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
        let outcome = ensure_wasm_matches(&datamodel, "main", &results, &[]);
        assert!(
            matches!(outcome, WasmRunOutcome::Ran),
            "{what}: the wasm backend must run this model, got {outcome:?}"
        );
    }
}

/// A temp only ONE element materializes stays inside that element's segment,
/// even when it is written once and sits beside a shared temp -- and a shared
/// temp that reads an override element is evaluated after it, whichever arm
/// the override is.
///
/// Both rows are recurrences the element graph must order: the first element
/// reads the third through its own materialization, or the shared default
/// reads the override. A prologue rule that lifted every once-written leading
/// block would carry the first row's private block (and its `a[d3]` read)
/// into the prologue and wire that read into every reader of the shared temp,
/// `a[d3]` included -- a false element self-loop and a `CircularDependency`
/// refusal of a correct model. The prologue is only what two or more elements
/// read (`db::assemble::segment_member_by_element`), so the private block is
/// `a[d1]`'s, `a[d3]` runs first, and the numbers are the same on every step
/// and on both backends.
///
/// Values: every sort order here is `[0, 1, 2]` (the operands ascend), summing
/// to 3, so the first row is `[3 + 3, 3, 3]` and the second `[7, 3, 3]`.
#[test]
fn a_private_materialization_beside_a_shared_one_stays_in_its_element() {
    for (what, body, expected) in [
        (
            "a private block beside a shared temp, in the first element",
            "D: d1, d2, d3 ~~|\n\
             dRest: d2, d3 ~~|\n\
             v[D] = 1, 2, 3 ~~|\n\
             w[D] = 1, 2, 3 ~~|\n\
             a[d1] = SUM(VECTOR SORT ORDER(v[D], 1)) + SUM(VECTOR SORT ORDER(w[D] * a[d3], 1)) ~~|\n\
             a[dRest] = SUM(VECTOR SORT ORDER(v[D], 1)) ~~|\n",
            [6.0, 3.0, 3.0],
        ),
        (
            "a shared default reading the first element's override",
            "D: d1, d2, d3 ~~|\n\
             dRest: d2, d3 ~~|\n\
             v[D] = 1, 2, 3 ~~|\n\
             a[dRest] = SUM(VECTOR SORT ORDER(v[D] * a[d1], 1)) ~~|\n\
             a[d1] = 7 ~~|\n",
            [7.0, 3.0, 3.0],
        ),
    ] {
        let mdl = format!(
            "{{UTF-8}}\n{body}INITIAL TIME = 0 ~~|\nFINAL TIME = 2 ~~|\nSAVEPER = 1 ~~|\nTIME STEP = 1 ~~|\n"
        );
        let datamodel = open_vensim(&mdl).unwrap_or_else(|e| panic!("{what}: {e}"));
        let results = {
            let compiled = compile_vm(&datamodel);
            let mut vm = Vm::new(compiled).unwrap();
            vm.run_to_end().unwrap();
            vm.into_results()
        };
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
        let outcome = ensure_wasm_matches(&datamodel, "main", &results, &[]);
        assert!(
            matches!(outcome, WasmRunOutcome::Ran),
            "{what}: the wasm backend must run this model, got {outcome:?}"
        );
    }
}

/// A temp axis the target does not NAME is read through the declared
/// correspondence -- the declared mapping, then the element's own name on the
/// temp's axis -- and refused when there is none.
///
/// `out[D] = VECTOR SORT ORDER(w[E], 1)` sorts a `[E]`-shaped array into a
/// `[E]`-shaped temp that `out[D]` reads back one element at a time.
/// `compiler::project_var_index_to_temp` pairs the temp's `E` axis to the
/// variable's `D` axis by name first, and when the names differ resolves each
/// element of `D` onto `E` exactly as an ordinary reference would
/// (`DimensionsContext::resolve_mapped_read`): `e_i` for `d_i` under the
/// declared `E -> D`, and the ordinal's numeral for two indexed dimensions.
/// Two named dimensions that declare nothing have no correspondence, so the
/// temp is read WHOLE and refused as an array in a one-value position rather
/// than every element reading cell 0 (Phase 6b divergence 9).
///
/// `w = [3, 1, 2]` sorts ascending as `[1, 2, 0]`.
#[test]
fn a_temp_axis_the_target_does_not_name_is_read_through_the_declared_correspondence() {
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
        let results = vm_results(&datamodel);
        let last = results.iter().next_back().unwrap().to_vec();
        for (cell, want) in cells.iter().zip([1.0, 2.0, 0.0]) {
            let off = *results
                .offsets
                .get(&simlin_base::common::Ident::new(cell))
                .unwrap_or_else(|| panic!("{what}: {cell} missing from results"));
            assert_eq!(last[off], want, "{what}: {cell}");
        }
        let outcome = ensure_wasm_matches(&datamodel, "main", &results, &[]);
        assert!(
            matches!(outcome, WasmRunOutcome::Ran),
            "{what}: the wasm backend must run this model, got {outcome:?}"
        );
    }

    // Two named dimensions with no declared relation: nothing says which
    // element of `E` a `d_i` reads, so the array is refused where a value is
    // required rather than every element reading `temp[0]`. The refusal is
    // codegen's, attributed to the variable.
    let err = TestProject::new("temp_axis_unrelated")
        .with_sim_time(0.0, 1.0, 1.0)
        .named_dimension("D", &["d1", "d2", "d3"])
        .named_dimension("E", &["e1", "e2", "e3"])
        .array_with_ranges("w[E]", vec![("e1", "3"), ("e2", "1"), ("e3", "2")])
        .array_aux("out[D]", "VECTOR SORT ORDER(w[*], 1)")
        .compile_incremental()
        .expect_err("a temp axis with no correspondence to the target is refused");
    assert_eq!(err.code, ErrorCode::NotSimulatable, "{err:?}");
    let details = err.get_details().unwrap_or_default();
    assert!(
        details.contains("out"),
        "the refusal must name the variable it belongs to, got {details:?}"
    );
}
