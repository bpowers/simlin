// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The feedback loops of a model and of a run, the scores of each, and the links
//! they are made of (`simlin_engine::loops`).
//!
//! Nothing is asked of a simulation before it is made: what the loops of a run
//! are is worked out when someone first asks, and kept while the run stays where
//! it is.

use anyhow::Result;
use simlin_base::common::{Canonical, Ident, IdentMap};
use simlin_engine::loops::{
    LinkPolarity, LoopAnalysis, LoopList, LoopPartition, LoopPolarity, LoopSummary, ModelLink,
    RunLinks,
};
use simlin_engine::simulation::{Compilation, Run, Simulation};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ffi::{
    SimlinDominantPeriod, SimlinLink, SimlinLinkPolarity, SimlinLinks, SimlinLoop,
    SimlinLoopPolarity, SimlinLoops, SimlinLtmMode, SimlinPartition,
};
use crate::ffi_error::{FfiError, SimlinError};
use crate::{
    clear_out_error, drop_c_string_array, drop_link, drop_loop, drop_partition,
    ffi_error_from_engine, require_model, require_sim, store_anyhow_error, SimlinErrorCode,
    SimlinModel, SimlinSim,
};

/// Stores the error of a `Result` for the caller, and gives what is returned with
/// it.
unsafe fn or_store<T>(result: Result<T>, out_error: *mut *mut SimlinError, with: T) -> T {
    clear_out_error(out_error);
    result.unwrap_or_else(|err| {
        store_anyhow_error(out_error, err);
        with
    })
}

fn fail<T>(code: SimlinErrorCode, message: impl Into<String>) -> Result<T> {
    Err(FfiError::new(code).with_message(message).into())
}

/// What a model comes to as its project has it now, and the contents it is of.
unsafe fn compiled(
    model: &SimlinModel,
) -> Result<(Arc<simlin_base::datamodel::Project>, Compilation)> {
    let (contents, compilation) = (*model.project).compilation(&model.model_name);
    match simlin_engine::loops::analyzed_model(&contents, &model.model_name) {
        Ok(_) => Ok((contents, compilation)),
        Err(message) => fail(SimlinErrorCode::BadModelName, message),
    }
}

/// The loops that a model's equations make, as its project has it now.
unsafe fn loops_of_model(model: &SimlinModel) -> Result<LoopAnalysis> {
    let (contents, compilation) = compiled(model)?;
    let loops = compilation.loops(&contents);
    Ok(loops.map_err(|e| ffi_error_from_engine(&e))?)
}

/// The loops of what a simulation has run so far, looked for no longer than
/// `budget`. Those of a model with a conveyor or a queue have no scores, and are
/// the ones of its structure.
unsafe fn loops_of_run(sim: &SimlinSim, budget: Option<Duration>) -> Result<Arc<LoopAnalysis>> {
    {
        let mut state = sim.state.lock().unwrap();
        if let Some(known) = &state.loops {
            return Ok(known.clone());
        }
        let (Some(simulation), true) = (state.simulation.clone(), state.has_run()) else {
            let message = "simulation has no results; run the simulation first";
            return fail(SimlinErrorCode::Generic, message);
        };
        if let Some(history) = state.history() {
            let until = budget.map(|budget| Instant::now() + budget);
            let mut in_time = true;
            let mut go_on = || {
                in_time = until.is_none_or(|until| Instant::now() < until);
                in_time
            };
            let loops = simulation.loops_of(&history, &mut go_on);
            let loops = Arc::new(loops.map_err(|e| ffi_error_from_engine(&e))?);
            // One who has more time gets more of them.
            state.loops = in_time.then(|| loops.clone());
            return Ok(loops);
        }
    }
    // The locks of a project come before a simulation's.
    Ok(Arc::new(loops_of_model(&*sim.model)?))
}

/// The links between a model's variables, with their signs. One that does not
/// compile has them too, as far as its equations can be read.
pub(crate) unsafe fn links_of_model(model: &SimlinModel) -> Result<Vec<ModelLink>> {
    let (contents, compilation) = compiled(model)?;
    Ok(compilation.links(&contents))
}

