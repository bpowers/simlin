// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What it takes to open, compile and analyze real models (WRLD3, C-LEARN).
//!
//! - `parse_mdl` -- MDL text -> `datamodel::Project`
//! - `compile` -- `datamodel::Project` -> `Simulation`, which a run is made from
//! - `loops` -- a run and its feedback loops
//! - `full_pipeline` -- MDL text -> `Simulation`
//!
//! See `docs/dev/benchmarks.md` for instructions on using valgrind/callgrind,
//! perf, and gperftools/heaptrack to analyze allocations and CPU time.

use std::path::Path;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, black_box, criterion_group, criterion_main};
use simlin_base::datamodel;
use simlin_engine::{Compilation, Simulation, loops};
use simlin_formats::open_vensim;

// Back this harness with mimalloc, the allocator every native binary that
// embeds the engine installs. The compile path is allocation-bound, so timing
// it against the system allocator measures one no shipped build runs and
// over-credits any change that only moves malloc traffic.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Model metadata for benchmark parameterization.
struct ModelFixture {
    name: &'static str,
    /// Path relative to the workspace root (i.e. the repo's `test/` directory).
    rel_path: &'static str,
}

static MODELS: &[ModelFixture] = &[
    ModelFixture {
        name: "wrld3",
        rel_path: "test/metasd/WRLD3-03/wrld3-03.mdl",
    },
    ModelFixture {
        name: "clearn",
        rel_path: "test/xmutil_test_models/C-LEARN v77 for Vensim.mdl",
    },
];

/// Resolve a fixture path to an absolute path using CARGO_MANIFEST_DIR.
fn fixture_path(fixture: &ModelFixture) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(fixture.rel_path)
}

/// Load model contents at benchmark setup time.  Panics on missing files so
/// CI catches missing test data immediately.
fn load_model(fixture: &ModelFixture) -> String {
    let path = fixture_path(fixture);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read model file '{}': {e}", path.display()))
}

fn open(fixture: &ModelFixture) -> datamodel::Project {
    open_vensim(&load_model(fixture)).unwrap()
}

/// Benchmark: MDL text -> datamodel::Project.
///
/// Measures the combined cost of lexing, parsing, and MDL-to-datamodel
/// conversion.
fn bench_parse_mdl(c: &mut Criterion) {
    let mut group = c.benchmark_group("parse_mdl");
    group.measurement_time(Duration::from_secs(10));

    for fixture in MODELS {
        let contents = load_model(fixture);
        group.bench_with_input(
            BenchmarkId::from_parameter(fixture.name),
            &contents,
            |b, contents| {
                b.iter(|| black_box(open_vensim(contents).unwrap()));
            },
        );
    }

    group.finish();
}

/// Benchmark: datamodel::Project -> Simulation.
fn bench_compile(c: &mut Criterion) {
    let mut group = c.benchmark_group("compile");
    group.measurement_time(Duration::from_secs(10));
    for fixture in MODELS {
        let project = open(fixture);
        group.bench_function(BenchmarkId::from_parameter(fixture.name), |b| {
            b.iter(|| black_box(Simulation::compile(&project, "main").unwrap()));
        });
    }
    group.finish();
}

/// Benchmark: a run of a model and its feedback loops.
fn bench_loops(c: &mut Criterion) {
    let mut group = c.benchmark_group("loops");
    group
        .measurement_time(Duration::from_secs(20))
        .sample_size(10);
    for fixture in MODELS {
        let compilation = Compilation::new(&open(fixture), "main");
        group.bench_function(BenchmarkId::from_parameter(fixture.name), |b| {
            b.iter(|| black_box(loops::analyze(&compilation, None)));
        });
    }
    group.finish();
}

/// Benchmark: MDL text -> Simulation.
fn bench_full_pipeline(c: &mut Criterion) {
    let mut group = c.benchmark_group("full_pipeline");
    group.measurement_time(Duration::from_secs(15));
    for fixture in MODELS {
        let contents = load_model(fixture);
        group.bench_function(BenchmarkId::from_parameter(fixture.name), |b| {
            b.iter(|| {
                let project = open_vensim(&contents).unwrap();
                black_box(Simulation::compile(&project, "main").unwrap())
            });
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_parse_mdl,
    bench_compile,
    bench_loops,
    bench_full_pipeline,
);
criterion_main!(benches);
