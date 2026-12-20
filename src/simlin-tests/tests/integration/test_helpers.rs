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
use simlin_engine::Vm;
use simlin_engine::db::LtmSyntheticVar;
use simlin_engine::ltm::CausalGraph;
use simlin_engine::simulation::Simulation;

/// Columns that are vendor-specific or otherwise not important for
/// simulation correctness.
const IGNORABLE_COLS: &[&str] = &["saveper", "initial_time", "final_time", "time_step"];

/// Check if a variable name is a Vensim-specific internal delay/smooth variable.
/// These have formats like "#d8>DELAY3#[A1]" or "#d8>DELAY3>RT2#[A1]".
fn is_vensim_internal_module_var(name: &str) -> bool {
    name.starts_with('#') && name.contains('>')
}

/// Check if a variable name is an implicit module variable created by
/// builtins_visitor for SMOOTH/DELAY/TREND/etc. These names start with
/// "$\u{205A}" (dollar sign + two dot punctuation) and are internal
/// implementation details whose initial values may legitimately differ
/// across compilation paths due to evaluation order differences.
fn is_implicit_module_var(name: &str) -> bool {
    name.starts_with("$\u{205A}")
}

/// What a run of `project`'s `main` gives, made as every host makes one
/// (`simulation::Simulation` says on which engine).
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
#[allow(dead_code)]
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
        // Skip implicit module variables (from SMOOTH/DELAY/TREND
        // expansion). These internal variables may legitimately have
        // different initial values across compilation paths due to
        // evaluation order differences.
        if is_implicit_module_var(ident.as_str()) {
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
#[allow(dead_code)]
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

/// What the bytecode VM gives for a model, whichever engine a host runs it on,
/// with a conveyor's or a queue's plans attached: an un-attached plan set would
/// simulate the driven outflows as their (empty) equations and silently produce
/// zeros.
#[allow(dead_code)]
pub fn vm_results_for_special(
    datamodel: &simlin_base::datamodel::Project,
    model_name: &str,
) -> Results {
    let mut vm = simlin_engine::queue_compile::build_vm(datamodel, model_name)
        .expect("the bytecode compiler takes the model");
    vm.run_to_end().expect("the VM runs the model");
    vm.into_results()
}

/// Owned, `'static` inputs for the element-level LTM discovery
/// production path. `ltm_finding::discover_loops_with_graph` borrows all
/// of these by reference; bundling them as owned values lets a caller move the
/// whole bundle into a worker-thread closure (`ltm_discovery_large_models.rs`).
///
/// All fields are owned data, so the returned value is naturally
/// `'static` (no borrows) -- no `Box::leak` is needed to produce it.
///
/// `vm_results` is the LTM-discovery-mode VM oracle; `causal_graph`,
/// `stocks`, `ltm_vars`, and `dims` are the four structural inputs `discover_loops_with_graph` accepts in production
/// (assembled exactly as `analysis.rs::run_ltm_pipeline` does).
#[allow(dead_code)]
pub struct LtmDiscoveryInputs {
    pub vm_results: Results,
    pub causal_graph: CausalGraph,
    pub stocks: Vec<Ident<Canonical>>,
    pub ltm_vars: Vec<LtmSyntheticVar>,
    pub dims: Vec<datamodel::Dimension>,
    /// Per-variable declared dims + dimension-mapping context the A2A
    /// expansion projects each Bare score's from-node through (GH #754); built
    /// through the production decision (`analysis::build_link_expansion_context`).
    pub expansion: simlin_engine::ltm_finding::LinkExpansionContext,
    /// Emission-derived per-sub-model output-port set the per-exit-port
    /// recompute needs (GH #698); built through the production decision.
    pub sub_model_output_ports: simlin_engine::ltm_finding::SubModelOutputPorts,
}

/// Compile (LTM discovery mode), simulate via the bytecode VM, and
/// assemble the element-level discovery inputs for an arbitrary
/// datamodel project.
///
/// Mirrors the production discovery path in
/// `analysis.rs::run_ltm_pipeline`: the element-level `CausalGraph` (via
/// `model_element_causal_edges` + `causal_graph_from_element_edges`),
/// the element-level `stocks` list, the `LtmSyntheticVar` metadata, and
/// the project dimensions -- the four arguments
/// `ltm_finding::discover_loops_with_graph` receives in production. The
/// salsa-borrowed values are cloned into owned ones so the bundle is
/// `'static`.
///
/// Imperative Shell: drives the salsa compile pipeline and the VM.
#[allow(dead_code)]
pub fn ltm_discovery_inputs(
    datamodel: &simlin_base::datamodel::Project,
    model_name: &str,
) -> LtmDiscoveryInputs {
    use simlin_engine::db::{
        SimlinDb, causal_graph_from_element_edges_with_modules, compile_project_incremental,
        model_element_causal_edges, model_ltm_variables, project_datamodel_dims,
        set_project_ltm_discovery_mode, sync_from_datamodel_incremental,
    };

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, datamodel, None);
    set_project_ltm_discovery_mode(&mut db, sync.project, true);
    let compiled = compile_project_incremental(
        &db,
        sync.project,
        model_name,
        simlin_engine::db::LtmOverlay::On,
    )
    .expect("project should compile with LTM discovery enabled");

    let mut vm = Vm::new(compiled).expect("LTM VM construction should succeed");
    vm.run_to_end()
        .expect("LTM simulation should run to completion");
    let vm_results = vm.into_results();

    // Assemble the element-level discovery inputs exactly as the
    // production path does -- see `analysis.rs::run_ltm_pipeline`. These
    // four salsa-tracked results are `returns(ref)` (they borrow `db`);
    // clone them into owned values so the bundle outlives `db`.
    let source_model = sync.models[model_name].source_model;
    let element_edges = model_element_causal_edges(&db, source_model, sync.project);
    // Mirror production (`run_ltm_pipeline`): the module-enriched element-level
    // graph + the emission-derived output-port map, so the per-exit-port
    // recompute (GH #698) fires identically here.
    let causal_graph = causal_graph_from_element_edges_with_modules(
        &db,
        source_model,
        sync.project,
        element_edges,
    );
    let stocks: Vec<Ident<Canonical>> =
        element_edges.stocks.iter().map(|s| Ident::new(s)).collect();
    let ltm_vars = model_ltm_variables(&db, source_model, sync.project)
        .vars
        .clone();
    let dims = project_datamodel_dims(&db, sync.project).clone();
    let expansion =
        simlin_engine::analysis::build_link_expansion_context(&db, source_model, sync.project);
    let sub_model_output_ports =
        simlin_engine::analysis::build_sub_model_output_ports(&db, sync.project);

    LtmDiscoveryInputs {
        vm_results,
        causal_graph,
        stocks,
        ltm_vars,
        dims,
        expansion,
        sub_model_output_ports,
    }
}