/// Text for a caller, never lost: a NUL, which a C string cannot have, becomes
/// U+FFFD, so that one that reads NULL as "none" is not misled.
fn c_string(text: &str) -> *mut c_char {
    let text = CString::new(text.replace('\0', "\u{FFFD}"));
    text.expect("there is no NUL left").into_raw()
}

fn c_string_or_null(text: &Option<String>) -> *mut c_char {
    text.as_deref().map_or(ptr::null_mut(), c_string)
}

/// A list for a caller: where it begins and how long it is, NULL and 0 for an
/// empty one. The function that frees it takes it back as a boxed slice.
fn array<T>(items: impl IntoIterator<Item = T>) -> (*mut T, usize) {
    let items: Box<[T]> = items.into_iter().collect();
    if items.is_empty() {
        return (ptr::null_mut(), 0);
    }
    let count = items.len();
    (Box::into_raw(items).cast(), count)
}

/// Takes back a list that [`array`] gave.
unsafe fn take_back<T>(items: *mut T, count: usize) -> Box<[T]> {
    if items.is_null() || count == 0 {
        return Box::default();
    }
    Box::from_raw(ptr::slice_from_raw_parts_mut(items, count))
}

fn strings<'a>(items: impl IntoIterator<Item = &'a String>) -> (*mut *mut c_char, usize) {
    array(items.into_iter().map(|s| c_string(s)))
}

/// Links for a caller, who frees them with `simlin_free_links`.
pub(crate) fn owned_links_to_ffi(links: Vec<ModelLink>, scored_every: usize) -> *mut SimlinLinks {
    let link = |link: ModelLink| {
        let (score, score_len) = array(link.score.unwrap_or_default());
        let (relative_score, relative_score_len) = array(link.relative_score.unwrap_or_default());
        SimlinLink {
            from: c_string(&link.from),
            to: c_string(&link.to),
            polarity: match link.polarity {
                LinkPolarity::Positive => SimlinLinkPolarity::Positive,
                LinkPolarity::Negative => SimlinLinkPolarity::Negative,
                LinkPolarity::Unknown => SimlinLinkPolarity::Unknown,
            },
            score,
            score_len,
            relative_score,
            relative_score_len,
            scored_input_count: link.scored_input_count,
        }
    };
    let (links, count) = array(links.into_iter().map(link));
    Box::into_raw(Box::new(SimlinLinks {
        links,
        count,
        scored_every,
    }))
}

fn polarity(polarity: LoopPolarity) -> SimlinLoopPolarity {
    match polarity {
        LoopPolarity::Reinforcing => SimlinLoopPolarity::Reinforcing,
        LoopPolarity::Balancing => SimlinLoopPolarity::Balancing,
        LoopPolarity::MostlyReinforcing => SimlinLoopPolarity::MostlyReinforcing,
        LoopPolarity::MostlyBalancing => SimlinLoopPolarity::MostlyBalancing,
        LoopPolarity::Undetermined => SimlinLoopPolarity::Undetermined,
    }
}

/// An index that may be none, which is -1.
fn index(partition: Option<usize>) -> i32 {
    partition.map_or(-1, |p| i32::try_from(p).unwrap_or(-1))
}

fn partitions(partitions: &[LoopPartition]) -> (*mut SimlinPartition, usize) {
    array(partitions.iter().map(|partition| {
        let (stocks, stock_count) = strings(&partition.stocks);
        SimlinPartition {
            stocks,
            stock_count,
            loop_count: partition.loop_count,
        }
    }))
}

fn periods(list: &LoopList) -> (*mut SimlinDominantPeriod, usize) {
    array(list.periods.iter().map(|period| {
        let (dominant_loops, dominant_loop_count) = strings(&period.dominant_loops);
        SimlinDominantPeriod {
            start: period.start,
            end: period.end,
            dominant_loops,
            dominant_loop_count,
            combined_score: period.combined_score,
            partition: index(period.partition),
        }
    }))
}

