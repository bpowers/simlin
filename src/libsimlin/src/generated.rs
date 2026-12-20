// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Generated code for the runs of the library as WebAssembly
//! (`simlin_engine::simulation::wasm`).
//!
//! The library makes the bytes of a module and cannot make a module of them: its
//! host can, puts the function that it gives in the library's function table, and
//! says where. The functions here are that conversation, and the ones that such a
//! module calls. No other target has them, so the header does not.
//!
//! A project has the module of the last model that one was made for. A run of it
//! uses that if the model has the same equations, so changing a number of a model
//! makes nothing anew. When nothing uses a module any longer the host is told of
//! the place that its function had.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::sync::{Arc, Mutex};

use simlin_engine::simulation::wasm::{self, Call, Lent, Unmade};

use crate::{require_sim, SimlinSim};

/// The modules that the host is making.
static UNMADE: Mutex<Option<Unmade>> = Mutex::new(None);
/// The places whose functions nothing uses any longer, for the host to take back.
static UNUSED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// The function of a module, by its place in this one's table.
#[derive(Debug)]
struct Place(u32);

/// What that function is: `wasm::Call` says what it is given.
type Function = extern "C" fn(*const Cell<f64>, *const f64, *mut c_void);

impl Call for Place {
    fn call(&self, lent: &mut Lent) {
        let (memory, numbers) = (lent.memory(), lent.numbers());
        // SAFETY: a pointer to a function is its place in the table, and the host
        // put a function of this type there, which stays until it is told that the
        // place is unused (`simlin_generated_made`).
        let run = unsafe { std::mem::transmute::<*const (), Function>(self.0 as *const ()) };
        run(memory, numbers, ptr::from_mut(lent).cast());
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        UNUSED.lock().unwrap().push(self.0);
    }
}

/// Has the steps of a simulation worked out by generated code, if that is worth it or
/// `always`. Says whether the host has modules to make for that, which
/// `simlin_generated_next` gives it one after another.
///
/// # Safety
/// - `sim` must be a valid pointer to a SimlinSim
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_begin(sim: *mut SimlinSim, always: bool) -> bool {
    let Ok(sim) = require_sim(sim) else {
        return false;
    };
    let mut state = sim.state.lock().unwrap();
    let Some(run) = state.run.as_mut().and_then(|run| run.of_arrays()) else {
        return false;
    };
    if run.is_generated() {
        return false;
    }
    let kept = (*(*sim.model).project).generated.lock().unwrap();
    if let Some(generated) = kept.as_ref().filter(|g| g.is_of(run.compiled())) {
        run.work_out_by(generated.clone());
        return false;
    }
    if !always && !wasm::is_worth_it(run) {
        return false;
    }
    let unmade = Unmade::new(run.compiled(), kept.as_deref());
    let is_some = unmade.is_some();
    *UNMADE.lock().unwrap() = unmade;
    is_some
}

/// The bytes of the next module that the host is to make, which are there until it
/// says that it has (`simlin_generated_made`); or NULL if there is no other, and then
/// the simulation and those to come of the model have generated code.
///
/// # Safety
/// - `sim` must be the simulation that `simlin_generated_begin` was called with
/// - `out_len` must be valid for writing
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_next(
    sim: *mut SimlinSim,
    out_len: *mut usize,
) -> *const u8 {
    let mut unmade = UNMADE.lock().unwrap();
    if let Some(bytes) = unmade.as_ref().and_then(Unmade::next) {
        *out_len = bytes.len();
        return bytes.as_ptr();
    }
    if let (Ok(sim), Some(generated)) = (require_sim(sim), unmade.take().and_then(Unmade::finish)) {
        let generated = Arc::new(generated);
        let mut state = sim.state.lock().unwrap();
        if let Some(run) = state.run.as_mut().and_then(|run| run.of_arrays()) {
            run.work_out_by(generated.clone());
        }
        *(*(*sim.model).project).generated.lock().unwrap() = Some(generated);
    }
    ptr::null()
}

/// Takes the module that `simlin_generated_next` gave the bytes of: its function `run`
/// is in the function table at `place`, where nothing else may be until
/// `simlin_generated_unused` gives the place back. 0, where no function is, says that
/// the host could not make it, and then the simulation does without.
///
/// # Safety
/// - the function at `place` must be that of the module
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_made(place: u32) {
    let mut unmade = UNMADE.lock().unwrap();
    if place == 0 {
        *unmade = None;
    } else if let Some(unmade) = &mut *unmade {
        unmade.made(Box::new(Place(place)));
    }
}

/// A place in the function table that nothing uses any longer, or 0 if there is
/// none. The host takes the function away and may use the place again.
#[no_mangle]
pub extern "C" fn simlin_generated_unused() -> u32 {
    UNUSED.lock().unwrap().pop().unwrap_or(0)
}

/// What the module that is running was lent.
///
/// # Safety
/// - `lent` must be what the module was called with
unsafe fn lent<'a>(lent: *mut c_void) -> &'a mut Lent<'a> {
    // `Place::call` borrows it for as long as the module runs, and uses it no
    // more itself; the functions below end before the module goes on. A module
    // without threads runs one of them at a time.
    &mut *lent.cast()
}

/// # Safety
/// - only for a module to call, with the `lent` that it was called with, as are all
///   of these
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_interpret(it: *mut c_void, from: u32, to: u32) {
    lent(it).interpret(from, to);
}

/// # Safety
/// - as `simlin_generated_interpret`
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_find(
    it: *mut c_void,
    grid: u32,
    count: u32,
    x: f64,
    hint: u32,
) -> u32 {
    lent(it).find(grid, count, x, hint)
}

/// # Safety
/// - as `simlin_generated_interpret`
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_lookup(
    it: *mut c_void,
    table: u32,
    mode: u32,
    x: f64,
    hint: u32,
) -> f64 {
    lent(it).lookup(table, mode, x, hint)
}

/// # Safety
/// - as `simlin_generated_interpret`
#[no_mangle]
pub unsafe extern "C" fn simlin_generated_ternary(
    it: *mut c_void,
    op: u32,
    a: f64,
    b: f64,
    c: f64,
) -> f64 {
    lent(it).ternary(op, a, b, c)
}

#[no_mangle]
pub extern "C" fn simlin_generated_binary(op: u32, a: f64, b: f64) -> f64 {
    wasm::call_binary(op, a, b)
}

#[no_mangle]
pub extern "C" fn simlin_generated_unary(op: u32, a: f64) -> f64 {
    wasm::call_unary(op, a)
}

#[no_mangle]
pub extern "C" fn simlin_generated_equal(a: f64, b: f64) -> bool {
    wasm::call_equal(a, b)
}
