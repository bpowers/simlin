// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Simulation lifecycle FFI functions.
//!
//! Creating simulations, reference counting, running (to a time, to end,
//! initials), resetting, setting/clearing constant values, and reading values
//! and time series from simulation results.

use simlin_base::common::Ident;
use simlin_engine::simulation::Simulation;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double};
use std::ptr;
use std::sync::atomic::AtomicUsize;

use crate::ffi_error::SimlinError;
use crate::ffi_try;
use crate::lock_order::{OrderedMutex, Rank};
use crate::{
    clear_out_error, drop_c_string, ffi_error_from_engine, require_model, require_sim, store_error,
    store_ffi_error, SimState, SimlinErrorCode, SimlinModel, SimlinSim,
};

/// Internal/instrumentation variables (e.g. LTM `$time`, `$dt`) start
/// with `$` and should not be visible to callers.
fn is_internal_var(name: &str) -> bool {
    name.starts_with('$')
}

/// What the queries on loop scores need of the model as it was compiled: an edit
/// of the project after that changes none of it, so they answer for the results
/// they are asked about.
#[derive(Default)]
struct LoopData {
    /// By loop id, in the order the loops were emitted: the denominators of
    /// the relative scores are summed in it.
    partitions: simlin_engine::indexmap::IndexMap<String, Vec<Option<usize>>>,
    /// Lets a query name one element of a loop over an array (`r1[Boston]`).
    element_index: HashMap<String, simlin_engine::ltm_post::LoopElementIndex>,
    mode: Option<simlin_engine::db::LtmMode>,
}

/// Compiles a model for which the database is needed: one with a conveyor or a
/// queue, a run that is asked for its loops, and one that does not compile, for
/// what is said of it.
///
/// The contents and the database are taken as one: a build on the markers of
/// one revision and the inputs of another is wrong. They stay a pair for as long
/// as the database is held, with the contents' lock released, so their readers
/// do not wait for the compile.
fn compile_with_db(
    project: &crate::SimlinProject,
    model_name: &str,
    overlay: simlin_engine::db::LtmOverlay,
) -> (
    std::result::Result<Simulation, simlin_base::Error>,
    LoopData,
) {
    let (contents, mut db) = project.lock_contents_and_db();
    let Some(source_project) = db.current_source_project() else {
        return (
            Err(simlin_base::Error {
                kind: simlin_base::ErrorKind::Simulation,
                code: simlin_base::ErrorCode::NotSimulatable,
                details: Some("incremental compilation: no sync state available".to_string()),
                place: None,
            }),
            LoopData::default(),
        );
    };
    // Latch that this project has requested LTM at least once, while holding
    // the lock `get_errors` takes: it is what lets that ask for the overlay's
    // diagnostics (GH #466).
    if overlay == simlin_engine::db::LtmOverlay::On {
        project
            .ltm_requested
            .store(true, std::sync::atomic::Ordering::Release);
    }
    let simulation = Simulation::compile(&mut db, source_project, &contents, model_name, overlay);
    // A model with a conveyor or a queue has no loop scores
    // (docs/design/conveyors.md §9.6, queues.md §10.5), and
    // `simlin_sim_get_ltm_mode` says Disabled. The request is latched above all
    // the same, so `simlin_project_get_errors` says why there are none.
    let has_scores = simulation
        .as_ref()
        .is_ok_and(|simulation| simulation.has_loop_scores(overlay));
    let canonical = simlin_base::canonicalize(model_name);
    let model = source_project.models(&*db).get(canonical.as_ref()).copied();
    let loops = match model.filter(|_| has_scores) {
        Some(model) => {
            let crate::analysis::LtmSnapshots {
                loop_partitions,
                loop_element_index,
                mode,
            } = crate::analysis::ltm_snapshots(&db, source_project, model, model_name);
            LoopData {
                partitions: loop_partitions,
                element_index: loop_element_index,
                mode: Some(mode),
            }
        }
        None => LoopData::default(),
    };
    (simulation, loops)
}

