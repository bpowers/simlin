// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Model query FFI functions.
//!
//! Functions for inspecting models: reference counting, listing variables,
//! querying dependencies, retrieving causal links, and getting LaTeX equations.

use simlin_base::ast::equation_to_latex;
use simlin_base::datamodel::Equation;
use simlin_base::{canonicalize, datamodel};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::ptr;

use crate::ffi::SimlinLinks;
use crate::ffi_error::SimlinError;
use crate::ffi_try;
use crate::{
    clear_out_error, drop_c_string, require_model, store_anyhow_error, store_error,
    write_bytes_to_ffi_output, SimlinErrorCode, SimlinModel,
};

pub const SIMLIN_VARTYPE_STOCK: u32 = 1 << 0;
pub const SIMLIN_VARTYPE_FLOW: u32 = 1 << 1;
pub const SIMLIN_VARTYPE_AUX: u32 = 1 << 2;
pub const SIMLIN_VARTYPE_MODULE: u32 = 1 << 3;

fn matches_type_mask(var: &datamodel::Variable, type_mask: u32) -> bool {
    if type_mask == 0 {
        return true;
    }
    match var {
        datamodel::Variable::Stock(_) => type_mask & SIMLIN_VARTYPE_STOCK != 0,
        datamodel::Variable::Flow(_) => type_mask & SIMLIN_VARTYPE_FLOW != 0,
        datamodel::Variable::Aux(_) => type_mask & SIMLIN_VARTYPE_AUX != 0,
        datamodel::Variable::Module(_) => type_mask & SIMLIN_VARTYPE_MODULE != 0,
    }
}

/// Parse an optional C filter string into a canonicalized Rust string.
///
/// Returns `Ok(None)` for NULL or empty filters, `Ok(Some(..))` for valid
/// non-empty filters, and `Err(SimlinError)` for invalid UTF-8.
unsafe fn parse_filter(filter: *const c_char) -> Result<Option<String>, SimlinError> {
    if filter.is_null() {
        return Ok(None);
    }
    match CStr::from_ptr(filter).to_str() {
        Ok("") => Ok(None),
        Ok(s) => Ok(Some(canonicalize(s).into_owned())),
        Err(_) => Err(SimlinError::new(SimlinErrorCode::Generic)
            .with_message("filter string is not valid UTF-8")),
    }
}

