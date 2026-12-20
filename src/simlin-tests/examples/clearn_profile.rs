// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Standalone profiling harness for the C-LEARN hero model.
//!
//! Times each pipeline stage (parse, compile, run and, when asked, its loops)
//! and reports allocation counts / peak live bytes per stage via a counting
//! global allocator. Designed as a focused `perf record` / heaptrack target:
//! set `CLEARN_PROFILE=compile` or `CLEARN_PROFILE=run` and a high iteration
//! count to give an external sampler sustained signal on one stage.
//!
//! Usage:
//!   cargo run --release -p simlin-tests --features instruments --example clearn_profile
//!   CLEARN_COMPILE_ITERS=20 CLEARN_PROFILE=compile \
//!     perf record -g -- target/release/examples/clearn_profile
//!   CLEARN_RUN_ITERS=200 CLEARN_PROFILE=run \
//!     perf record -g -- target/release/examples/clearn_profile
//!
//! Environment:
//!   CLEARN_MODEL          override the .mdl path
//!   CLEARN_LOOPS          "1" to also time the feedback loops of a run
//!   CLEARN_COMPILE_ITERS  extra compile-only iterations (default 0)
//!   CLEARN_RUN_ITERS      extra run-only iterations (default 0)
//!   CLEARN_PROFILE        "compile" | "run" | "both" (default both) -- which
//!                         extra-iteration loop(s) to execute
//!   CLEARN_COUNT_ALLOCS   "1" to count allocations per phase (distorts timing)
//!   CLEARN_ALLOC_HIST     "1" to also print, per phase, a histogram of
//!                         allocation and realloc sizes (implies counting)
//!   CLEARN_DIAGNOSTICS    "1" to also put what there is to say of the model into
//!                         words in the compile phase, as every product path that
//!                         reports errors does

use std::alloc::{GlobalAlloc, Layout};

// Back the counting allocator with mimalloc, which is what every native binary
// embedding the engine installs (simlin-cli, simlin-mcp, and libsimlin under
// its `mimalloc` feature, which pysimlin's build turns on).
// The compile path is allocation-bound, so profiling against system malloc
// measures an allocator no shipped native build runs.
use mimalloc::MiMalloc as Backing;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use simlin_base::datamodel;
use simlin_engine::{Compilation, Simulation, loops};
use simlin_formats::open_vensim;

// --- Counting allocator -----------------------------------------------------
//
// Tracks cumulative allocation calls/bytes plus live bytes and a high-water
// mark. A `GlobalAlloc` must be `Sync` and serves every thread in the process,
// so the counters are atomic and the peak is maintained with a CAS loop. That
// is a requirement of the allocator position, not of the workload, which runs on
// one thread. `realloc` is overridden so reallocs can be histogrammed
// separately (an allocator serves a grow-in-place very differently from a
// fresh block), but each one is still counted as one allocation of the new
// size, exactly as the default `GlobalAlloc::realloc` (alloc + copy + dealloc)
// would count it, so the `allocs` column does not depend on the override.

struct Counting;

static COUNTING_ON: AtomicBool = AtomicBool::new(false);
static HIST_ON: AtomicBool = AtomicBool::new(false);
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static REALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

// Size-class histogram (CLEARN_ALLOC_HIST=1). Bins are 8 bytes wide up to
// 1 KiB, the range a size-class allocator serves from per-class pages, and one
// bin per power of two above that. Reallocs are binned by their NEW size.
const HIST_SMALL_BINS: usize = 128;
const HIST_LARGE_BINS: usize = 22;
const HIST_BINS: usize = HIST_SMALL_BINS + HIST_LARGE_BINS;
static HIST_ALLOCS: [AtomicUsize; HIST_BINS] = [const { AtomicUsize::new(0) }; HIST_BINS];
static HIST_BYTES: [AtomicUsize; HIST_BINS] = [const { AtomicUsize::new(0) }; HIST_BINS];
static HIST_REALLOCS: [AtomicUsize; HIST_BINS] = [const { AtomicUsize::new(0) }; HIST_BINS];

fn hist_bin(size: usize) -> usize {
    if size <= 8 * HIST_SMALL_BINS {
        // 1..=8 -> 0, 9..=16 -> 1, ...; a zero-size request never reaches
        // GlobalAlloc, but clamp anyway.
        (size.max(1) - 1) / 8
    } else {
        // ceil(log2(size)): 1025..=2048 -> 11, 2049..=4096 -> 12, ...
        let log2 = (usize::BITS - (size - 1).leading_zeros()) as usize;
        HIST_SMALL_BINS + (log2 - 11).min(HIST_LARGE_BINS - 1)
    }
}