/// One LTM-instrumented run of `project`'s `main` model: the results, the
/// loop-id -> per-slot cycle-partition map that
/// `ltm_post::compute_rel_loop_scores` consumes, and the structurally
/// detected loops (id, node sequence, static polarity) the ids refer to.
#[allow(dead_code)]
pub struct LtmRun {
    pub results: Results,
    pub loop_partitions: simlin_engine::indexmap::IndexMap<String, Vec<Option<usize>>>,
    pub loops: Vec<simlin_engine::db::DetectedLoop>,
    /// The variable-level causal edges (`model_causal_edges`), as
    /// `(from, to)` pairs -- the graph the FFI's link listing is built over.
    pub edges: Vec<(String, String)>,
    /// The LTM derivation's own warnings, rendered.
    pub diagnostics: Vec<String>,
}

impl LtmRun {
    /// The id of the one detected loop whose node sequence names `variable`.
    #[allow(dead_code)]
    pub fn loop_through(&self, variable: &str) -> &str {
        let mut hits = self
            .loops
            .iter()
            .filter(|l| l.variables.iter().any(|v| v == variable));
        let found = hits
            .next()
            .unwrap_or_else(|| panic!("no detected loop passes through {variable:?}"));
        assert!(
            hits.next().is_none(),
            "more than one detected loop passes through {variable:?}"
        );
        &found.id
    }
}