/// Compile the model to a self-contained WebAssembly module plus its layout.
///
/// The emitted module exports its own linear `memory` and a `run` function
/// that executes the whole simulation in one call, writing step-major result
/// snapshots into a results region of its memory. This is an alternative to
/// the bytecode VM intended for fast, repeated re-simulation (e.g. interactive
/// parameter scrubbing): the host instantiates the module once and calls `run`
/// on every change.
///
/// Two buffers are returned via the malloc-return convention, each freed
/// separately with `simlin_free`:
/// - `out_wasm`/`out_wasm_len`: the wasm blob.
/// - `out_layout`/`out_layout_len`: a self-describing, length-prefixed layout
///   buffer (all integers little-endian): `n_slots` (u64), `n_chunks` (u64),
///   `results_offset` (u64), `count` (u32), then per entry `name_len` (u32) +
///   UTF-8 name + `offset` (u64). A host strides one variable's `n_chunks`-long
///   series from the results region using `results_offset`, `n_slots`, and the
///   variable's `offset` from this map.
///
/// Uses the project's persistent incremental compiler -- no `SimlinSim` is
/// required. Unchanged compilation reuses the same queries as VM creation when
/// the requested discovery mode matches the project setting.
/// Any compile or codegen failure stores a `SimlinError` and leaves both
/// output buffers NULL.
///
/// `ltm_enabled` selects the LTM overlay and latches the project's LTM
/// diagnostic request, as `simlin_sim_new` does. `ltm_discovery_mode` overrides
/// discovery for this compile only; the shared project's prior flag is restored
/// on success and failure. Special stocks follow the VM's expansion path and
/// LTM degradation contract.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `out_wasm`, `out_wasm_len`, `out_layout`, and `out_layout_len` must be
///   valid, non-null pointers
/// - `out_error` may be null
#[no_mangle]
pub unsafe extern "C" fn simlin_model_compile_to_wasm(
    model: *mut SimlinModel,
    ltm_enabled: bool,
    ltm_discovery_mode: bool,
    out_wasm: *mut *mut u8,
    out_wasm_len: *mut usize,
    out_layout: *mut *mut u8,
    out_layout_len: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_wasm.is_null()
        || out_wasm_len.is_null()
        || out_layout.is_null()
        || out_layout_len.is_null()
    {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("output pointers must not be NULL"),
        );
        return;
    }
    *out_wasm = ptr::null_mut();
    *out_wasm_len = 0;
    *out_layout = ptr::null_mut();
    *out_layout_len = 0;

    let model_ref = match require_model(model) {
        Ok(m) => m,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return;
        }
    };

    let project_ref = &*model_ref.project;
    let build = {
        // The contents and the db with them in it, as VM creation takes them,
        // so special-stock dispatch cannot observe markers from a different
        // revision than its source inputs.
        let (datamodel, mut db, source_project) = project_ref.loops_db();
        if ltm_enabled {
            project_ref
                .ltm_requested
                .store(true, std::sync::atomic::Ordering::Release);
        }
        // Discovery is per-call, unlike the project's persistent input.
        // Restore before inspecting the result so compilation errors cannot
        // leak the override into VM creation, analysis, or diagnostics.
        let prior_discovery = source_project.ltm_discovery_mode(&*db);
        simlin_engine::db::set_project_ltm_discovery_mode(
            &mut db,
            source_project,
            ltm_discovery_mode,
        );
        let build = simlin_engine::simulation::bytecode(
            &mut db,
            source_project,
            &datamodel,
            model_ref.model_name.as_str(),
            simlin_engine::db::LtmOverlay::from(ltm_enabled),
        );
        simlin_engine::db::set_project_ltm_discovery_mode(&mut db, source_project, prior_discovery);
        build
    };
    // Emission reads only the immutable compiled snapshot and its side plans;
    // release the project locks before doing this independent work.
    let artifact = match build
        .map_err(|e| {
            simlin_wasmgen::WasmGenError::Unsupported(format!(
                "wasmgen: incremental compile failed: {e}"
            ))
        })
        .and_then(|build| {
            simlin_wasmgen::compile_simulation_with_plans(
                &build.compiled,
                &build.conveyor_plans,
                &build.queue_plans,
            )
        }) {
        Ok(artifact) => artifact,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("wasm code generation failed: {err}")),
            );
            return;
        }
    };

    let layout_bytes = artifact.layout.serialize();

    // Write the wasm blob first. On its allocation failure `write_bytes_to_ffi_output`
    // stores the error and returns false; bail before touching the layout buffer.
    if !write_bytes_to_ffi_output(
        &artifact.wasm,
        out_wasm,
        out_wasm_len,
        out_error,
        "model wasm",
    ) {
        return;
    }
    // If the layout allocation fails, free the wasm buffer already handed out so
    // the caller is never left with one buffer set and the other NULL-but-leaked.
    if !write_bytes_to_ffi_output(
        &layout_bytes,
        out_layout,
        out_layout_len,
        out_error,
        "model wasm layout",
    ) {
        crate::memory::simlin_free(*out_wasm);
        *out_wasm = ptr::null_mut();
        *out_wasm_len = 0;
    }
}

/// Find a model by name in a datamodel, matching canonical names.
pub(crate) fn find_model_in_datamodel<'a>(
    datamodel: &'a datamodel::Project,
    model_name: &str,
) -> Option<&'a datamodel::Model> {
    let canonical = canonicalize(model_name);
    datamodel
        .models
        .iter()
        .find(|m| *canonicalize(&m.name) == *canonical)
}

/// Increments the reference count of a model
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
#[no_mangle]
pub unsafe extern "C" fn simlin_model_ref(model: *mut SimlinModel) {
    crate::model_ref(model);
}