/// Creates a new simulation context
///
/// `enable_ltm` requests Loops That Matter instrumentation. For an ordinary
/// model this produces a sim whose results carry the LTM link/loop-score
/// series. For a model containing a conveyor or queue stock, LTM is a
/// documented degradation: the flow-to-stock link score treats a stock's net
/// flow as its rate of change (plain INTEG), which neither special stock is,
/// so the sim is created WITHOUT LTM instrumentation and
/// `simlin_sim_get_ltm_mode` reports `Disabled`. `enable_ltm = true` is still
/// honored as a request in that case:
/// `simlin_project_get_errors` will surface a `ConveyorLtmDegraded` /
/// `QueueLtmDegraded` `Warning` naming the offending stock, so the caller learns
/// why scores are absent instead of the request being silently dropped.
///
/// A model that does not compile still gets a simulation: the failure is
/// kept and reported by the first call that runs it (`simlin_sim_run_to`,
/// `simlin_sim_run_to_end`), so `simlin_project_get_errors`, not a NULL
/// here, is how a host learns before running that a model cannot run.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_new(
    model: *mut SimlinModel,
    enable_ltm: bool,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinSim {
    clear_out_error(out_error);
    let model_ref = match require_model(model) {
        Ok(m) => m,
        Err(err) => {
            crate::store_anyhow_error(out_error, err);
            return ptr::null_mut();
        }
    };
    let project_ref = &*model_ref.project;
    let overlay = simlin_engine::db::LtmOverlay::from(enable_ltm);

    // An ordinary model without loops asked for compiles from the contents
    // alone, so it waits for no one who has the database, and no one waits for
    // it.
    let ready = (!enable_ltm).then(|| project_ref.compilation(&model_ref.model_name).1);
    let (simulation, loops) = match ready.as_ref().and_then(|c| c.simulation()) {
        Some(simulation) => (Ok(simulation.clone()), LoopData::default()),
        None => compile_with_db(project_ref, &model_ref.model_name, overlay),
    };
    let (run, run_error) = match simulation.as_ref().map(Simulation::run) {
        Ok(Ok(run)) => (Some(run), None),
        Ok(Err(err)) => (None, Some(err)),
        Err(err) => (None, Some(err.clone())),
    };
    let simulation = simulation.ok();

    crate::model_ref(model);
    let sim = Box::new(SimlinSim {
        model: model_ref as *const _,
        enable_ltm,
        state: OrderedMutex::new(
            Rank::SimState,
            SimState {
                simulation,
                run,
                run_error,
                results: None,
                overrides: HashMap::new(),
                loop_partitions: loops.partitions,
                loop_element_index: loops.element_index,
                ltm_mode: loops.mode,
                cached_rel_loop_scores: None,
            },
        ),
        ref_count: AtomicUsize::new(1),
    });

    Box::into_raw(sim)
}

/// Increments the reference count of a simulation
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_ref(sim: *mut SimlinSim) {
    crate::sim_ref(sim);
}

/// Decrements the reference count and frees the simulation if it reaches zero
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_unref(sim: *mut SimlinSim) {
    crate::sim_unref(sim);
}

/// Runs the simulation to a specified time
///
/// Every step at or before `time` is evaluated, and the simulation rests at
/// the next step, not yet evaluated, which is what `simlin_sim_get_value`
/// then reads; after the final step that is one step past the stop time, and
/// a further call takes no step.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_run_to(
    sim: *mut SimlinSim,
    time: c_double,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let mut state = sim_ref.state.lock().unwrap();
    if let Some(ref mut run) = state.run {
        if let Err(err) = run.run_to(time) {
            store_ffi_error(out_error, ffi_error_from_engine(&err));
        }
    } else if let Some(ref err) = state.run_error {
        store_ffi_error(out_error, ffi_error_from_engine(err));
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation has not been initialised with a run"),
        );
    }
}

/// Runs the simulation to completion
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_run_to_end(
    sim: *mut SimlinSim,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let mut state = sim_ref.state.lock().unwrap();
    if let Some(mut run) = state.run.take() {
        match run.run_to_end() {
            Ok(_) => {
                state.results = Some(run.into_results());
                state.cached_rel_loop_scores = None;
            }
            Err(err) => {
                state.run = Some(run);
                store_ffi_error(out_error, ffi_error_from_engine(&err));
            }
        }
    } else if state.results.is_none() {
        if let Some(ref err) = state.run_error {
            store_ffi_error(out_error, ffi_error_from_engine(err));
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("simulation has not been initialised with a run"),
            );
        }
    }
}

