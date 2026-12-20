# simlin-cli

CLI tool for simulating and converting SD models.
Primarily used for testing and debugging.

For global development standards, see the root [CLAUDE.md](/CLAUDE.md).
For build/test/lint commands, see [docs/dev/commands.md](/docs/dev/commands.md).

## Key Files

- `src/main.rs` -- CLI entry point: clap derive-based argument parsing, model loading, simulation, format conversion.
  It simulates through the engine's `simulation` module, as every host does.
- `src/gen_stdlib.rs` -- Standard library generation utility (generates `stdlib.gen.rs` for simlin-base)

## CLI Subcommands

Uses [clap](https://docs.rs/clap) derive API.
Each subcommand declares exactly the arguments it accepts.

| Subcommand | Description | Key flags |
|---|---|---|
| `simulate` | Simulate a model, print TSV results | `--no-output`, `--ltm` |
| `convert` | Convert between XMILE, Vensim MDL, protobuf | `--to <FORMAT>`, `--model-only`, `--output` |
| `equations` | Print model equations as LaTeX | `--output` |
| `render` | Render a model's stored stock-and-flow view as an SVG document or as scene display-list JSON | `--to <svg\|scene>`, `--model`, `--output` |
| `debug` | Compare simulation with a reference run | `--reference FILE`, `--ltm` |
| `gen-stdlib` | Generate Rust stdlib code | `--stdlib-dir`, `--output` |
| `vdf-dump` | Pretty-print VDF file contents | positional `PATH` |

`--ltm` lists the run's loops on STDERR, the most important first, with the sign, the mean share and the variables of each and under it those of an array's elements, says how many there are where not all are listed, and then which led when (`loop_report`), with `not scored: passes a leak` for a loop that has no score.

`render` writes what `simlin_project_render_svg` / `simlin_project_render_scene` return, for the view the file holds: a model without a view is refused rather than laid out, so the output always describes the diagram on disk (the FFI entry points lay out a viewless model transiently).

Commands that read model files (`simulate`, `convert`, `equations`, `render`, `debug`) share `InputArgs` via `#[command(flatten)]`:
- Positional `PATH` (optional for `simulate`, reads stdin)
- `--format <xmile|vensim|protobuf|systems>` -- auto-detected from file extension when omitted (`.mdl` -> vensim, `.pb`/`.bin` -> protobuf, `.txt` -> systems, everything else -> xmile).
  Systems format output shows only non-infinite stocks in declaration order.

## Diagnostic reporting

Every diagnostic goes to **STDERR**, warnings included: STDOUT carries the TSV result table, and interleaving a diagnostic would corrupt a redirected or piped run (the same rule the MDL export warnings follow, #856).
The severity is not signalled by the stream but by the message itself -- `simlin_engine::errors` words each summary line from the diagnostic's own `DiagnosticSeverity`, so a conveyor whose transit time is no whole number of steps prints `warning in model 'main' ...` while a genuine equation error prints `error in model 'main' variable 'x': ...` and a bad `<units>` declaration prints `units error in model ...` (GH #919).
The word tracks severity, not the kind of diagnostic, so an advisory is always scannable as one.

A diagnostic that points at a span is printed WITH that span: `collect_formatted_errors` renders the offending equation and underlines `start..end` beneath it, so `1 +` prints its own text above `error in model 'main' variable 'bad': unrecognized_eof`.
This is not cosmetic -- a parse error's whole reason IS the text under its span (the raising site writes no sentence, see [simlin-engine's CLAUDE.md](/src/simlin-engine/CLAUDE.md)), so the snippet-free formatter leaves parse errors as the one class of failure the CLI cannot explain.

Severity also gates behavior, not just wording: `FormattedErrors::push` raises `has_model_errors`/`has_variable_errors` for `Error`-severity diagnostics only, and `simulation_error_is_redundant` suppresses the generic `NotSimulatable` build failure only when a real model error was already printed.
Before that gating, a model whose sole diagnostic was an advisory warning had its build failure silently swallowed -- the user saw "failed to create simulation" with no reason.

What a file says that the model does not run by (an integration method Simlin lacks) is told by every command that opens one, and what it holds besides that a project does not keep (comments, graphs) by `convert` alone, which writes a file without it: `convert` writes from the project whatever the formats, so XMILE to XMILE gives the file as Simlin writes one.

## External data resolution (Vensim `GET DIRECT *`)

A Vensim model opened from a **named path** resolves its `GET DIRECT *` (DATA, CONSTANTS, LOOKUPS, SUBSCRIPT) references against a `FilesystemDataProvider` rooted at the *model file's parent directory* (a bare filename roots at `.`), matching Vensim's relative-to-model resolution (`open_vensim_model` in `main.rs`).
A model read from **stdin** (a pipe or `< file`) gets the null provider and any external-data reference surfaces the engine's "no DataProvider configured" error -- the provider is keyed on the path *argument* (the user's intent), NOT on an `is_file()` check of the `stdin` device sentinel, which under a `< model.mdl` redirection resolves to a regular file and would wrongly root a provider at the device's parent directory.