/// Decrements the reference count and frees the model if it reaches zero
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
#[no_mangle]
pub unsafe extern "C" fn simlin_model_unref(model: *mut SimlinModel) {
    crate::model_unref(model);
}

/// Returns the resolved display name of this model.
///
/// The returned string is owned by the caller and must be freed with
/// `simlin_free_string`.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_name(
    model: *mut SimlinModel,
    out_error: *mut *mut SimlinError,
) -> *mut c_char {
    clear_out_error(out_error);
    let model_ref = match require_model(model) {
        Ok(m) => m,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return ptr::null_mut();
        }
    };
    match CString::new(model_ref.model_name.as_str()) {
        Ok(cs) => cs.into_raw(),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("model name contains interior NUL byte"),
            );
            ptr::null_mut()
        }
    }
}

/// Gets the number of datamodel-level variables in the model.
///
/// # Parameters
/// - `type_mask`: bitmask of `SIMLIN_VARTYPE_STOCK | FLOW | AUX | MODULE`. 0 means all types.
/// - `filter`: canonicalized substring match. NULL or empty = no filter.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_var_count(
    model: *mut SimlinModel,
    type_mask: u32,
    filter: *const c_char,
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

    let filter_str = match parse_filter(filter) {
        Ok(f) => f,
        Err(err) => {
            store_error(out_error, err);
            return;
        }
    };

    let model_ref = ffi_try!(out_error, require_model(model));
    let datamodel_locked = (*model_ref.project).datamodel.lock().unwrap();

    let dm_model = match find_model_in_datamodel(&datamodel_locked, &model_ref.model_name) {
        Some(m) => m,
        None => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::BadModelName)
                    .with_message(format!("model '{}' not found", model_ref.model_name)),
            );
            return;
        }
    };

    let count = dm_model
        .variables
        .iter()
        .filter(|v| matches_type_mask(v, type_mask))
        .filter(|v| {
            filter_str
                .as_ref()
                .is_none_or(|f| canonicalize(v.get_ident()).contains(f.as_str()))
        })
        .count();

    *out_count = count;
}