/// Gets the number of time steps in the results
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_stepcount(
    sim: *mut SimlinSim,
    out_count: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_count.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_count pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let state = sim_ref.state.lock().unwrap();
    if let Some(ref results) = state.results {
        *out_count = results.step_count;
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation has no results; run the simulation first"),
        );
    }
}

/// Resets the simulation to its initial state
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_reset(sim: *mut SimlinSim, out_error: *mut *mut SimlinError) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));

    let mut state = sim_ref.state.lock().unwrap();
    state.results = None;
    state.cached_rel_loop_scores = None;

    if let Some(ref mut run) = state.run {
        run.reset();
    } else if let Some(ref simulation) = state.simulation {
        match simulation.run() {
            Ok(mut run) => {
                for (&column, &val) in &state.overrides {
                    if let Err(err) = run.set_column(column, val) {
                        store_ffi_error(out_error, ffi_error_from_engine(&err));
                        return;
                    }
                }
                state.run = Some(run);
                state.run_error = None;
            }
            Err(err) => {
                store_ffi_error(out_error, ffi_error_from_engine(&err));
            }
        }
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation was never successfully compiled"),
        );
    }
}

/// Runs just the initial-value evaluation phase of the simulation.
///
/// After calling this, `simlin_sim_get_value` can read the t=0 values.
/// Calling this multiple times is safe (it is idempotent).
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_run_initials(
    sim: *mut SimlinSim,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let mut state = sim_ref.state.lock().unwrap();
    if let Some(ref mut run) = state.run {
        if let Err(err) = run.run_initials() {
            store_ffi_error(out_error, ffi_error_from_engine(&err));
        }
    } else if let Some(ref err) = state.run_error {
        store_ffi_error(out_error, ffi_error_from_engine(err));
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation has not been initialised with a run"),
        );
    }
}

/// Gets a single value from the simulation
///
/// After `simlin_sim_run_to`, the value in the state the simulation rests in:
/// the next step, not yet evaluated (its stocks integrated, its flows and
/// auxiliaries computed from them); after the final step, one step past the
/// stop time. After `simlin_sim_run_to_end`, the last saved row.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `name` must be a valid C string
/// - `result` must be a valid pointer to a double
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_value(
    sim: *mut SimlinSim,
    name: *const c_char,
    out_value: *mut c_double,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_value.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_value pointer must not be NULL"),
        );
        return;
    }
    if name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let canon_name = match CStr::from_ptr(name).to_str() {
        Ok(s) => Ident::new(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };

    let state = sim_ref.state.lock().unwrap();
    if let Some(ref run) = state.run {
        if let Some(column) = run.column(&canon_name) {
            *out_value = run.value(column);
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::UnknownDependency).with_message(format!(
                    "variable '{}' is not available in the simulation",
                    canon_name
                )),
            );
        }
    } else if let Some(ref results) = state.results {
        if let Some(&offset) = results.offsets.get(&canon_name) {
            if let Some(last_row) = results.iter().next_back() {
                *out_value = last_row[offset];
            } else {
                store_error(
                    out_error,
                    SimlinError::new(SimlinErrorCode::Generic)
                        .with_message("simulation results are empty"),
                );
            }
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::UnknownDependency).with_message(format!(
                    "variable '{}' not found in simulation results",
                    canon_name
                )),
            );
        }
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation has no run and no results; run the simulation first"),
        );
    }
}