/// The inclusive upper size bound of a histogram bin, for printing.
fn hist_bin_upper(bin: usize) -> usize {
    if bin < HIST_SMALL_BINS {
        8 * (bin + 1)
    } else {
        1usize << (11 + bin - HIST_SMALL_BINS)
    }
}

fn record_live(delta: isize) {
    let live = if delta >= 0 {
        LIVE_BYTES.fetch_add(delta as usize, Ordering::Relaxed) + delta as usize
    } else {
        LIVE_BYTES.fetch_sub(delta.unsigned_abs(), Ordering::Relaxed) - delta.unsigned_abs()
    };
    let mut peak = PEAK_BYTES.load(Ordering::Relaxed);
    while live > peak {
        match PEAK_BYTES.compare_exchange_weak(peak, live, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(observed) => peak = observed,
        }
    }
}

fn record_alloc(size: usize, realloc: bool) {
    ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
    ALLOC_BYTES.fetch_add(size, Ordering::Relaxed);
    if HIST_ON.load(Ordering::Relaxed) {
        let bin = hist_bin(size);
        HIST_ALLOCS[bin].fetch_add(1, Ordering::Relaxed);
        HIST_BYTES[bin].fetch_add(size, Ordering::Relaxed);
        if realloc {
            HIST_REALLOCS[bin].fetch_add(1, Ordering::Relaxed);
        }
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { Backing.alloc(layout) };
        // Counting is gated so the default run measures true wall-clock without
        // per-allocation atomic overhead. Enable with CLEARN_COUNT_ALLOCS=1 to
        // get allocation counts (at the cost of distorted timing).
        if !p.is_null() && COUNTING_ON.load(Ordering::Relaxed) {
            record_alloc(layout.size(), false);
            record_live(layout.size() as isize);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { Backing.dealloc(ptr, layout) };
        if COUNTING_ON.load(Ordering::Relaxed) {
            LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { Backing.realloc(ptr, layout, new_size) };
        if !p.is_null() && COUNTING_ON.load(Ordering::Relaxed) {
            REALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            record_alloc(new_size, true);
            record_live(new_size as isize - layout.size() as isize);
        }
        p
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[derive(Clone, Copy)]
struct Snap {
    calls: usize,
    bytes: usize,
    reallocs: usize,
    live: usize,
}

fn snap() -> Snap {
    Snap {
        calls: ALLOC_CALLS.load(Ordering::Relaxed),
        bytes: ALLOC_BYTES.load(Ordering::Relaxed),
        reallocs: REALLOC_CALLS.load(Ordering::Relaxed),
        live: LIVE_BYTES.load(Ordering::Relaxed),
    }
}

/// The histogram counters at one instant.
struct HistSnap {
    allocs: [usize; HIST_BINS],
    bytes: [usize; HIST_BINS],
    reallocs: [usize; HIST_BINS],
}

fn hist_snap() -> HistSnap {
    let load = |counters: &[AtomicUsize; HIST_BINS]| {
        let mut out = [0usize; HIST_BINS];
        for (slot, counter) in out.iter_mut().zip(counters) {
            *slot = counter.load(Ordering::Relaxed);
        }
        out
    };
    HistSnap {
        allocs: load(&HIST_ALLOCS),
        bytes: load(&HIST_BYTES),
        reallocs: load(&HIST_REALLOCS),
    }
}

/// Print the non-empty bins of the histogram delta between two snapshots:
/// allocation count (with its share of the phase's allocations and the running
/// cumulative share), bytes requested, and how many of the bin's allocations
/// arrived as reallocs.
fn print_hist_delta(before: &HistSnap, after: &HistSnap) {
    let total: usize = (0..HIST_BINS)
        .map(|bin| after.allocs[bin] - before.allocs[bin])
        .sum();
    if total == 0 {
        return;
    }
    println!("  size histogram (bin upper bound, inclusive):");
    println!(
        "    {:>12} {:>10} {:>6} {:>6} {:>10} {:>9}",
        "size <=", "allocs", "%", "cum%", "MiB", "reallocs"
    );
    let mut cum = 0usize;
    for bin in 0..HIST_BINS {
        let allocs = after.allocs[bin] - before.allocs[bin];
        if allocs == 0 {
            continue;
        }
        cum += allocs;
        println!(
            "    {:>12} {:>10} {:>6.2} {:>6.2} {:>10.2} {:>9}",
            hist_bin_upper(bin),
            allocs,
            100.0 * allocs as f64 / total as f64,
            100.0 * cum as f64 / total as f64,
            mib(after.bytes[bin] - before.bytes[bin]),
            after.reallocs[bin] - before.reallocs[bin],
        );
    }
}

/// Reset the peak high-water mark to the current live bytes so the next phase's
/// peak is measured relative to its own starting point.
fn reset_peak() {
    PEAK_BYTES.store(LIVE_BYTES.load(Ordering::Relaxed), Ordering::Relaxed);
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Run `f` as a measured phase: report wall time, allocation calls/bytes during
/// the phase, net retained (live) bytes, and peak live bytes reached.
fn phase<T>(name: &str, f: impl FnOnce() -> T) -> T {
    reset_peak();
    let hist_before = HIST_ON.load(Ordering::Relaxed).then(hist_snap);
    let before = snap();
    let t0 = Instant::now();
    let out = f();
    let elapsed = t0.elapsed();
    let after = snap();
    let peak = PEAK_BYTES.load(Ordering::Relaxed);

    let calls = after.calls - before.calls;
    let bytes = after.bytes - before.bytes;
    let reallocs = after.reallocs - before.reallocs;
    let retained = after.live as i64 - before.live as i64;

    println!(
        "{name:<22} {:>9.2} ms | allocs {:>10} | alloc'd {:>9.1} MiB | retained {:>+8.1} MiB | peak {:>8.1} MiB | reallocs {:>8}",
        elapsed.as_secs_f64() * 1000.0,
        calls,
        mib(bytes),
        retained as f64 / (1024.0 * 1024.0),
        mib(peak),
        reallocs,
    );
    if let Some(hist_before) = hist_before {
        print_hist_delta(&hist_before, &hist_snap());
    }
    out
}

fn model_path() -> String {
    if let Ok(p) = std::env::var("CLEARN_MODEL") {
        return p;
    }
    format!(
        "{}/../../test/xmutil_test_models/C-LEARN v77 for Vensim.mdl",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn compile(project: &datamodel::Project, diagnostics: bool) -> Compilation {
    let compilation = Compilation::new(project, "main");
    if diagnostics {
        std::hint::black_box(compilation.diagnostics(project));
    }
    compilation
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn main() {
    let path = model_path();
    let compile_iters = env_usize("CLEARN_COMPILE_ITERS", 0);
    let run_iters = env_usize("CLEARN_RUN_ITERS", 0);
    let which = std::env::var("CLEARN_PROFILE").unwrap_or_else(|_| "both".to_string());
    let with_loops = std::env::var("CLEARN_LOOPS").is_ok_and(|v| v != "0");
    let diagnostics = std::env::var("CLEARN_DIAGNOSTICS").is_ok_and(|v| v != "0");
    if std::env::var("CLEARN_COUNT_ALLOCS").is_ok_and(|v| v != "0") {
        COUNTING_ON.store(true, Ordering::Relaxed);
    }
    if std::env::var("CLEARN_ALLOC_HIST").is_ok_and(|v| v != "0") {
        COUNTING_ON.store(true, Ordering::Relaxed);
        HIST_ON.store(true, Ordering::Relaxed);
    }

    println!("model: {path}");
    println!("loops: {with_loops}");
    println!("diagnostics: {diagnostics}");

    let contents = phase("read_file", || {
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"))
    });
    println!(
        "  source: {} bytes, {} lines",
        contents.len(),
        contents.lines().count()
    );

    let datamodel = phase("parse (open_vensim)", || open_vensim(&contents).unwrap());
    let n_models = datamodel.models.len();
    let n_vars: usize = datamodel.models.iter().map(|m| m.variables.len()).sum();
    println!(
        "  models: {n_models}, datamodel variables: {n_vars}, dims: {}",
        datamodel.dimensions.len()
    );

    let compilation = phase("compile", || compile(&datamodel, diagnostics));
    let simulation: Simulation = compilation.simulation().unwrap();
    println!("  values: {}", simulation.row_len());

    let mut run = phase("make a run", || simulation.run().unwrap());
    phase("run_to_end", || run.run_to_end().unwrap());
    let results = run.into_results();
    println!(
        "  result slots/step: {}, saved steps: {}",
        results.step_size, results.step_count
    );
    if with_loops {
        let found = phase("loops", || loops::analyze(&compilation, None));
        println!("  loops: {:?}", found.counts());
    }

    // Extra-iteration loops for external samplers (perf/heaptrack). Kept out of
    // the per-phase accounting above; these print only aggregate timing.
    let do_compile = which == "both" || which == "compile";
    let do_run = which == "both" || which == "run";

    if compile_iters > 0 && do_compile {
        let t0 = Instant::now();
        for _ in 0..compile_iters {
            std::hint::black_box(compile(&datamodel, diagnostics));
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / compile_iters as f64;
        println!("compile x{compile_iters}: {per:.2} ms/iter");
    }

    if run_iters > 0 && do_run {
        let t0 = Instant::now();
        for _ in 0..run_iters {
            let mut run = simulation.run().unwrap();
            run.run_to_end().unwrap();
            std::hint::black_box(&run);
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / run_iters as f64;
        println!("run x{run_iters}: {per:.2} ms/iter (incl. making it)");
    }
}