/// Gets the datamodel-level variable names from the model.
///
/// # Parameters
/// - `type_mask`: bitmask of `SIMLIN_VARTYPE_STOCK | FLOW | AUX | MODULE`. 0 means all types.
/// - `filter`: canonicalized substring match. NULL or empty = no filter.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `result` must be a valid pointer to an array of at least `max` char pointers
/// - The returned strings are owned by the caller and must be freed with simlin_free_string
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_var_names(
    model: *mut SimlinModel,
    type_mask: u32,
    filter: *const c_char,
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

    let filter_str = match parse_filter(filter) {
        Ok(f) => f,
        Err(err) => {
            store_error(out_error, err);
            return;
        }
    };

    let model_ref = ffi_try!(out_error, require_model(model));
    let datamodel_locked = (*model_ref.project).datamodel.lock().unwrap();

    let dm_model = match find_model_in_datamodel(&datamodel_locked, &model_ref.model_name) {
        Some(m) => m,
        None => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::BadModelName)
                    .with_message(format!("model '{}' not found", model_ref.model_name)),
            );
            return;
        }
    };

    let mut names: Vec<String> = dm_model
        .variables
        .iter()
        .filter(|v| matches_type_mask(v, type_mask))
        .filter(|v| {
            filter_str
                .as_ref()
                .is_none_or(|f| canonicalize(v.get_ident()).contains(f.as_str()))
        })
        .map(|v| canonicalize(v.get_ident()).into_owned())
        .collect();
    names.sort();

    if max == 0 {
        *out_written = names.len();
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

    let count = names.len().min(max);
    let mut allocated: Vec<*mut c_char> = Vec::with_capacity(count);

    for (i, name) in names.iter().take(count).enumerate() {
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

/// Gets the incoming links (dependencies) for a variable: the variables of
/// this model that its equations name, with the tables they look something up
/// in, or that a module is connected to. It answers for an equation in error
/// too, by the names it has. A read of another model's variable through a module instance
/// (`child.output`) is not a variable of this model and is not listed --
/// neither the composite nor the instance; a diagram draws that link to the
/// module box (`layout::rendered_dependency_ident`), this surface lists
/// variables.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `var_name` must be a valid C string
/// - `result` must be a valid pointer to an array of at least `max` char pointers (or null if max is 0)
/// - The returned strings are owned by the caller and must be freed with simlin_free_string
///
/// # Returns
/// - If max == 0: returns the total number of dependencies (result can be null)
/// - If max is too small: returns a negative error code
/// - Otherwise: returns the number of dependencies written to result
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_incoming_links(
    model: *mut SimlinModel,
    var_name: *const c_char,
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

    if var_name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let model_ref = ffi_try!(out_error, require_model(model));

    let var_name = match CStr::from_ptr(var_name).to_str() {
        Ok(s) => canonicalize(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };

    let Some(reads) = (*model_ref.project).reads(&model_ref.model_name) else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::BadModelName)
                .with_message(format!("model '{}' not found", model_ref.model_name)),
        );
        return;
    };
    let Some(of_variable) = reads.get(var_name.as_ref()) else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::DoesNotExist).with_message(format!(
                "variable '{}' does not exist in model '{}'",
                var_name, model_ref.model_name
            )),
        );
        return;
    };
    // A stock's flows are its own, and no link that a diagram draws.
    let is_link = |read: &&simlin_engine::simulation::Read| read.inside.is_none() && !read.is_flow;
    let own = of_variable.reads.iter().filter(is_link);
    let deps: std::collections::BTreeSet<&str> = own.map(|read| read.name.as_str()).collect();

    if max == 0 {
        *out_written = deps.len();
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

    if max < deps.len() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic).with_message(format!(
                "buffer too small for dependencies: capacity {}, required {}",
                max,
                deps.len()
            )),
        );
        return;
    }

    let mut allocated: Vec<*mut c_char> = Vec::with_capacity(deps.len());
    for (i, dep) in deps.iter().enumerate() {
        let c_string = match CString::new(*dep) {
            Ok(s) => s,
            Err(_) => {
                for ptr in allocated {
                    drop_c_string(ptr);
                }
                store_error(
                    out_error,
                    SimlinError::new(SimlinErrorCode::Generic).with_message(
                        "dependency name contains interior NUL byte and cannot be converted",
                    ),
                );
                return;
            }
        };
        let raw = c_string.into_raw();
        allocated.push(raw);
        *result.add(i) = raw;
    }

    *out_written = deps.len();
}

/// Gets all causal links in a model
///
/// Returns all causal links detected in the model, with their statically
/// analyzed polarities. This includes flow-to-stock, stock-to-flow, and
/// auxiliary-to-auxiliary links.
///
/// The view matches `simlin_analyze_get_links`'s default
/// (`include_internal = false`): macro/module-internal synthetic nodes are
/// collapsed into composite real-variable edges. Both functions funnel
/// through the same `engine::analysis::model_links`, so the model-level (structural,
/// score-less) and sim-level (scored) link sets cannot drift apart.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - The returned SimlinLinks must be freed with simlin_free_links
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_links(
    model: *mut SimlinModel,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLinks {
    clear_out_error(out_error);
    let model_ref = match require_model(model) {
        Ok(m) => m,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return ptr::null_mut();
        }
    };
    let (db_locked, source_model, source_project) = match model_ref.in_loops_db() {
        Ok(found) => found,
        Err(err) => {
            store_error(out_error, err);
            return ptr::null_mut();
        }
    };

    // Structural-only call into the shared links core: no Results (so no
    // scores), synthetic nodes collapsed.
    let owned = simlin_engine::analysis::model_links(
        &*db_locked,
        source_model,
        source_project,
        None,
        false,
    );
    drop(db_locked);

    crate::analysis::owned_links_to_ffi(owned, out_error)
}