/// A loop for a caller, whose elements' are in the list of them from
/// `first_element` on.
fn loop_to_ffi(l: &LoopSummary, first_element: usize) -> SimlinLoop {
    let (variables, var_count) = strings(&l.variables());
    let (score, score_len) = array(l.score.iter().copied());
    let (relative_score, relative_score_len) = array(l.share.iter().copied());
    SimlinLoop {
        id: c_string(&l.id),
        variables,
        var_count,
        polarity: polarity(l.polarity),
        name: c_string_or_null(&l.name),
        polarity_confidence: l.polarity_confidence,
        partition: index(l.partition),
        score,
        score_len,
        relative_score,
        relative_score_len,
        loop_count: l.loops,
        first_element,
        element_count: l.elements.len(),
    }
}

/// Loops for a caller, who frees them with `simlin_free_loops`.
fn loops_to_ffi(analysis: &LoopAnalysis) -> *mut SimlinLoops {
    let list = analysis.list();
    let mut first = 0;
    let (loops, count) = array(list.loops.iter().map(|l| {
        let told = loop_to_ffi(l, first);
        first += l.elements.len();
        told
    }));
    let elements = list.loops.iter().flat_map(|l| &l.elements);
    let (elements, element_count) = array(elements.map(|e| loop_to_ffi(e, 0)));
    let (partitions, partition_count) = partitions(&list.partitions);
    let (periods, period_count) = periods(&list);
    Box::into_raw(Box::new(SimlinLoops {
        loops,
        count,
        partitions,
        partition_count,
        periods,
        period_count,
        complete: list.is_whole(),
        total: index(list.total),
        scored_every: analysis.every,
        elements,
        element_count,
    }))
}