/// Sets a persistent value for a simple constant variable by name.
///
/// The value persists across `simlin_sim_reset`. Call `simlin_sim_clear_values`
/// to remove all overrides and restore compiled defaults.
///
/// Can be called after `simlin_sim_run_to_end` too: the value is kept, and set
/// in the run that a reset makes.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `name` must be a valid C string
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_set_value(
    sim: *mut SimlinSim,
    name: *const c_char,
    val: c_double,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let canon_name = match CStr::from_ptr(name).to_str() {
        Ok(s) => Ident::new(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };

    let mut state = sim_ref.state.lock().unwrap();
    if let Some(ref mut run) = state.run {
        match run.set_value(&canon_name, val) {
            Ok(column) => {
                state.overrides.insert(column, val);
            }
            Err(err) => {
                store_ffi_error(out_error, ffi_error_from_engine(&err));
            }
        }
    } else if let Some(ref simulation) = state.simulation {
        if let Some(column) = simulation.column(&canon_name) {
            if !simulation.is_settable(column) {
                let err = simlin_base::Error {
                    code: simlin_base::ErrorCode::BadOverride,
                    kind: simlin_base::ErrorKind::Simulation,
                    details: Some(format!(
                        "cannot set value of '{}': not a simple constant",
                        canon_name
                    )),
                    place: None,
                };
                store_ffi_error(out_error, ffi_error_from_engine(&err));
                return;
            }
            state.overrides.insert(column, val);
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::DoesNotExist).with_message(format!(
                    "variable '{}' not found in compiled simulation",
                    canon_name
                )),
            );
        }
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation was never successfully compiled"),
        );
    }
}

/// Clears all constant value overrides, restoring original compiled values.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_clear_values(
    sim: *mut SimlinSim,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let mut state = sim_ref.state.lock().unwrap();
    state.overrides.clear();
    if let Some(ref mut run) = state.run {
        run.clear_values();
    }
}

/// Sets the value for a simple-constant variable at the last saved timestep
/// by data-buffer offset.
///
/// This edits the LAST ROW of the saved results table in place -- it is only
/// usable after `simlin_sim_run_to_end` has produced results, and it does NOT
/// stage an override for the next `simlin_sim_reset` (use
/// `simlin_sim_set_value` for the persistent-override contract).
///
/// The offset is validated the same way `simlin_sim_set_value` validates a
/// name: only a number written in the model is writable; any computed
/// variable's offset rejects with `BadOverride` so saved simulation output
/// cannot be silently rewritten.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_set_value_by_offset(
    sim: *mut SimlinSim,
    offset: usize,
    val: c_double,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let mut state = sim_ref.state.lock().unwrap();
    let is_settable = state.is_settable(offset);
    if let Some(ref mut results) = state.results {
        if results.step_count == 0 || offset >= results.step_size {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic).with_message(format!(
                    "offset {} is out of bounds for step size {}",
                    offset, results.step_size
                )),
            );
            return;
        }
        if !is_settable {
            // Same gate as simlin_sim_set_value: computed columns (flows, stocks, LTM scores, conveyor/queue
            // pass-driven flows) are simulation output, not inputs, and must
            // not be silently rewritable in the saved results.
            let err = simlin_base::Error {
                code: simlin_base::ErrorCode::BadOverride,
                kind: simlin_base::ErrorKind::Simulation,
                details: Some(format!(
                    "cannot set value of offset {}: not a simple constant",
                    offset
                )),
                place: None,
            };
            store_ffi_error(out_error, ffi_error_from_engine(&err));
            return;
        }
        let idx = (results.step_count - 1) * results.step_size + offset;
        if let Some(slot) = results.data.get_mut(idx) {
            *slot = val;
            // Defensive invalidation: only constant slots are writable now,
            // and a constant is never a `loop_score` input to the cached
            // relative loop scores -- but dropping the cache is cheap (the
            // next FFI call recomputes lazily) and keeps this write path
            // trivially safe against future loosening of the gate.
            state.cached_rel_loop_scores = None;
            return;
        }
    }

    store_error(
        out_error,
        SimlinError::new(SimlinErrorCode::Generic)
            .with_message("simulation does not have results to update"),
    );
}

/// Gets the column offset for a variable by name
///
/// Returns the column offset for a variable name at the current context, or -1 if not found.
/// This canonicalizes the name and resolves in the run if present, otherwise in results.
/// Intended for debugging/tests to verify name->offset resolution.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `name` must be a valid C string
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_offset(
    sim: *mut SimlinSim,
    name: *const c_char,
    out_offset: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_offset.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_offset pointer must not be NULL"),
        );
        return;
    }
    if name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let canon_name = match CStr::from_ptr(name).to_str() {
        Ok(s) => Ident::new(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };

    let state = sim_ref.state.lock().unwrap();
    if let Some(ref run) = state.run {
        if let Some(column) = run.column(&canon_name) {
            *out_offset = column;
            return;
        }
    } else if let Some(ref results) = state.results {
        if let Some(&off) = results.offsets.get(&canon_name) {
            *out_offset = off;
            return;
        }
    }

    store_error(
        out_error,
        SimlinError::new(SimlinErrorCode::DoesNotExist)
            .with_message(format!("variable '{}' was not found", canon_name)),
    );
}