/// Gets the LaTeX representation of a variable's equation
///
/// Returns the equation rendered as a LaTeX string, or NULL if the variable
/// doesn't exist or has no one equation to render: a module, an array with an
/// equation for each element, or a text that is no equation, such as the list
/// of what a conveyor starts with.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `ident` must be a valid C string
/// - The returned string must be freed with simlin_free_string
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_latex_equation(
    model: *mut SimlinModel,
    ident: *const c_char,
    out_error: *mut *mut SimlinError,
) -> *mut c_char {
    clear_out_error(out_error);

    if ident.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("ident pointer must not be NULL"),
        );
        return ptr::null_mut();
    }

    let model_ref = match require_model(model) {
        Ok(m) => m,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return ptr::null_mut();
        }
    };

    let ident_str = match CStr::from_ptr(ident).to_str() {
        Ok(s) => canonicalize(s),
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic).with_message("ident is not valid UTF-8"),
            );
            return ptr::null_mut();
        }
    };

    // Each node is wrapped in a `\\htmlData{eqnloc=…}` source range, which is what
    // lets a click in the rendered equation find its place in the text.
    let contents = (*model_ref.project).datamodel.lock().unwrap().shared();
    let latex = contents
        .get_model(&model_ref.model_name)
        .and_then(|model| model.get_variable(&ident_str))
        .and_then(|variable| match variable.get_equation()? {
            Equation::Scalar(text) | Equation::ApplyToAll(_, text) => equation_to_latex(text, true),
            Equation::Arrayed(..) => None,
        });
    let Some(latex) = latex else {
        return ptr::null_mut();
    };
    match CString::new(latex) {
        Ok(s) => s.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// Writes a variable's equations as UTF-8 JSON to a buffer the caller frees
/// with `simlin_free`: each text with its parse tree, and an arrayed
/// variable as the equation every element follows plus one cell per
/// element, in its dimensions' declared order (`engine::equation_view`).
///
/// ```json
/// {"kind": "aux", "dimensions": [{"name": "Age", "elements": ["Young", "Adult"]}],
///  "every": {"text": "c[Age - 1]", "tree": {...}},
///  "cells": [{"element": ["Young"], "key": "young", "state": "own",
///             "own": {"text": "inflow", "tree": {...}}},
///            {"element": ["Adult"], "key": "adult", "state": "follows"}]}
/// ```
///
/// A scalar has no dimensions and no cells, its equation being `every`. A
/// stock's equation is its initial value. A cell's `state` is `own` (it has
/// an equation, or a lookup, of its own), `follows` (it reads `every`) or
/// `missing` (it has neither); its `key` is the canonical element key a
/// diagnostic's `element_name` names. A tree node has a `kind` -- `number`,
/// `ref` (with `ident`, `name` as the model spells the variable, `known`,
/// and an `index` per subscript: `element`, `dimension`, `all`, `subrange`,
/// `range`, `position` or `expr`), `dimension`, `op`, `unary`, `if`, `call`,
/// or `group` where the grouping rule needs parentheses -- and a `span`.
/// A text that does not parse has a null `tree` and an `error`.
///
/// Every span is a pair of UTF-8 BYTE offsets into its own `text`,
/// `[start, end)`. A host whose strings are indexed in UTF-16 code units
/// converts them; they differ wherever the text holds a character outside
/// ASCII.
///
/// `DoesNotExist` when the model has no such variable. Reads the contents
/// alone (the project's lock is held only to take them), so it waits for no
/// compile.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `ident` must be a valid C string
/// - `out_buffer` and `out_len` must be valid pointers
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_equation(
    model: *mut SimlinModel,
    ident: *const c_char,
    out_buffer: *mut *mut u8,
    out_len: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_buffer.is_null() || out_len.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("output pointers must not be NULL"),
        );
        return;
    }
    *out_buffer = ptr::null_mut();
    *out_len = 0;
    if ident.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("ident pointer must not be NULL"),
        );
        return;
    }
    let model_ref = ffi_try!(out_error, require_model(model));
    let Ok(ident) = CStr::from_ptr(ident).to_str() else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic).with_message("ident is not valid UTF-8"),
        );
        return;
    };
    let contents = (*model_ref.project).datamodel.lock().unwrap().shared();
    let Some(view) =
        simlin_edit::equation_view::variable_equation(&contents, &model_ref.model_name, ident)
    else {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::DoesNotExist).with_message(format!(
                "model '{}' has no variable '{ident}'",
                model_ref.model_name
            )),
        );
        return;
    };
    let bytes = match serde_json::to_vec(&view) {
        Ok(bytes) => bytes,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("failed to encode the equation: {err}")),
            );
            return;
        }
    };
    write_bytes_to_ffi_output(&bytes, out_buffer, out_len, out_error, "the equation");
}

