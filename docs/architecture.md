# Simlin Architecture

## Overview

Simlin is a system dynamics (SD) modeling tool for building and simulating stock-and-flow models, including models created in Vensim and Stella.
The engine is in Rust; the interactive editor is in TypeScript/React.

This is a monorepo without external users -- breaking changes are OK as long as tests pass.
The one exception: changes to protobuf files must follow standard best practices, as we have a DB with serialized protobuf instances.

## Component Descriptions

### `src/simlin-base` (Rust)
What most simlin crates are built on: the data model and the patches to it, identifiers, errors, dimensions, equations as text (the lexer, the parser and the printers), the names of the builtin functions, the standard library of module functions, and the results of a run.
- Stateful functions that a file can hold as a module (TREND, SMOOTH3) are model definitions in `stdlib/*.stmx`, generated into `stdlib.gen.rs`

### `src/simlin-compiler` (Rust)
The engine: a compiler that does its work in one batch, and the machine that runs what it makes.
A project as plain data goes in, a compiled project or every finding comes out, and a run can stop at any step and go on.
It checks the project's units too (`units/`), whether the project runs or not, and finds the feedback loops of a run (`loops/`).
For a host that is WebAssembly it writes modules that do what the machine does at each step (`wasm/`), which libsimlin and `@simlin/engine` have long runs use.
It depends on no other crate here.

### `src/simlin-diagram` (Rust)
A model's stock-and-flow diagram drawn: as SVG, as PNG and as the scene display list a host draws, with the exact geometry of each element.

### `src/simlin-formats` (Rust)
The files a model is kept in, read and written: Vensim MDL and VDF, XMILE, the systems format, JSON (native and SD-AI), and the protobuf a stored project is.
- Native Vensim MDL parser in `mdl/`; see [docs/design/mdl-parser.md](/docs/design/mdl-parser.md)

### `src/simlin-edit` (Rust)
Edits to a project: the patches a host or an agent lands, the plans of a person's gestures on a diagram, and a variable's equations as a host draws them.

### `src/simlin-engine` (Rust)
simlin-compiler for the data model of simlin-base: gives it projects as it reads them, and gives hosts what it finds as the errors, runs, loops and links that they show.
[src/simlin-engine/CLAUDE.md](/src/simlin-engine/CLAUDE.md) is the map of the crate.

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
`Editor.tsx` is the editor around a diagram; `scene-canvas/` paints the diagram from the engine's scene and turns what a hand does on it into the engine's edits.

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
- `simlin-save-check` -> `simlin-engine`, `simlin-formats`, `simlin-base`
- `simlin-tools` -> `simlin-save-check`, `simlin-layout`, `simlin-engine`, `simlin-edit`, `simlin-formats`, `simlin-base`
- `simlin` (libsimlin) -> `simlin-tools` (optional), `simlin-save-check`, `simlin-layout`, `simlin-engine`, `simlin-edit`, `simlin-formats`, `simlin-diagram`, `simlin-base`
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