/// Gets the number of simulation-level variable names (flattened offsets).
///
/// Available immediately after `simlin_sim_new` (no simulation run needed).
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_var_count(
    sim: *mut SimlinSim,
    out_count: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_count.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_count pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let state = sim_ref.state.lock().unwrap();

    if let Some(ref run) = state.run {
        *out_count = run.names().iter().filter(|n| !is_internal_var(n)).count();
    } else if let Some(ref results) = state.results {
        *out_count = results
            .offsets
            .keys()
            .filter(|k| !is_internal_var(k.as_str()))
            .count();
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation was never successfully compiled"),
        );
    }
}

/// Gets the simulation-level variable names (flattened offsets).
///
/// Available immediately after `simlin_sim_new` (no simulation run needed).
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `result` must be a valid pointer to an array of at least `max` char pointers
/// - The returned strings are owned by the caller and must be freed with simlin_free_string
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_var_names(
    sim: *mut SimlinSim,
    result: *mut *mut c_char,
    max: usize,
    out_written: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_written.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_written pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let state = sim_ref.state.lock().unwrap();

    let mut names_vec: Vec<String> = if let Some(ref run) = state.run {
        run.names()
            .into_iter()
            .filter(|n| !is_internal_var(n))
            .collect()
    } else if let Some(ref results) = state.results {
        results
            .offsets
            .keys()
            .filter(|k| !is_internal_var(k.as_str()))
            .map(|k| k.as_str().to_string())
            .collect()
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation was never successfully compiled"),
        );
        return;
    };

    if max == 0 {
        *out_written = names_vec.len();
        return;
    }

    if result.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("result pointer must not be NULL when max > 0"),
        );
        return;
    }

    names_vec.sort();

    let count = names_vec.len().min(max);
    let mut allocated: Vec<*mut c_char> = Vec::with_capacity(count);

    for (i, name) in names_vec.iter().take(count).enumerate() {
        let c_string = match CString::new(name.as_str()) {
            Ok(s) => s,
            Err(_) => {
                for ptr in allocated {
                    drop_c_string(ptr);
                }
                store_error(
                    out_error,
                    SimlinError::new(SimlinErrorCode::Generic).with_message(
                        "variable name contains interior NUL byte and cannot be converted",
                    ),
                );
                return;
            }
        };
        let raw = c_string.into_raw();
        allocated.push(raw);
        *result.add(i) = raw;
    }

    *out_written = count;
}

/// Gets a time series for a variable
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `name` must be a valid C string
/// - `results_ptr` must point to allocated memory of at least `len` doubles
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_series(
    sim: *mut SimlinSim,
    name: *const c_char,
    results_ptr: *mut c_double,
    len: usize,
    out_written: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_written.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("out_written pointer must not be NULL"),
        );
        return;
    }
    if results_ptr.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("results pointer must not be NULL"),
        );
        return;
    }
    if name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let sim_ref = ffi_try!(out_error, require_sim(sim));
    let name = match CStr::from_ptr(name).to_str() {
        Ok(s) => Ident::new(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };

    let state = sim_ref.state.lock().unwrap();
    if let Some(ref run) = state.run {
        if let Some(series) = run.series(&name) {
            let count = std::cmp::min(series.len(), len);
            for (i, &val) in series.iter().take(count).enumerate() {
                *results_ptr.add(i) = val;
            }
            *out_written = count;
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::DoesNotExist)
                    .with_message(format!("series '{}' not found in the simulation", name)),
            );
        }
    } else if let Some(ref results) = state.results {
        if let Some(&offset) = results.offsets.get(&name) {
            let count = std::cmp::min(results.step_count, len);
            for (i, row) in results.iter().take(count).enumerate() {
                *results_ptr.add(i) = row[offset];
            }
            *out_written = count;
        } else {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::DoesNotExist)
                    .with_message(format!("series '{}' not found in results", name)),
            );
        }
    } else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("simulation has no results; run the simulation first"),
        );
    }
}