/// Gets a single variable from the model as tagged JSON.
///
/// Returns JSON with a `"type"` discriminator (`"stock"`, `"flow"`, `"aux"`, `"module"`).
/// Caller must free the output buffer with `simlin_free`.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `var_name` must be a valid C string
/// - `out_buffer` and `out_len` must be valid pointers
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_var_json(
    model: *mut SimlinModel,
    var_name: *const c_char,
    out_buffer: *mut *mut u8,
    out_len: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_buffer.is_null() || out_len.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("output pointers must not be NULL"),
        );
        return;
    }

    *out_buffer = ptr::null_mut();
    *out_len = 0;

    if var_name.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("variable name pointer must not be NULL"),
        );
        return;
    }

    let model_ref = ffi_try!(out_error, require_model(model));
    let datamodel_locked = (*model_ref.project).datamodel.lock().unwrap();

    let name_str = match CStr::from_ptr(var_name).to_str() {
        Ok(s) => s,
        Err(_) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message("variable name is not valid UTF-8"),
            );
            return;
        }
    };
    let canonical_name = canonicalize(name_str);

    let dm_model = match find_model_in_datamodel(&datamodel_locked, &model_ref.model_name) {
        Some(m) => m,
        None => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::BadModelName)
                    .with_message(format!("model '{}' not found", model_ref.model_name)),
            );
            return;
        }
    };

    let dm_var = match dm_model
        .variables
        .iter()
        .find(|v| *canonicalize(v.get_ident()) == *canonical_name)
    {
        Some(v) => v,
        None => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::DoesNotExist).with_message(format!(
                    "variable '{}' does not exist in model '{}'",
                    name_str, model_ref.model_name
                )),
            );
            return;
        }
    };

    let tagged: simlin_formats::json::TaggedVariable = dm_var.clone().into();
    let bytes = match serde_json::to_vec(&tagged) {
        Ok(b) => b,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("failed to serialize variable JSON: {err}")),
            );
            return;
        }
    };

    write_bytes_to_ffi_output(&bytes, out_buffer, out_len, out_error, "variable");
}

/// Gets the effective sim specs for a model as JSON.
///
/// Uses model-level sim_specs if present, otherwise falls back to
/// the project-level sim_specs.
/// Caller must free the output buffer with `simlin_free`.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - `out_buffer` and `out_len` must be valid pointers
#[no_mangle]
pub unsafe extern "C" fn simlin_model_get_sim_specs_json(
    model: *mut SimlinModel,
    out_buffer: *mut *mut u8,
    out_len: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if out_buffer.is_null() || out_len.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("output pointers must not be NULL"),
        );
        return;
    }

    *out_buffer = ptr::null_mut();
    *out_len = 0;

    let model_ref = ffi_try!(out_error, require_model(model));
    let datamodel_locked = (*model_ref.project).datamodel.lock().unwrap();

    let dm_model = find_model_in_datamodel(&datamodel_locked, &model_ref.model_name);

    // Sim specs are project-global with optional per-model overrides, so a
    // missing model name is not an error here (unlike get_var_json).
    let dm_sim_specs = dm_model
        .and_then(|m| m.sim_specs.as_ref())
        .unwrap_or(&datamodel_locked.sim_specs);

    let json_sim_specs: simlin_formats::json::SimSpecs = dm_sim_specs.clone().into();

    let bytes = match serde_json::to_vec(&json_sim_specs) {
        Ok(b) => b,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("failed to serialize sim specs JSON: {err}")),
            );
            return;
        }
    };

    write_bytes_to_ffi_output(&bytes, out_buffer, out_len, out_error, "sim specs");
}
