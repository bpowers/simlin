# @simlin/engine

TypeScript API for interacting with the WASM-compiled simulation engine.
Promise-based; in the browser, WASM runs in a Web Worker to avoid jank.

## WASM artifacts

`build.sh` produces two wasm binaries in the gitignored `core` output directory (each with a `.raw` sibling, build.sh's wasm-opt change-detection cache, and a `.mode` stamp recording whether wasm-opt ran).
The two build concurrently, each in its own target directory.
`DISABLE_WASM_OPT=1` (the pre-commit hook and CI's PR lanes) marks a gate build: build.sh skips wasm-opt and compiles with the workspace's `wasm-gate` cargo profile (opt-level 3, no LTO, parallel codegen, ~21 s per artifact on an engine change) instead of the shipping `wasm-release` profile (fat LTO, codegen-units 1, ~120 s); the workspace Cargo.toml carries the measured trade-off, and `.github/workflows/wasm-opt.yml` is the lane that tests the shipping build.
`tests/build-sh.test.ts` pins the orchestration (concurrency, failure propagation, profile selection) against stub tools:

- `libsimlin.wasm` -- full build (libsimlin default features, including `png_render`).
  Loaded by Node via `wasm.node.ts`; `src/server`'s model-preview pipeline calls `Project.renderPng`, which needs the `simlin_project_render_png` export.
- `libsimlin-browser.wasm` -- slim `--no-default-features` build, imported by `wasm.browser.ts` and bundled into SPAs (the notebook widget ships the same file beside its JS and hands the bytes to the engine at runtime; see the flavors below).
  Omits the PNG rasterization stack (resvg + text shaping + embedded font, ~17% of the full binary); calling `Project.renderPng` against it throws a descriptive error from `src/internal/import-export.ts`.
  SVG rendering (pure string generation) remains available.

`tests/wasm-artifacts.test.ts` pins this contract (export presence/absence and the size delta); `scripts/verify-deploy-build.sh` re-checks it on the assembled deploy.
`WASM_STACK` in build.sh is the stack in the module's own memory, and `tests/deep-equations.test.ts` holds both artifacts to taking the deepest equations that the parsers let through, on as much of the other stack as a worker has in Chrome.
Both files ship in the npm package; the GAE deploy excludes the browser artifact from the upload (`.gcloudignore`) because rsbuild bundles a hashed copy into the SPA's static assets.

For global development standards, see the root [CLAUDE.md](/CLAUDE.md).
For build/test/lint commands, see [docs/dev/commands.md](/docs/dev/commands.md).

## Key Files

- `src/project.ts` -- `Project` class: primary public API for loading and querying projects
- `src/model.ts` -- `Model` class: individual SD model interface
- `src/sim.ts` -- `Sim` class: simulation runner
- `src/backend.ts` -- Backend abstraction interface
- `src/worker-backend.ts` -- Web Worker backend (browser)
- `src/direct-backend.ts` -- Direct backend (Node.js / tests)
- `src/worker-server.ts` -- Worker coordination and lifecycle
- `src/types.ts` -- TypeScript types and interfaces
- `src/json-types.ts` -- JSON serialization types
- `src/errors.ts` -- Engine-specific error types
- `src/patch.ts` -- Model patching logic
- `src/worker-protocol.ts` -- Worker message protocol.
  A request is sent when the one before it is answered, so each one waits for the page's event loop: what is wanted of every variable of a model is ONE message (`simGetResults`, whose buffer is transferred, and `modelGetIncomingLinksOf`), in which the worker asks libsimlin once for each.
- `src/diagram-document.ts` -- `DiagramDocument`: a project open on the CALLING thread for drawing and editing its diagrams, every call synchronous (scene, hit test, taps, drags, the edits a delete and a rename make, landing an edit).
  A second copy beside the worker's, which checks and runs the model: it lands an edit without compiling anything.
  It uses the thread's own engine instance, so the engine has to be loaded there first, by the module's own `loadEngine` (a bundler can give this package and its users two copies of the module that holds the instance); it is imported by its path and is not in the package's index, which would load the engine on every page's main thread
- `src/scene.ts` -- The types of what it draws (`docs/design/diagram-scene.md`)
- `src/backend-factory.ts` / `.browser.ts` / `.direct.ts` -- Platform-specific backend factories.
  `.browser.ts` spawns the Web Worker; `.direct.ts` returns a main-thread `DirectBackend` and is platform-neutral (Node, every package's test suite, and single-file browser bundles that cannot load a second worker file, such as the notebook widget)
- `src/internal/wasm-runtime.ts` -- The platform-neutral WASM singleton shared by every `@simlin/engine/internal/wasm` flavor: exports/memory state, `instantiate` (from bytes or a precompiled `WebAssembly.Module`), `adoptInstance` (for the bundler-instantiated artifact), single-flight `ensureInitializedWith`, `configureWasm` override, panic-message accessors.
  The flavors are thin source resolvers over it and MUST NOT grow their own copies of any of this: `wasm.node.ts` (default: read `core/libsimlin.wasm` from disk; also filesystem paths, file and http URLs), `wasm.browser.ts` (default: the bundler-instantiated `libsimlin-browser.wasm`; a caller-supplied source overrides it), `wasm.supplied.ts` (no default and no reference to any `.wasm` file -- `init()` without a source throws; a bundle that aliases the specifier to this flavor emits no wasm asset and performs no asset fetch, which is what the notebook widget needs).
  `WasmSource` accepts `string | URL | ArrayBuffer | Uint8Array | WebAssembly.Module`; a precompiled module skips `WebAssembly.compile`, so several independently loaded copies of the package on one page can share one compilation.
  The worker protocol carries a module in the message body (structured clone), bytes in the transfer list.
  Two standing rules for browser hosts: `configureWasm` throws once the engine is initialized in every flavor, and a source passed to `WorkerBackend.configureWasm(...)` / `init(source)` is delivered into the worker and honoured there -- a browser host that passes a source gets that source, not the bundled artifact
- `src/worker-trampoline.ts` -- Cross-origin embed support (issue #688): pure decision/construction functions plus an injectable spawn shell that boots the engine worker through a same-origin blob: trampoline when the resolved chunk URL is cross-origin (third-party pages hotlinking sd-component.js).
  The bundler-facing constraints (inline `new Worker(new URL(...))` pattern, classic-worker downgrade under UMD, `publicPath: 'auto'` deriving from `self.location` in classic worker chunks) are documented in the module header; `backend-factory.browser.ts` and `engine-worker.ts` are the two consumers
- `src/internal/` -- Internal modules (project, model, memory, error, import-export)
- `src/internal/generated.ts` -- Generated code for runs ("Generated code" below)
- `src/internal/wasmgen.ts` -- `simlin_model_compile_to_wasm` FFI wrapper + the pure `parseWasmLayout` / `readStridedSeries` / `decodeWasmError` decoders for the per-model wasm blob (re-exported via `@simlin/engine/internal`)
- `src/internal/canonicalize.ts` -- pure `canonicalizeIdent`, a faithful port of the Rust canonicalizer and the only one in TypeScript: `@simlin/core/canonicalize` re-exports it for the editor, and here it resolves caller names to wasm-layout slots.
  It imports nothing, so that core can load it without the engine; not re-exported from the `internal` barrel

## Contracts

- `JsonProjectOperation` is a union type: `SetSimSpecsOp | AddModelOp`.
  The `AddModelOp` (`type: 'addModel'`) creates a new empty model in the project.
  Type guards `isSetSimSpecs` and `isAddModel` are provided.
- The engine processes `projectOps` before model-level `ops` in a patch, so `AddModel` can be combined with `upsertModule` in a single patch to atomically create a model and reference it.

### Generated code

A long run has the values of its steps worked out by WebAssembly of its own equations, which nobody asks for and nobody sees: it gives the same numbers to the last bit, in a fraction of the time.
libsimlin decides whether a run is worth it and writes the bytes ([`generated.rs`](/src/libsimlin/src/generated.rs)); `internal/generated.ts` makes modules of them, since only JavaScript can, and puts the function of each in libsimlin's own function table.

- `DirectBackend` asks before each run (`generateFor`), in a worker and on a main thread alike.
  Nothing waits: a module is one function of some kilobytes, and Chrome refuses to compile one while a main thread waits only from 8 MB on.
- Where a module cannot be made, by the policy of a page or a limit of the browser, runs are interpreted, no other module is tried, and nothing is said.
- A project keeps the code of its model as it last ran, and an edit makes only what it changed anew: what V8 did to make the rest fast is not lost.
  What nothing uses any longer is taken out of the table after each run that made some and whenever a simulation or a project is disposed of (`takeBackGenerated`): V8 keeps the code of a function that is in a table.
- build.sh has the linker export the table and let it grow.

### Simulation engine selection (vm vs wasm)

- `SimEngine = 'vm' | 'wasm'` (exported from `backend.ts`).
  `Model.simulate(overrides, { engine })` and `Model.run(overrides, { engine })` accept it; `'vm'` (libsimlin's own run of the model) is the default.
  `'wasm'` runs the model as a self-contained per-model WebAssembly blob, intended for fast repeated re-runs (interactive scrubbing).
- The wasm path is currently exercised under Node (`DirectBackend`) and through the Web Worker (`WorkerBackend`).
  A generated blob is made from the engine's bytecode; tests hold it to libsimlin's own run.
- `EngineBackend.simNew(modelHandle, engine?)` takes the optional engine.
  `DirectBackend` demuxes every sim op on the entry's engine: a `'wasm'` handle has no native sim pointer (`ptr === 0`); it owns a `WebAssembly.Instance` plus decoded `WasmLayout`, drives the blob's exports directly (`run_to`/`reset`/`set_value`/`memory`), reads series strided from linear memory, and resolves caller names via `canonicalizeIdent`.
  `'vm'` (the default/absent case) calls libsimlin.
- Worker path: an optional `engine` field on the `simNew` worker message (`worker-protocol.ts` / `-server.ts` / `-backend.ts`) threads selection through; it is purely additive and defaults to vm when absent.
- Runtime errors on wasm: a wasm export cannot return a `Result`, so a blob that hits a simulation error abandons the failing step, records the error, and returns normally; `DirectBackend` polls `get_error()` after each run and throws.
  Only a conveyor can raise one, and no blob is made for a host of a model with a conveyor (it is refused with a sentence when the simulation is made), so none raises today.
  The decode half is unit-tested by the pure `decodeWasmError` tests.
- `Sim.getLinks` and `Run.links` on a wasm sim hand the rows its module saved to `simlin_analyze_links_from_wasm_results`, which makes the run again to ask for its links, so they are those of the same run on the engine.
  The wasm sim retains its model pointer (`simlin_model_ref`/`unref` paired with `simNew`/`dispose`) so the from-wasm analysis FFI has a valid handle.
  `Sim.getLoops` is the run's loops in the same way (`simlin_analyze_loops_from_wasm_results`).
  A `LoopList` says of how many loops it is a part (`total`, `complete`) and which steps were scored (`scoredEvery`); the loops of an array's elements are one, with each in its `elements`.
- A `Run` has its series as it is made, and works its loops and links out when `run.loops()` or `run.links()` is first called, from the simulation that it is of: on a large model they take longer than the run, and the editor makes a run after every edit and reads neither.
  One of `Model.run()` keeps its simulation for that, whose results are in wasm memory, until `run.dispose()` or, for who forgets it, until it is collected (`internal/dispose.ts`).
  One of `Sim.getRun()` asks the `Sim`, and refuses once that has gone on, since the loops would be of another run.
  A model that the wasm backend cannot lower is refused with the `WasmGenError` and never run on another engine instead.

## Tests

- `tests/api.test.ts` -- Public API tests
- `tests/integration.test.ts` -- Integration tests against the raw wasm exports, including the walk of `simlin_error_str` that holds `SimlinErrorCode` and `ErrorCode` to the codes libsimlin names
- `tests/worker-backend.test.ts`, `tests/worker-server.test.ts`, `tests/direct-backend.test.ts` -- Backend tests
- `tests/worker-round-trips.test.ts` -- What a run and the links of many variables cost in messages over a worker
- `tests/race.test.ts` -- Concurrency tests
- `tests/cleanup.test.ts` -- Resource cleanup tests
- `tests/diagram-document.test.ts` -- The synchronous document: every field of a press reaches the engine, a drag lands what it shows, a refusal changes nothing, nothing is kept
- `tests/wasmgen.test.ts` -- Unit tests for the pure layout decoders
- `tests/generated.test.ts` -- Runs by generated code held to the interpreter's, number for number (`both-ways.ts`): every operation on odd numbers, random models (`random-models.ts`) and some of `test/`; when code is made, kept, made anew and given back; and what happens where it cannot be made.
  `GATES=1` has it run every model under `test/`, 20,000 random ones, and the 20,000 that simlin-compiler's test `write_random_models` writes; the lane that tests the shipping build does.
- `tests/canonicalize.test.ts` -- `canonicalizeIdent` against the engine's own answers, for every variable of every model under `test/` and a list of unusual spellings
- `tests/wasm-browser.test.ts` -- The browser flavor's source resolution: no source adopts the bundler-instantiated artifact (stubbed via an `rstest.config.mts` alias on the `.wasm` import, `tests/stubs/browser-wasm-stub.ts`), while bytes / module / URL / provider / `configureWasm` instantiate the caller's source and never touch the bundle
- `tests/wasm-supplied.test.ts` -- The host-supplied flavor and the shared runtime core: every `WasmSource` shape (ArrayBuffer, offset `Uint8Array` view, precompiled module, URL via global `fetch`, provider function, `configureWasm` override), the loud no-source failure, single-flight and retry-after-failure semantics, `adoptInstance` memory selection
- `tests/worker-trampoline.test.ts` -- Unit tests for the cross-origin worker trampoline (origin decision, trampoline source, spawn interception with fake Worker/URL)
- `tests/wasm-backend.test.ts`, `tests/wasm-model.test.ts`, `tests/worker-wasm.test.ts` -- wasm-vs-VM parity through `DirectBackend`, the `Model`/`Sim` facade, and the Web Worker
- `tests/wasm-ltm.test.ts` -- `Run.links` and `Run.loops` of a run on wasm against the same on the engine, and in a worker.
  A model that the wasm backend cannot lower is refused and not run on another engine
- `tests/ltm-test-helpers.ts` -- shared helpers for the LTM tests (`linksByKey`, `expectScoresClose`); kept separate from the test files so the wasm and worker LTM suites compare links the same way

## Benchmarks

`tests/backend-bench.ts` (runner) + `tests/bench-stats.ts` (pure median/warmup harness, always unit-tested) measure node VM-vs-wasm eval time via `Model.simulate({ engine })`.
The runner is gated behind `RUN_BENCH` so it stays out of the default `pnpm test`.
See [docs/dev/benchmarks.md](/docs/dev/benchmarks.md#node-vm-vs-wasm-eval-benchmark).

`bench/clearn-alloc.mjs` is a standalone script (not a test) that compares two or more wasm bundles -- builds with different global allocators -- on the whole C-LEARN pipeline through this package's public API, per stage, with peak `memory.size`.
See [docs/dev/benchmarks.md](/docs/dev/benchmarks.md#node-allocator-benchmark-for-the-wasm-bundle).