/// Compile `project`'s `main` model with the LTM overlay on -- exhaustive
/// mode, or discovery (every causal edge scored) when `discovery` is set --
/// and run it to completion in the bytecode VM.
///
/// Imperative Shell: drives the salsa compile pipeline and the VM.
#[allow(dead_code)]
pub fn ltm_run(project: &datamodel::Project, discovery: bool) -> LtmRun {
    use simlin_engine::db::{
        SimlinDb, compile_project_incremental, model_causal_edges, model_detected_loops,
        model_ltm_variables, set_project_ltm_discovery_mode, sync_from_datamodel_incremental,
    };

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    if discovery {
        set_project_ltm_discovery_mode(&mut db, sync.project, true);
    }
    let compiled =
        compile_project_incremental(&db, sync.project, "main", simlin_engine::db::LtmOverlay::On)
            .expect("LTM-enabled compilation should succeed");
    let source_model = sync.models["main"].source_model;
    let ltm = model_ltm_variables(&db, source_model, sync.project);
    let loop_partitions = ltm.loop_partitions.clone();
    let diagnostics = ltm.diagnostics.iter().map(|d| format!("{d:?}")).collect();
    let loops = model_detected_loops(&db, source_model, sync.project).loops;
    let mut edges: Vec<(String, String)> = model_causal_edges(&db, source_model, sync.project)
        .edges
        .iter()
        .flat_map(|(from, tos)| tos.iter().map(move |to| (from.clone(), to.clone())))
        .collect();
    edges.sort();
    let mut vm = Vm::new(compiled).expect("Vm::new should succeed");
    vm.run_to_end().expect("Vm::run_to_end should succeed");
    LtmRun {
        results: vm.into_results(),
        loop_partitions,
        loops,
        edges,
        diagnostics,
    }
}

/// The saved series of results key `name` at element slot `slot` (`0` for a
/// scalar key; an arrayed key is registered once, by its bare name, at its
/// base slot), bounded to the run's real step count. Panics naming the
/// available keys when `name` is not a results key.
#[allow(dead_code)]
pub fn ltm_series(results: &Results, name: &str, slot: usize) -> Vec<f64> {
    let ident = results
        .offsets
        .keys()
        .find(|k| k.as_str() == name)
        .unwrap_or_else(|| {
            let mut keys: Vec<&str> = results.offsets.keys().map(|k| k.as_str()).collect();
            keys.sort_unstable();
            panic!("{name:?} is not a results key; have: {keys:?}")
        });
    let offset = results.offsets[ident] + slot;
    results.iter().map(|row| row[offset]).collect()
}

/// Model files that the corpus has had since the sweeps that break its models
/// made their lists. They come last: where a model is broken goes by its place, and
/// one more in the middle would have every other after it broken elsewhere. Add
/// one at the end.
const ADDED: [&str; 1] = ["test/conveyors/depreciate.stmx"];

/// Every model file under `test/`, sorted but for those that are [`ADDED`], by
/// its path from the checkout's root.
pub fn corpus() -> Vec<String> {
    let root = std::path::PathBuf::from("../..");
    let mut files = Vec::new();
    let mut dirs = vec![root.join("test")];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let model = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["mdl", "xmile", "stmx", "itmx"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            });
            if path.is_dir() {
                dirs.push(path);
            } else if model && let Ok(relative) = path.strip_prefix(&root) {
                files.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    files.sort();
    files.sort_by_key(|file| ADDED.iter().position(|added| file == added));
    files
}
