# Benchmarks

## Running benchmarks

All benchmarks use [Criterion.rs](https://bheisler.github.io/criterion.rs/book/) and live in `src/simlin-tests/benches/`.

```bash
# Run all benchmarks
cargo bench -p simlin-tests

# Run a specific benchmark suite
cargo bench -p simlin-tests --bench compiler
cargo bench -p simlin-tests --bench simulation
cargo bench -p simlin-tests --bench array_ops

# Run a specific benchmark group within a suite
cargo bench -p simlin-tests --bench compiler -- parse_mdl
cargo bench -p simlin-tests --bench compiler -- compile/clearn
```

Criterion saves results in `target/criterion/` and generates HTML reports in `target/criterion/<group>/report/index.html`.

## Benchmark suites

| Suite        | File                    | What it measures                                                  |
| ------------ | ----------------------- | ----------------------------------------------------------------- |
| `compiler`   | `benches/compiler.rs`   | Opening, compiling and analyzing real models (WRLD3, C-LEARN)     |
| `simulation` | `benches/simulation.rs` | Runs, slider interaction, compilation of synthetic models         |
| `array_ops`  | `benches/array_ops.rs`  | Array sum, element-wise add, broadcasting, multi-ref              |

### compiler benchmarks

The `compiler` suite measures what a host does with a model, on large, real-world models checked in under `test/`:

- **`parse_mdl`** — MDL text to `datamodel::Project` (lexing, parsing, conversion)
- **`compile`** — `datamodel::Project` to a `Simulation`, which runs are made from
- **`loops`** — a run and its feedback loops
- **`full_pipeline`** — MDL text to a `Simulation`

Models used:

- `wrld3` — World3 model (151 KB, ~3,800 lines), a classic system dynamics model
- `clearn` — C-LEARN climate model (1.4 MB, ~53,000 lines), a stress test for the compiler

## Measuring a change

Each way of measuring answers one question, and none stands in for another.

| Question | How |
|---|---|
| Is the work that was to go gone? | `valgrind --tool=callgrind`, which counts instructions by function and by line, the same every time |
| How much work went? | `perf stat -e instructions`, which two builds of one source give within about 0.1% |
| Is it faster? | wall clock, the two builds by turns |

- `scripts/perf-ab.py` runs two builds of `src/simlin-tests/examples/clearn_profile.rs` by turns and compares the medians of each stage (reading a file, compiling, running, loops with `--loops`); `--perf` counts instructions as well.
  Which of two builds the machine likes better is luck of up to 4% in time, so a smaller difference is no result.
- Give the same build as both sides in the same session: what that shows is the noise of the session, and a difference that is not well beyond it is no result either.
- A busy machine is a reason to wait and not to average more: look at the load first, and pin with `taskset`.
- Say beforehand what the change should do to each number, and what would show that it did not work.
- A shortcut has a cost of its own, which every input pays that it does not help: weigh the work it saves against that, and not how often it applies.
- Say of a number which measure it is of: "1.5% of instructions" and "1.5% of the time" are different claims.

What the native programs link for an allocator, mimalloc, is worth a fifth of the time to open a large Vensim file and to find loops, and less of a run; `clearn_profile` runs on it for that reason.

## Node benchmark of runs

`src/engine/bench/runs.mjs` times the runs of a model through `DirectBackend`, interpreted and by generated code ([engine](/src/engine/CLAUDE.md#generated-code)): the first after an edit of an equation or of a number, and two more with other numbers.

```bash
env -u DISABLE_WASM_OPT bash src/engine/build.sh

# C-LEARN and World3 are the default models
node src/engine/bench/runs.mjs

# On one processor, which V8 then compiles on too
taskset -c 0 node src/engine/bench/runs.mjs path/to/model.mdl
```

Pre-commit stages a faster gate build, whose timings do not represent what ships.
A run by generated code after an edit of an equation has the making of what the edit changed in it.

`src/engine/bench/pays.mjs` is where generated code pays: the first runs of a model of any number of equations, for any number of steps, against interpreting them.
The rule for when it is made (`pays` in `src/simlin-compiler/src/wasm/mod.rs`) rests on it; run it for sizes on both sides of the rule, with all processors and with one, before changing that.

```bash
node src/engine/bench/pays.mjs 5000 1000
taskset -c 0 node src/engine/bench/pays.mjs path/to/model.mdl 400
```

Results are reported in the PR or chat, not committed: the harness is regenerable, but checked-in numbers go stale and mislead.

## Node allocator benchmark for the wasm bundle

`src/engine/bench/clearn-alloc.mjs` compares two or more builds of the libsimlin wasm bundle on the full public-API pipeline for C-LEARN v77 -- `Project.openVensim`, `Model.simulate` (the compile), `Sim.runToEnd`, every series, the link scores, and dispose -- and prints median and min per stage plus the peak `memory.size`.
It exists to compare builds: **global allocators** (`src/libsimlin/src/lib.rs`), which opening a large file rests on and a synthetic allocation loop would not show, and the profiles that the module is built with (the workspace's `Cargo.toml`).

```bash
# Build the bundle to compare against on its branch and copy it out of
# src/engine/core/ first: build.sh overwrites the staged artifacts.
node --expose-gc src/engine/bench/clearn-alloc.mjs \
    dlmalloc=/path/to/main/libsimlin-browser.wasm \
    wasmalloc=src/engine/core/libsimlin-browser.wasm

# 20 iterations, exact memory.grow counts (needs wasm-tools on PATH)
node --expose-gc src/engine/bench/clearn-alloc.mjs --iters 20 --count-grows \
    a=/path/to/a.wasm b=/path/to/b.wasm
```

The bundles are interleaved (A, B, A, B, ...) so machine drift is shared rather than attributed to whichever ran last.
Each iteration runs on a fresh instance of a module compiled once per bundle: every iteration starts from a cold heap, the state a page load leaves the allocator in, and no iteration inherits fragmentation from the one before, while V8 keeps its optimized code for the shared module, so the warm-up iterations warm the JIT and only the JIT.
Instantiation is not timed.
Run it under both node 22 and node 24 (V8 12 and 13), with `--expose-gc` so it can collect between iterations and pinned with `taskset` to reduce drift; like the eval benchmark, its results belong in the PR or chat, never in a committed file.

## Node benchmark of one edit

`src/engine/bench/edit.mjs` times what one edit of an equation costs in the engine, by the calls the web editor makes for it and in their order: the patch, a run with every series, after which the user has the results, then reading the project back, the save, its errors, and what every variable depends on.
The calls are made in one process, so what they cost as messages between a page and its worker is not in it.
It takes one or more builds of the browser's module, so a change is measured against its base:

```bash
node --expose-gc src/engine/bench/edit.mjs --model test/metasd/WRLD3-03/wrld3-03.mdl \
    base=/path/to/base/libsimlin-browser.wasm new=src/engine/core/libsimlin-browser.wasm

# C-LEARN is the default model
node --expose-gc src/engine/bench/edit.mjs base=/path/to/base.wasm new=/path/to/new.wasm
```

One project stays open for all the edits, as in a tab of the editor, and the first edit after opening is reported apart.
What the page does with the answers (its copy of the project, the drawing, the sparklines) is not timed.
Build the modules as they ship (`env -u DISABLE_WASM_OPT bash src/engine/build.sh`); results belong in the PR or chat, never in a committed file.

## Editing latency at the libsimlin FFI

`src/libsimlin/examples/editing_latency.rs` times, call by call, what a native host pays to edit a diagram through libsimlin: a hit test for every pointer move and press, the tap, drag and nudge planners, the scene a host redraws after an edit, how long an equation edit holds the project's datamodel lock, which is how long a hit test or a press from another thread waits meanwhile, what the simulation after it takes (it compiles with the datamodel released), and what a hover at display rate waits while edits land on another thread.

```bash
# World3 (864 drawn elements)
cargo run --release -p simlin --example editing_latency -- test/metasd/WRLD3-03/wrld3-03.mdl

# C-LEARN (4059 drawn elements); fewer samples keep the slow scenarios short
cargo run --release -p simlin --example editing_latency -- "test/xmutil_test_models/C-LEARN v77 for Vensim.mdl" --samples 40
```

It prints the p50, p90, p99, max and mean of every scenario.
It keeps the system allocator, which a host runs on when it builds libsimlin without the `mimalloc` feature, and its results belong in the PR or chat, never in a committed file.

To see where the time goes, build it with symbols and record it under a sampling profiler, as [Profiling](#profiling) describes.
The `bench` profile is `release` with debug info and no stripping, and cargo writes its examples to `target/release/examples/`:

```bash
cargo build --profile bench -p simlin --example editing_latency
perf record -g -- target/release/examples/editing_latency test/metasd/WRLD3-03/wrld3-03.mdl --samples 600
perf report
```

## Memory at the libsimlin FFI

`src/libsimlin/examples/memory_census.rs` measures what a native host holds while it works on a model, step by step through the entry points a host calls.
A counting global allocator over the system allocator reports the heap each step leaves live and the peak reached during it, and a retained size is attributed by dropping one owner at a time (a run, an undo copy, the compiled project) and reading how far the live count falls.

```bash
# Every workload in one process
cargo run --release -p simlin --example memory_census -- "test/xmutil_test_models/C-LEARN v77 for Vensim.mdl"

# One workload per process, beside the process's own peak (GNU time on Linux)
/usr/bin/time -v target/release/examples/memory_census test/metasd/WRLD3-03/wrld3-03.mdl --workload undo --edits 50
```

The workloads are `open`, `simulate` (compile, run and read the series a diagram's sparklines draw), `diagnostics`, `loops` (the model's loops, a run with its links, and its loops), `undo` (`--edits` edits landed the way a host lands them, each copied for the undo history, then all undone; `--edit` picks what each changes: `equation`, the default, for the first constant's equation, `last-equation` for the last constant's, `move` for an aux nudged by a unit, and `rename` for the last constant renamed and back, and `synced-equation` for the first constant's equation followed by a diagram sync, since a copy that shares what its edit leaves alone costs only what the edit reaches) and `draft` (an equation draft previewed on a scratch copy).
The live count covers the heap alone: the allocator's own retention and anything outside the heap show only in the process's peak.
Like the other harnesses, its results belong in the PR or chat, never in a committed file.

## Profiling

### Build a benchmark binary for profiling

Criterion benchmark binaries are standalone executables.
To build one without running it:

```bash
cargo bench -p simlin-tests --bench compiler --no-run
```

The binary will be in `target/release/deps/compiler-<hash>`.
Find the exact path with:

```bash
cargo bench -p simlin-tests --bench compiler --no-run 2>&1 | grep -o 'target/[^ ]*'
```

### CPU profiling with perf (Linux)

```bash
# Record a profile (run a single benchmark to keep the profile focused)
perf record -g -- target/release/deps/compiler-* --bench parse_mdl/clearn

# View the report
perf report

# Generate a flamegraph (requires https://github.com/brendangregg/FlameGraph)
perf script | stackcollapse-perf.pl | flamegraph.pl > flamegraph.svg
```

Alternatively, use `cargo-flamegraph`:

```bash
cargo install flamegraph
cargo flamegraph --bench compiler -- --bench parse_mdl/clearn
```

### CPU profiling with callgrind (valgrind)

Callgrind provides instruction-level profiling and call graphs.
It runs the program under emulation, so it's slower but gives precise, deterministic results unaffected by system load.

```bash
# Profile a specific benchmark
valgrind --tool=callgrind --callgrind-out-file=callgrind.out \
    target/release/deps/compiler-* --bench parse_mdl/clearn

# Analyze results
callgrind_annotate callgrind.out
# Or use the graphical viewer:
kcachegrind callgrind.out
```

A release build inlines small hot code into its callers, so a per-function listing has no row for "all hashing" or "all refcounting".
`scripts/callgrind-by-file.py` sums a profile by the source file each instruction came from, which sees through inlining, and lists the functions paying for one file; its header has the commands for profiling one compile of a model with `src/simlin-tests/examples/clearn_profile.rs`.

### Allocation profiling with DHAT (valgrind)

DHAT tracks every allocation: size, lifetime, and access patterns.
Useful for finding unnecessary allocations or short-lived temporaries.

```bash
valgrind --tool=dhat \
    target/release/deps/compiler-* --bench parse_mdl/clearn

# Opens an interactive viewer in Firefox/Chrome
# The output file is dhat-out-<pid>.txt
```

View results at https://valgrind.org/docs/manual/dh-manual.html or use `dh_view.html` from the valgrind distribution.

### Allocation profiling with heaptrack

[heaptrack](https://github.com/KDE/heaptrack) is lighter-weight than DHAT and produces flamegraphs of allocation sites.

```bash
heaptrack target/release/deps/compiler-* --bench parse_mdl/clearn

# Analyze (TUI)
heaptrack_print heaptrack.compiler-*.zst

# Analyze (GUI)
heaptrack_gui heaptrack.compiler-*.zst
```

### CPU + allocation profiling with gperftools

[gperftools](https://github.com/gperftools/gperftools) provides both CPU and heap profiling via `LD_PRELOAD`.

```bash
# CPU profile
LD_PRELOAD=/usr/lib/libprofiler.so CPUPROFILE=cpu.prof \
    target/release/deps/compiler-* --bench parse_mdl/clearn

# Heap profile
LD_PRELOAD=/usr/lib/libtcmalloc.so HEAPPROFILE=heap.prof \
    target/release/deps/compiler-* --bench parse_mdl/clearn

# View (requires google-pprof or go tool pprof)
pprof --web target/release/deps/compiler-* cpu.prof
pprof --web target/release/deps/compiler-* heap.prof.0001.heap
```

### Allocation counting with the global allocator

For tracking allocation counts and bytes in CI or quick checks, Rust's global allocator can be overridden.
This isn't wired up in the benchmarks by default, but you can use it in a one-off test:

```rust
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingAlloc;
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static A: CountingAlloc = CountingAlloc;
```

## Comparing results

Criterion automatically compares against the previous run and reports statistical significance.
To save an explicit baseline for later comparison:

```bash
# Save a baseline
cargo bench -p simlin-tests --bench compiler -- --save-baseline before-change

# Run again after making changes
cargo bench -p simlin-tests --bench compiler -- --baseline before-change
```

HTML comparison reports are generated in `target/criterion/<group>/report/index.html`.

## Tips

- Use `-- <filter>` to run only matching benchmarks (e.g., `-- parse_mdl/clearn`).
- Build in release mode (`cargo bench` does this automatically) for representative profiles.
- The benchmarks configure `measurement_time` (10-15s) in code, which gives external profilers enough sustained CPU activity to collect meaningful data.
- When using valgrind tools, the 10-30x slowdown means you may want to reduce `measurement_time` in the benchmark source or filter to a single benchmark.
- For allocation analysis, compare total allocation counts before and after a change rather than absolute numbers — the counts are deterministic across runs.
