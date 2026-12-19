# Simlin Architecture

## Overview

Simlin is a system dynamics (SD) modeling tool for building and simulating stock-and-flow models, including models created in Vensim and Stella.
The engine is in Rust; the interactive editor is in TypeScript/React.

This is a monorepo without external users -- breaking changes are OK as long as tests pass.
The one exception: changes to protobuf files must follow standard best practices, as we have a DB with serialized protobuf instances.

## Component Descriptions

### `src/simlin-base` (Rust)
What every simlin crate is built on: the data model and the patches to it, identifiers, errors, dimensions, the equation lexer, parser and AST, the builtin functions, the standard library of module functions, and the results of a run.
- `builtins.rs` defines builtin functions (including `PREVIOUS`, `INIT`); stateful module functions (TREND, SMOOTH3) are model definitions in `stdlib/*.stmx`, generated into `stdlib.gen.rs`

### `src/simlin-compiler` (Rust)
A compiler that does its work in one batch, and the machine that runs what it makes: a project as plain data in, a compiled project or every finding out, and a run that can stop at any step and go on.
It checks the project's units too (`units/`), whether the project runs or not.
It depends on no other crate here; simlin-engine gives it models and runs what it makes.

### `src/simlin-diagram` (Rust)
A model's stock-and-flow diagram drawn: as SVG, as PNG and as the scene display list a host draws, with the exact geometry of each element.

### `src/simlin-formats` (Rust)
The files a model is kept in, read and written: Vensim MDL and VDF, XMILE, the systems format, JSON (native and SD-AI), and the protobuf a stored project is.
- Native Vensim MDL parser in `mdl/`; see [docs/design/mdl-parser.md](/docs/design/mdl-parser.md)

### `src/simlin-edit` (Rust)
Edits to a project: the patches a host or an agent lands, the plans of a person's gestures on a diagram, and a variable's equations as a host draws them.

### `src/simlin-engine` (Rust)
Core simulation engine.
Compiles, type-checks, and simulates SD models, and gives hosts what simlin-compiler says of their units; [src/simlin-engine/CLAUDE.md](/src/simlin-engine/CLAUDE.md) is the map of the crate and its standing invariants.
- `simulation/` is what every host compiles and runs a model with, and the one place that decides which engine does: simlin-compiler runs every model, except that the bytecode VM runs one with a conveyor or a queue.
  `simulation/loops.rs` names the feedback loops that simlin-compiler finds in a run, for every host
