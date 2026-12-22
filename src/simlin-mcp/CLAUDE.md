# simlin-mcp

MCP (Model Context Protocol) server: the agent tools of `simlin-tools` over models in files, on stdin and stdout.

## Architecture

What a tool does with a model is `simlin-tools`'s, and is described and tested there.
This crate owns the files: it opens the one a call names, keeps the agent's session on it, and writes what an edit makes of it.

- `src/main.rs` -- the binary: gives the server its instructions and the four skill resources, embedded at build time, and serves on stdio.
- `src/server.rs` -- `SimlinMcpServer`, the rmcp `ServerHandler`: lists the tools and resources, and answers a call on a blocking thread, so the server hears a cancel while a run goes on.
- `src/tools.rs` -- `TOOLS`, what a client is told of each tool: the catalog's entries with `projectPath` and `modelName` added to each input, and `create_model`.
  Output schemas are not published: a client that checks an answer against one would fail every refusal, which has another shape.
- `src/models.rs` -- `Models::call`, what a call does with its file.
- `src/files.rs` -- the four formats: which one a file is in, reading, writing and making one.
- `src/create_model.rs` -- the input of `create_model` and the empty project it makes.
- `src/relationships.rs` -- the `relationships` of an SD-AI file, from the model's links and their polarities.
- `src/instructions.md` -- what every client is told when it connects.
  A test holds it to the tools there are, and another simulates every function of its table.
- `src/skills/` -- four guides served as resources, for `pysimlin` (basics, scenarios, loop dominance) and for Vensim's equation syntax.
- `build.rs` -- substitutes `{PYSIMLIN_VERSION}` from `pysimlin.version` into `instructions.md` and `pysimlin-basics.md`, writing them to `OUT_DIR`.

### Invariants

- **The file is the model.**
  Each call reads the file, and parses it again when its bytes differ from what was parsed last or the server wrote it since.
  So an agent works on what a new server would find in the file, whatever its format could not hold.
  The revision that a session is given counts how often the file was parsed.
- **A file has one session per model**, by its canonical path and the model's own name, however a call names them.
  Calls of one file wait for each other.
- **An edit is in the file before it is answered, or not made.**
  `files::save` refuses to write over contents that nobody read, and replaces the file atomically.
  When it fails, the answer says so and asks for a `read_model`, since the session holds the edit as read.
- **A lossy file is told of twice**: `fileWarnings` says what the file has that the model does not keep on each `read_model` before an edit, and on the edit that drops it, with what the format could not hold.
  Of an SD-AI file, the second is what `simlin-save-check` finds.
- **A path's extension names the format**, and JSON is told apart by its keys (`models`, or `variables` for SD-AI).
- **Every variable has a uid once its file is opened** (`ensure_variable_uids`), since a loop's name is kept by the uids of its variables.

## npm Distribution

Published to npm as `@simlin/mcp` with platform-specific binary packages following the Node optional-dependency pattern (same approach as esbuild, turbo, etc.).

- **Wrapper package**: `@simlin/mcp` -- entry point `bin/simlin-mcp.js` resolves the correct platform binary at runtime
- **Platform packages**: `@simlin/mcp-{darwin-arm64,linux-arm64,linux-x64,win32-x64}` -- each contains a single native binary in `bin/`
- **Version source of truth**: `Cargo.toml` -- `build-npm-packages.sh` reads it; CI validates tag matches
- **Release trigger**: push a `mcp-v*` tag; the `mcp-release.yml` workflow builds, publishes platform packages, then publishes the wrapper

### Supported Platforms

| npm package | Rust target | Build method |
|---|---|---|
| `@simlin/mcp-linux-x64` | `x86_64-unknown-linux-musl` | cargo-zigbuild |
| `@simlin/mcp-linux-arm64` | `aarch64-unknown-linux-musl` | cargo-zigbuild |
| `@simlin/mcp-win32-x64` | `x86_64-pc-windows-gnu` | cargo-zigbuild |
| `@simlin/mcp-darwin-arm64` | `aarch64-apple-darwin` | native (macOS runner) |

### Scripts

- `build-npm-packages.sh` -- generates platform `package.json` files in `npm/@simlin/mcp-*`
- `scripts/cross-build.sh` -- local cross-compilation via Docker + cargo-zigbuild (outputs to dist/)
- `Dockerfile.cross` -- toolchain image for cross-build.sh
- `scripts/release-mcp.sh <version>` (repo root) -- bumps Cargo.toml + npm package versions, runs tests, commits, and creates `mcp-v<version>` tag.
  Does not push
- `scripts/release-pysimlin.sh <version>` (repo root) -- updates `pysimlin.version`, commits, and creates `pysimlin-v<version>` tag.
  Does not push

## Version Management

The pysimlin version referenced in MCP instructions and skill resources is managed through build-time template substitution rather than hardcoded strings:

1. `pysimlin.version` contains the current version (e.g. `0.6.3`)
2. `build.rs` reads this file and substitutes `{PYSIMLIN_VERSION}` in `instructions.md` and `src/skills/pysimlin-basics.md`, writing processed output to `OUT_DIR`
3. `main.rs` includes the processed files from `OUT_DIR` via `include_str!`
4. Tests validate that the version in `pysimlin.version` matches the latest `pysimlin-v*` git tag and that substitution produced correct output

To update the pysimlin version reference: run `scripts/release-pysimlin.sh <version>`.

## Build / Test

```sh
cargo test -p simlin-mcp
cargo build -p simlin-mcp
```

- `src/files_tests.rs` -- each format read and written, and what is refused.
- `tests/integration/tools.rs` -- every tool through an rmcp client over a stream in memory: what becomes of the file, and of the agent's work between calls.
- `tests/integration/server.rs` -- what the server says of itself, and its resources.
- `tests/integration/stdio_smoke.rs` -- the built binary, over real stdio.
- `tests/integration/build_npm_packages.rs`, `tests/integration/mcp_release_workflow.rs` -- CI/release validators (independent of the runtime).

## Dependencies

`simlin-tools` for the tools, `simlin-formats` for the files, `simlin-engine` for the links of an SD-AI file, `simlin-save-check` for what one cannot hold, and `rmcp` for the protocol.
It does NOT depend on `libsimlin` (the C FFI crate).