/// Get the feedback loops that a model's equations make.
///
/// No simulation is needed. A loop has the sign that its equations settle whatever
/// comes of a run: a constant counts by its value, and of what else changes only
/// what its own equation says. Where they do not settle it, as where a stock is
/// multiplied by another, it is Undetermined, with a confidence of 0, and a run
/// says what it was. The loops that the elements of an array have alike are one, by
/// the names of its variables without their elements, with each by itself among its
/// `elements`. There are no periods.
///
/// An id is a letter and a number, `r1` or `b2`. The number is the loop's own, here
/// and in every run of the model, and the letter is what the loop is here, or was
/// in a run: reinforcing, balancing or undetermined. Only where all of a model's
/// loops can be listed do they have numbers of their own: one with more has the
/// shortest of them here, `s1`, `s2` and so on, with `complete` unset, and the
/// loops of each run of it are numbered by how much they mattered in that run.
///
/// # Safety
/// - `model` must be a valid pointer to a SimlinModel
/// - The returned SimlinLoops must be freed with simlin_free_loops
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_loops(
    model: *mut SimlinModel,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLoops {
    let loops = require_model(model).and_then(|model| Ok(loops_to_ffi(&loops_of_model(model)?)));
    or_store(loops, out_error, ptr::null_mut())
}

/// Get the feedback loops of what a simulation has run so far, with the sign and
/// the scores of each and the periods over which each led.
///
/// They are listed as `simlin_analyze_get_loops` lists them, and are kept for the
/// next call until the simulation moves on or a value is set. `budget_ms` bounds
/// the time spent looking for them; 0 is no bound but the engine's own, and the only
/// one that a WebAssembly build takes, which has no clock. When it runs out the loops
/// are the strongest of those that were seen, and `total` is -1.
///
/// The most important loops come first, and last those of the model that never
/// acted in this run. A loop that showed both signs is MostlyReinforcing or
/// MostlyBalancing where at least 0.99 of what it did was of one, and
/// Undetermined otherwise. In a run in which no stock moves no loop acts, and
/// every loop has the sign that its equations give it.
///
/// `periods` says which loops led and when, partition by partition. There are none
/// in a partition where elements of an array meet in a total: each element's loop
/// is then a small part of what limits them all, and none of them leads.
///
/// The loops are those of the model as it was when the simulation was made,
/// whatever has been changed in the project since.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim that has been run.
/// - The returned SimlinLoops must be freed with simlin_free_loops.
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_loops_runtime(
    sim: *mut SimlinSim,
    budget_ms: u32,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLoops {
    let budget = (budget_ms > 0).then(|| Duration::from_millis(budget_ms.into()));
    let loops = require_sim(sim).and_then(|sim| {
        if budget.is_some() && cfg!(target_family = "wasm") {
            let message = "a WebAssembly build has no clock to bound the time by";
            return fail(SimlinErrorCode::Generic, message);
        }
        Ok(loops_to_ffi(&*loops_of_run(sim, budget)?))
    });
    or_store(loops, out_error, ptr::null_mut())
}

/// Frees a SimlinLoops structure
///
/// # Safety
/// - `loops` must be a valid pointer returned by simlin_analyze_get_loops
#[no_mangle]
pub unsafe extern "C" fn simlin_free_loops(loops: *mut SimlinLoops) {
    if loops.is_null() {
        return;
    }
    let loops = Box::from_raw(loops);
    let mut all = take_back(loops.loops, loops.count).into_vec();
    all.extend(take_back(loops.elements, loops.element_count).into_vec());
    all.into_iter().for_each(|l| drop_loop(l));
    for partition in take_back(loops.partitions, loops.partition_count).iter_mut() {
        drop_partition(partition);
    }
    for period in take_back(loops.periods, loops.period_count).iter() {
        drop_c_string_array(period.dominant_loops, period.dominant_loop_count);
    }
}

/// Gets the links between a model's variables, with the score of each at every
/// step that the simulation has saved so far; before it has run, the sign of each
/// alone.
///
/// A link that goes through a `SMTH1`, a macro or a sum inside an equation is one
/// link, from the variable that goes in to the one whose equation it is. A
/// module's variables are named with it (`hares·births`).
///
/// `include_internal` has no effect: what a function is made of inside is nobody's
/// variable.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - The returned SimlinLinks must be freed with simlin_free_links
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_links(
    sim: *mut SimlinSim,
    include_internal: bool,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLinks {
    let _ = include_internal;
    let links = |sim: &SimlinSim| {
        let history = {
            let state = sim.state.lock().unwrap();
            state.history().filter(|_| state.has_run())
        };
        let links = match history {
            Some(history) => {
                let of = simlin_engine::loops::links_of(&history);
                of.map_err(|e| ffi_error_from_engine(&e))?
            }
            None => RunLinks {
                links: links_of_model(&*sim.model)?,
                every: 1,
            },
        };
        Ok(owned_links_to_ffi(links.links, links.every))
    };
    or_store(require_sim(sim).and_then(links), out_error, ptr::null_mut())
}

/// Reports whether a simulation's loops have scores.
///
/// `Exhaustive` for one that was made with `enable_ltm`, and `Disabled` for one
/// that was not and for a model with a conveyor or a queue, whose loops have none.
/// Nothing depends on it: the loops of any simulation can be asked for.
///
/// On a NULL `sim` the function reports the error through `out_error` and
/// returns `Disabled`.
///
/// # Safety
/// - `sim` must be a valid pointer to a `SimlinSim`.
#[no_mangle]
pub unsafe extern "C" fn simlin_sim_get_ltm_mode(
    sim: *mut SimlinSim,
    out_error: *mut *mut SimlinError,
) -> SimlinLtmMode {
    let mode = |sim: &SimlinSim| {
        let state = sim.state.lock().unwrap();
        let is_scored = state
            .simulation
            .as_ref()
            .is_some_and(|s| s.has_loop_scores());
        Ok(if sim.enable_ltm && is_scored {
            SimlinLtmMode::Exhaustive
        } else {
            SimlinLtmMode::Disabled
        })
    };
    or_store(
        require_sim(sim).and_then(mode),
        out_error,
        SimlinLtmMode::Disabled,
    )
}

/// Reads a run back from the rows that a WebAssembly module saved of it, which
/// are its results region as far as it was written, and the layout that
/// `simlin_model_compile_to_wasm` gave with the module; then makes that run again,
/// to ask for its loops.
///
/// `slab_ptr` may be at any address: the numbers are copied out as bytes.
unsafe fn run_from_wasm(
    model: *mut SimlinModel,
    slab_ptr: *const u8,
    slab_len: usize,
    layout_ptr: *const u8,
    layout_len: usize,
) -> Result<(Simulation, Run)> {
    let model = require_model(model)?;
    let generic = SimlinErrorCode::Generic;
    if layout_ptr.is_null() {
        return fail(generic, "wasm layout pointer must not be NULL");
    }
    let layout = std::slice::from_raw_parts(layout_ptr, layout_len);
    let Some(layout) = simlin_wasmgen::WasmLayout::deserialize(layout) else {
        return fail(generic, "failed to deserialize wasm layout buffer");
    };
    if slab_ptr.is_null() {
        return fail(generic, "wasm result slab pointer must not be NULL");
    }
    let slab = std::slice::from_raw_parts(slab_ptr, slab_len);
    let results = results_from_layout_and_slab(&layout, slab)?;
    let (_, compilation) = compiled(model)?;
    let simulation = compilation
        .simulation()
        .map_err(|e| ffi_error_from_engine(&e))?;
    if !simulation.has_loop_scores() {
        return fail(
            SimlinErrorCode::NotSimulatable,
            "the loops of a model with a conveyor or a queue have no scores",
        );
    }
    let run = simulation.made_again(&results);
    let run = run.map_err(|e| ffi_error_from_engine(&e))?;
    Ok((simulation, run))
}

/// Gets the links between a model's variables with their scores, as
/// `simlin_analyze_get_links` does, of a run that a WebAssembly module made.
///
/// The run is made again from the numbers in the slab, and refused where it does
/// not come to what the slab has: the model has to be as it was when the module was
/// compiled, and a value that was set while the module ran can only be told where
/// every step is saved.
///
/// # Safety
/// - `model` must be a valid pointer to a `SimlinModel`.
/// - `slab_ptr` must be a non-NULL pointer to `slab_len` valid bytes, the rows
///   that were saved so far; the buffer is read but not retained.
/// - `layout_ptr` must be a non-NULL pointer to `layout_len` valid bytes
///   produced by `WasmLayout::serialize` (i.e. the `out_layout` buffer of
///   `simlin_model_compile_to_wasm`).
/// - The returned `SimlinLinks` must be freed with `simlin_free_links`.
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_links_from_wasm_results(
    model: *mut SimlinModel,
    slab_ptr: *const u8,
    slab_len: usize,
    layout_ptr: *const u8,
    layout_len: usize,
    include_internal: bool,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLinks {
    let _ = include_internal;
    let run = run_from_wasm(model, slab_ptr, slab_len, layout_ptr, layout_len);
    let links = run.and_then(|(_, run)| {
        let Some(history) = run.history() else {
            return fail(SimlinErrorCode::NotSimulatable, "the run has no history");
        };
        let links = simlin_engine::loops::links_of(&history);
        let links = links.map_err(|e| ffi_error_from_engine(&e))?;
        Ok(owned_links_to_ffi(links.links, links.every))
    });
    or_store(links, out_error, ptr::null_mut())
}

/// Frees a SimlinLinks structure
///
/// # Safety
/// - `links` must be valid pointer returned by simlin_analyze_get_links
#[no_mangle]
pub unsafe extern "C" fn simlin_free_links(links: *mut SimlinLinks) {
    if links.is_null() {
        return;
    }
    let links = Box::from_raw(links);
    for link in take_back(links.links, links.count).iter_mut() {
        drop_link(link);
    }
}

/// The rows that a WebAssembly module saved: numbers of eight bytes, the smallest
/// part first, a row of `n_slots` for each saved step and no more rows than it has
/// room for.
fn results_from_layout_and_slab(
    layout: &simlin_wasmgen::WasmLayout,
    slab: &[u8],
) -> Result<simlin_base::Results> {
    let generic = SimlinErrorCode::Generic;
    if !slab.len().is_multiple_of(8) {
        let message = format!(
            "wasm result slab byte length {} is not a multiple of 8 (f64 size)",
            slab.len()
        );
        return fail(generic, message);
    }
    if layout.n_slots == 0 {
        return fail(
            generic,
            "wasm layout has zero n_slots (no variables to analyze)",
        );
    }
    let (numbers, _) = slab.as_chunks::<8>();
    let data: Box<[f64]> = numbers.iter().map(|n| f64::from_le_bytes(*n)).collect();
    if !data.len().is_multiple_of(layout.n_slots) {
        let message = format!(
            "wasm result slab length {} f64 elements is not a multiple of n_slots {}",
            data.len(),
            layout.n_slots,
        );
        return fail(generic, message);
    }
    let step_count = data.len() / layout.n_slots;
    if step_count > layout.n_chunks {
        let message = format!(
            "wasm result slab has {step_count} rows, and the module saves no more than {}",
            layout.n_chunks
        );
        return fail(generic, message);
    }
    let offsets: IdentMap<Ident<Canonical>, usize> = layout
        .var_offsets
        .iter()
        .map(|(name, offset)| (Ident::<Canonical>::new(name), *offset))
        .collect();
    Ok(simlin_base::Results {
        offsets,
        data,
        step_size: layout.n_slots,
        step_count,
        // Nobody who makes the run again reads its specs from here.
        specs: simlin_base::SimSpecs::from(&simlin_base::datamodel::SimSpecs::default()),
        is_vensim: false,
    })
}

/// What a loop is asked for.
#[derive(Clone, Copy)]
enum Series {
    Score,
    Share,
}

impl Series {
    /// Copies a loop's series to a caller's array, as much of it as there is room
    /// for, and says how much that was.
    unsafe fn copy(
        self,
        analysis: &LoopAnalysis,
        loop_id: *const c_char,
        results: *mut c_double,
        len: usize,
        out_written: *mut usize,
    ) -> Result<()> {
        let generic = SimlinErrorCode::Generic;
        if out_written.is_null() {
            return fail(generic, "out_written pointer must not be NULL");
        }
        if results.is_null() {
            return fail(generic, "results pointer must not be NULL");
        }
        let found = find(analysis, loop_id)?;
        let series = match self {
            Series::Score => &found.score,
            Series::Share => &found.share,
        };
        if series.is_empty() {
            return fail(
                SimlinErrorCode::DoesNotExist,
                format!("loop '{}' does not have loop score data", found.id),
            );
        }
        let count = series.len().min(len);
        ptr::copy_nonoverlapping(series.as_ptr(), results, count);
        *out_written = count;
        Ok(())
    }
}

/// The loop that a caller names, `r1` or `r1[north]`.
unsafe fn find(analysis: &LoopAnalysis, loop_id: *const c_char) -> Result<LoopSummary> {
    if loop_id.is_null() {
        return fail(SimlinErrorCode::Generic, "loop_id pointer must not be NULL");
    }
    let Ok(id) = CStr::from_ptr(loop_id).to_str() else {
        return fail(SimlinErrorCode::Generic, "loop_id is not valid UTF-8");
    };
    let found = analysis.find(id);
    found.or_else(|message| fail(SimlinErrorCode::DoesNotExist, message))
}

/// Gets the feedback loops of a run that a WebAssembly module made, as
/// `simlin_analyze_get_loops_runtime` does of a simulation; how the run is had from
/// the module is as in `simlin_analyze_links_from_wasm_results`.
///
/// # Safety
/// - `model`, `slab_ptr` and `layout_ptr` are as for
///   `simlin_analyze_links_from_wasm_results`.
/// - The returned `SimlinLoops` must be freed with `simlin_free_loops`.
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_loops_from_wasm_results(
    model: *mut SimlinModel,
    slab_ptr: *const u8,
    slab_len: usize,
    layout_ptr: *const u8,
    layout_len: usize,
    out_error: *mut *mut SimlinError,
) -> *mut SimlinLoops {
    let run = run_from_wasm(model, slab_ptr, slab_len, layout_ptr, layout_len);
    let loops = run.and_then(|(simulation, run)| {
        let analysis = run.loops(&simulation);
        let analysis = analysis.map_err(|e| ffi_error_from_engine(&e))?;
        Ok(loops_to_ffi(&analysis))
    });
    or_store(loops, out_error, ptr::null_mut())
}

/// Gets the share of a loop at each step that a simulation has saved so far: its
/// score over the sum of the sizes of the scores of every loop of its partition,
/// from -1 to 1. A loop alone in its partition has a share of one whatever it
/// does, and `simlin_analyze_get_loop_score` says more of it.
///
/// A loop that the elements of an array have alike is by its id, `r1`, what those
/// of all elements are together, or where the elements do not feed each other the
/// mean of what each is, and by its element, `r1[Boston]` or `r1[Boston, 2]`, the
/// one of that element.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim that has been run
/// - `loop_id` must be a valid C string
/// - `results` must be a valid pointer to an array of at least `len` doubles
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_relative_loop_score(
    sim: *mut SimlinSim,
    loop_id: *const c_char,
    results_ptr: *mut c_double,
    len: usize,
    out_written: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    let analysis = require_sim(sim).and_then(|sim| loops_of_run(sim, None));
    let copied =
        analysis.and_then(|a| Series::Share.copy(&a, loop_id, results_ptr, len, out_written));
    or_store(copied, out_error, ())
}

/// `simlin_analyze_get_relative_loop_score` by another name.
///
/// # Safety
/// As for `simlin_analyze_get_relative_loop_score`.
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_rel_loop_score(
    sim: *mut SimlinSim,
    loop_id: *const c_char,
    results_ptr: *mut c_double,
    len: usize,
    out_written: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    simlin_analyze_get_relative_loop_score(sim, loop_id, results_ptr, len, out_written, out_error);
}

/// Gets the score of a loop at each step that a simulation has saved so far: the
/// product of the scores of its links, before it is made a share of its
/// partition. Loops are named as for `simlin_analyze_get_relative_loop_score`, and
/// a step at which a score is not defined is NaN.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim that has been run
/// - `loop_id` must be a valid C string
/// - `results_ptr` must be a valid pointer to an array of at least `len` doubles
/// - `out_written` must be a writable `*mut usize`
/// - `out_error` may be null or a writable `**mut SimlinError`
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_loop_score(
    sim: *mut SimlinSim,
    loop_id: *const c_char,
    results_ptr: *mut c_double,
    len: usize,
    out_written: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    let analysis = require_sim(sim).and_then(|sim| loops_of_run(sim, None));
    let copied =
        analysis.and_then(|a| Series::Score.copy(&a, loop_id, results_ptr, len, out_written));
    or_store(copied, out_error, ())
}

/// Get how many loops an id stands for: one, or as many as the elements of an
/// array have alike, each of which can be asked for by its element
/// (`r1[Boston]`). The simulation need not have run.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
/// - `loop_id` must be a valid null-terminated C string
/// - `out_element_count` must be a valid pointer to a usize
/// - `out_error` may be null or a valid pointer to a SimlinError pointer
#[no_mangle]
pub unsafe extern "C" fn simlin_analyze_get_loop_element_count(
    sim: *mut SimlinSim,
    loop_id: *const c_char,
    out_element_count: *mut usize,
    out_error: *mut *mut SimlinError,
) {
    let count = |sim: &SimlinSim| {
        if out_element_count.is_null() {
            let message = "out_element_count pointer must not be NULL";
            return fail(SimlinErrorCode::Generic, message);
        }
        *out_element_count = 0;
        // Before it has run its loops are those of the structure.
        let simulation = {
            let state = sim.state.lock().unwrap();
            state.simulation.clone().filter(|_| !state.has_run())
        };
        let found = match simulation {
            Some(simulation) => {
                let loops = simulation.loops().map_err(|e| ffi_error_from_engine(&e))?;
                find(&loops, loop_id)?
            }
            None => find(&*loops_of_run(sim, None)?, loop_id)?,
        };
        *out_element_count = found.loops;
        Ok(())
    };
    or_store(require_sim(sim).and_then(count), out_error, ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use simlin_engine::test_common::TestProject;

    /// Of a run of which only some steps were scored a caller is told which.
    #[test]
    fn a_caller_is_told_which_steps_were_scored() {
        let project = TestProject::new("grows")
            .with_sim_time(0.0, 9.0, 1.0)
            .stock("level", "10", &["growth"], &[], None)
            .flow("growth", "level * 0.1", None)
            .build_datamodel();
        let simulation = Simulation::compile(&project, "main").unwrap();
        let mut run = simulation.run().unwrap();
        run.run_to_end().unwrap();
        let mut loops = run.loops(&simulation).unwrap();
        loops.every = 3;
        unsafe {
            let loops = loops_to_ffi(&loops);
            assert_eq!((*loops).scored_every, 3);
            simlin_free_loops(loops);
            let links = owned_links_to_ffi(vec![], 4);
            assert_eq!((*links).scored_every, 4);
            simlin_free_links(links);
        }
    }
}
