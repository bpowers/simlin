// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a run of array equations costs: a sum, an addition element by element, one
//! array read several times, and two arrays that fill a matrix.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use simlin_engine::Simulation;
use simlin_engine::test_common::TestProject;

// Back this harness with mimalloc, the allocator every native binary that
// embeds the engine installs. The compile path is allocation-bound, so timing
// it against the system allocator measures one no shipped build runs and
// over-credits any change that only moves malloc traffic.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Times a run of each of some projects.
fn bench(c: &mut Criterion, name: &str, projects: Vec<(String, TestProject)>) {
    let mut group = c.benchmark_group(name);
    for (id, project) in projects {
        let compiled = Simulation::compile(&project.build_datamodel(), "main").unwrap();
        group.bench_function(BenchmarkId::from_parameter(id), |b| {
            b.iter(|| {
                let mut run = compiled.run().unwrap();
                run.run_to_end().unwrap();
                black_box(run.into_results())
            });
        });
    }
    group.finish();
}

fn of_size(size: u32) -> TestProject {
    TestProject::new("array_ops")
        .indexed_dimension("Idx", size)
        .array_const("a[Idx]", 1.0)
        .array_const("b[Idx]", 2.0)
}

fn bench_array_ops(c: &mut Criterion) {
    let sizes = [100, 500, 1000, 5000];
    let of = |equation: fn(TestProject) -> TestProject| {
        let project = |size: &u32| (size.to_string(), equation(of_size(*size)));
        sizes.iter().map(project).collect()
    };
    bench(c, "array_sum", of(|p| p.scalar_aux("total", "SUM(a[*])")));
    bench(
        c,
        "elementwise_add",
        of(|p| p.array_aux("result[Idx]", "a[*] + b[*]")),
    );
    let refs = |n: usize| {
        let sum = vec!["a[*]"; n].join(" + ");
        (n.to_string(), of_size(1000).array_aux("result[Idx]", &sum))
    };
    bench(c, "same_array_refs", (2..=5).map(refs).collect());
    let broadcast = |(rows, columns): (u32, u32)| {
        let project = TestProject::new("broadcast")
            .indexed_dimension("DimA", rows)
            .indexed_dimension("DimB", columns)
            .array_const("vec_a[DimA]", 1.0)
            .array_const("vec_b[DimB]", 2.0)
            .array_aux("matrix[DimA,DimB]", "vec_a[DimA] + vec_b[DimB]");
        (format!("{rows}x{columns}"), project)
    };
    let sizes = [(10, 100), (50, 50), (100, 100)];
    bench(c, "broadcast", sizes.map(broadcast).into());
}

criterion_group!(benches, bench_array_ops);
criterion_main!(benches);