- Equation text becomes bytecode, and that a run, in six stages: parse (simlin-base's `parser`, `variable.rs`), module-function expansion (`builtins_visitor.rs`, `capture.rs`), AST lowering (`ast/`, `model.rs`), per-variable fragment compilation (`compiler/fragment.rs`, `compiler/`), assembly (`db/layout.rs`, `db/assemble.rs`, `compiler/symbolic.rs`) and execution (`vm.rs`, simlin-wasmgen).
  `queue_compile::compile_sim()` is the way in, over salsa tracked queries (`db.rs`, `db/`) keyed per variable so an edit recompiles the variables it touches
- Every compiler decision has one owner, and a second implementation of any of them is a defect: `parse_var` (the parse), `MacroRegistry::resolve_call` (routing a stdlib or macro call), `SnapshotArg::access` (what `PREVIOUS`/`INIT` addresses), `capture::synthetic_ident` (helper names), `classify_dependencies` and `DepRef` (dependencies), `ast::LoweringScope` (what the `Expr2` lowering knows), `BuiltinFn::signature()` (per-builtin facts), `dimensions::match_axes` (axis pairing), `lower_fragment` (per-variable lowering), `compiler/array_operand.rs` with `TempAllocator` (array temps), `FragmentMerger` and `segment_member_by_element` (assembly)
- Bytecode runs on a stack-based VM (`vm.rs`) with `PREVIOUS`/`INIT` intrinsic opcodes; both opcode enums are declared by tables (`symbolic_opcode_table!`, `opcode_table!`) from which the operand accessors derive
- The bytecode compiler's own Loops That Matter, which only tests run (`db/ltm/`, `db/ltm_ir.rs`, `db/analysis.rs`, `ltm_agg.rs`, `ltm_augment.rs`, `ltm_finding.rs`) compile their synthetic variables through the same fragment pipeline as user variables; see [docs/design/ltm--loops-that-matter.md](/docs/design/ltm--loops-that-matter.md)

### `src/simlin-wasmgen` (Rust)
An alternative WebAssembly code-generation backend: it lowers a compiled model to one self-contained wasm module (no host imports) for fast repeated re-simulation; the VM stays the correctness oracle (every emitted module is checked against it).
Surfaced through libsimlin `simlin_model_compile_to_wasm`.

### `src/simlin-layout` (Rust)
A model's stock-and-flow diagram laid out: whole, or kept in line with the model after an edit without moving what the edit did not touch.

### `src/simlin-save-check` (Rust)
Whether saving a project in a format keeps what its model means: the project is saved, the save read back, and the two compared, as definitions and as runs.

### `src/simlin-tools` (Rust)
The agent tool surface: a session per model that answers an agent's tool calls with JSON.
libsimlin depends on it under its `agent_tools` feature, which the browser bundle leaves out.

### `src/libsimlin` (Rust)
Flat "C" FFI wrapper around simlin-engine.
Used from TypeScript (WASM), Go (CGo), and C/C++ (`simlin.h`).
- **API design**: keep the FFI surface small and orthogonal.
  Prefer composable primitives over bulk endpoints.
  Each FFI function is individually thread-safe.

### `src/engine` (TypeScript)
TypeScript API for WASM libsimlin.
Promise-based; in browser, WASM runs in a Web Worker.

### `src/core` (TypeScript)
Shared data models and utilities.
Protobuf-based `datamodel.ts`, `canonicalize.ts` for variable name handling.

### `src/diagram` (TypeScript)
React components for model visualization and editing.
General-purpose SD model editor toolkit without Simlin app dependencies.
`Editor.tsx` handles user interaction; `drawing/` contains rendering components.

### `src/app` (TypeScript)
Full-featured SD application.
Browse, create, import models; login/logout.

### `src/notebook-widget` (TypeScript)
anywidget front-end module for pysimlin's `ModelWidget`: hosts `@simlin/diagram`'s `Editor` in a notebook cell as one self-contained ES module (`dist/widget.js`, shipped in the pysimlin wheel).
Runs the engine on the main thread from wasm bytes the kernel sends over the widget comm; syncs whole-project snapshots against a kernel-owned revision.

### `src/server` (TypeScript)
Express.js backend.
Firebase Auth (`authn.ts`), Firestore persistence (`models/db-firestore.ts`) in protobuf form.

### `src/simlin-mcp-core` (Rust)
Transport-agnostic core library of the Simlin MCP server.
Owns the `ProjectAccess` trait (the storage abstraction), the three tools (`read_model`, `edit_model`, `create_model`) as async free functions, the rmcp `ServerHandler` impl as `SimlinMcpServer<A: ProjectAccess>`, and the wire-format types (`ErrorOutput`, `LoopDominanceSummary`, `DominantPeriodOutput`).

### `src/simlin-mcp` (Rust)
Stdio MCP server for AI assistants.
Thin binary built on `simlin-mcp-core` plus a stateless `FileSystemAccess` impl that re-reads/writes the file on every call.
Distributed as `@simlin/mcp` on npm via per-platform optional dependencies.

### `src/simlin-cli` (Rust)
CLI for simulating and converting models, mostly for testing/debugging.

### `src/simlin-tests` (Rust)
The engine's integration tests, benchmarks and instruments, in a package nothing depends on.

### `src/pysimlin` (Python/Rust)
Python bindings for the simulation engine via CFFI.
Thread-safe wrapper classes for free-threaded Python (PEP 703).
Tooling: `ruff`, `mypy` strict, `pytest` + `hypothesis`, `uv`.

### `website` (TypeScript)
Rspress-based documentation and website package.

## Dependency Graph

The allowed dependency graph is enforced by `scripts/check-deps.py` reading from `scripts/dep-policy.json`.

### Rust

- `simlin-base` -> (none)
- `simlin-compiler` -> (none)
- `simlin-diagram` -> `simlin-base`
- `simlin-formats` -> `simlin-base`, `simlin-diagram`
- `simlin-edit` -> `simlin-base`, `simlin-diagram`, `simlin-formats`
- `simlin-engine` -> `simlin-base`, `simlin-compiler`
- `simlin-layout` -> `simlin-engine`, `simlin-edit`, `simlin-diagram`, `simlin-base`
- `simlin-wasmgen` -> `simlin-base`, `simlin-engine`
- `simlin-save-check` -> `simlin-engine`, `simlin-formats`, `simlin-base`
- `simlin-tools` -> `simlin-save-check`, `simlin-layout`, `simlin-engine`, `simlin-edit`, `simlin-formats`, `simlin-base`
- `simlin` (libsimlin) -> `simlin-tools` (optional), `simlin-save-check`, `simlin-layout`, `simlin-wasmgen`, `simlin-engine`, `simlin-edit`, `simlin-formats`, `simlin-diagram`, `simlin-base`
- `simlin-mcp-core` -> `simlin-layout`, `simlin-engine`, `simlin-edit`, `simlin-formats`, `simlin-base`
- `simlin-mcp` -> `simlin-mcp-core`
- `simlin-cli` -> `simlin-engine`, `simlin-formats`, `simlin-diagram`, `simlin-base`
- `simlin-tests` -> (none; its dependencies are dev-dependencies, which the policy leaves out)

### TypeScript

```
@simlin/engine (leaf)
  ^
  |
@simlin/core
  ^
  |
@simlin/diagram
  ^       ^         ^
  |       |         |
@simlin/app   @simlin/server   simlin-site   @simlin/notebook-widget
```

- `@simlin/engine` -> (none)
- `@simlin/core` -> `@simlin/engine`
- `@simlin/diagram` -> `@simlin/core`, `@simlin/engine`
- `@simlin/app` -> `@simlin/core`, `@simlin/diagram`, `@simlin/engine`
- `@simlin/server` -> `@simlin/core`, `@simlin/diagram`, `@simlin/engine`
- `@simlin/notebook-widget` -> `@simlin/diagram`, `@simlin/engine`
- `simlin-site` -> `@simlin/diagram` (embeds live model diagrams on the website)

## Test Models

The `test/` directory contains model files (XMILE, Vensim `.mdl`) with expected simulation outputs.
These integration tests ensure engine behavior matches known-good results from other SD software.

## Generated/Noise Paths

Treat these as generated output unless the task explicitly targets them:
- `src/*/lib/**`, `src/*/lib.browser/**`, `src/*/lib.module/**`
- `src/app/build/**`, `website/build/**`
- `node_modules/**`, `target/**`, `playwright-report/**`, `test-results/**`

## XMILE Specification

The XMILE interchange format spec is at `docs/reference/xmile-v1.0.html`.
It covers simulation concepts, array/subscript notation, XML structure, and equation syntax.
Consult it when adding engine functionality.
