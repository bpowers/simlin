// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// mimalloc is this binary's global allocator on native builds: it opens a
// large Vensim file and finds loops in a fifth less time than the system's
// (docs/dev/benchmarks.md). Installed directly here rather than
// via libsimlin so the CLI links no cdylib/staticlib crate -- libsimlin's
// fixed-name (unhashed) rlib otherwise relinked this binary on every
// `cargo build` <-> `cargo build -p simlin-cli` switch. wasm is never a target
// for this binary; the cfg mirrors libsimlin's own allocator guard.
#[cfg(not(target_arch = "wasm32"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::result::Result as StdResult;

use clap::{Args, Parser, Subcommand, ValueEnum};

use simlin_base::ast::equation_to_latex;
use simlin_base::common::ErrorKind;
use simlin_base::datamodel::{Equation, Project as DatamodelProject};
use simlin_base::{Error, ErrorCode, Result, Results, datamodel};
use simlin_engine::errors::{
    FormattedError, FormattedErrorKind, FormattedErrors, collect_formatted_errors,
    format_simulation_error,
};
use simlin_engine::loops::{LoopAnalysis, LoopPolarity, LoopSummary};
use simlin_engine::{Compilation, loop_advice};
use simlin_formats::buffa::Message;
use simlin_formats::data_provider::FilesystemDataProvider;
use simlin_formats::io::atomic_write;
#[cfg(test)]
use simlin_formats::open_xmile;
use simlin_formats::{
    ImportWarning, load_csv, load_dat, open_vensim_with_data_and_warnings,
    open_vensim_with_warnings, open_xmile_with_warnings, to_mdl_with_warnings, to_xmile,
};
use simlin_formats::{project_io, serde};

mod gen_stdlib;
mod vdf_dump;

const EXIT_FAILURE: i32 = 1;

#[macro_export]
macro_rules! die(
    ($($arg:tt)*) => { {
        use std;
        eprintln!($($arg)*);
        std::process::exit(EXIT_FAILURE)
    } }
);

#[derive(Debug, Parser)]
#[command(name = "simlin", version, about = "Simulate system dynamics models")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Simulate a model and print results as TSV
    Simulate {
        #[command(flatten)]
        input: InputArgs,

        /// Suppress output (useful for benchmarking)
        #[arg(long)]
        no_output: bool,

        /// Enable Loops That Matter analysis
        #[arg(long)]
        ltm: bool,
    },

    /// Convert a model between formats
    Convert {
        #[command(flatten)]
        input: InputArgs,

        /// Output format (defaults to protobuf)
        #[arg(long, value_enum, default_value_t = OutputFormat::Protobuf)]
        to: OutputFormat,

        /// Output only the model, not the full project (protobuf only)
        #[arg(long)]
        model_only: bool,

        /// Output file path (defaults to stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },

    /// Print model equations as LaTeX
    Equations {
        #[command(flatten)]
        input: InputArgs,

        /// Output file path (defaults to stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },

    /// Render a model's stored stock-and-flow view
    Render {
        #[command(flatten)]
        input: InputArgs,

        /// Output format (defaults to SVG)
        #[arg(long, value_enum, default_value_t = RenderFormat::Svg)]
        to: RenderFormat,

        /// Name of the model whose view is rendered
        #[arg(long, default_value = "main")]
        model: String,

        /// Output file path (defaults to stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },

    /// Compare simulation output with a reference run
    Debug {
        #[command(flatten)]
        input: InputArgs,

        /// Reference TSV or DAT file for comparison
        #[arg(long)]
        reference: PathBuf,

        /// Enable Loops That Matter analysis
        #[arg(long)]
        ltm: bool,
    },

    /// Generate Rust code for stdlib models
    GenStdlib {
        /// Directory containing stdlib .stmx files
        #[arg(long, default_value = "stdlib")]
        stdlib_dir: PathBuf,

        /// Output file path
        #[arg(long, short, default_value = "src/simlin-base/src/stdlib.gen.rs")]
        output: PathBuf,
    },

    /// Pretty-print VDF file structure and contents
    VdfDump {
        /// VDF file path
        path: PathBuf,
    },
}

/// Shared arguments for commands that read a model file.
#[derive(Clone, Debug, Args)]
struct InputArgs {
    /// Model file path (reads stdin if omitted)
    path: Option<PathBuf>,

    /// Input format (auto-detected from file extension when omitted:
    /// .mdl -> vensim, .pb/.bin -> protobuf, .txt -> systems, everything else -> xmile)
    #[arg(long, value_enum)]
    format: Option<InputFormat>,
}

#[derive(Clone, Debug, ValueEnum)]
enum InputFormat {
    Xmile,
    Vensim,
    Protobuf,
    Systems,
}

#[derive(Clone, Debug, ValueEnum)]
enum OutputFormat {
    Protobuf,
    Xmile,
    Mdl,
}

#[derive(Clone, Debug, ValueEnum)]
enum RenderFormat {
    /// The standalone SVG document `simlin_project_render_svg` produces
    Svg,
    /// The scene display list `simlin_project_render_scene` produces, as JSON
    Scene,
}

/// The bytes `render` writes for a model's stored view.
///
/// Renders the view the project carries; a model without one is refused by
/// the renderer rather than laid out here, so the output always describes
/// the diagram the file on disk holds.
///
/// pattern: Functional Core
fn render_diagram(
    project: &DatamodelProject,
    model_name: &str,
    format: &RenderFormat,
) -> StdResult<Vec<u8>, String> {
    match format {
        RenderFormat::Svg => {
            simlin_diagram::render_svg(project, model_name).map(String::into_bytes)
        }
        RenderFormat::Scene => simlin_diagram::build_scene(project, model_name)
            .and_then(|scene| scene.to_json())
            .map(String::into_bytes),
    }
}

/// Infer input format from file extension, falling back to XMILE.
fn resolve_input_format(input: &InputArgs) -> InputFormat {
    if let Some(fmt) = &input.format {
        return fmt.clone();
    }
    match input
        .path
        .as_ref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
    {
        Some("mdl") => InputFormat::Vensim,
        Some("pb" | "bin") => InputFormat::Protobuf,
        Some("txt") => InputFormat::Systems,
        _ => InputFormat::Xmile,
    }
}

/// Visible stock metadata for systems format: (original_name, canonical_ident)
/// pairs in declaration order.
type VisibleStocks = Vec<(String, String)>;

/// The model file's bytes, or the refusal `open_model` dies with: the path
/// and the OS's reason. Stdin is read as `/dev/stdin`.
fn read_model_file(file_path: &str) -> StdResult<Vec<u8>, String> {
    std::fs::read(file_path).map_err(|err| format!("model '{file_path}': {err}"))
}

/// A text format's file as UTF-8, refused with the path when it is not.
fn model_text(file_path: &str, bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|err| die!("model '{}': {}", file_path, err))
}

/// Load a model file, dispatching on format. Exits on error.
/// For systems format, also returns the visible stocks list (declaration
/// order, original names) for filtered output.
fn open_model(input: &InputArgs) -> (DatamodelProject, Option<VisibleStocks>) {
    let format = resolve_input_format(input);
    let file_path = input
        .path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/dev/stdin".to_string());
    let bytes = read_model_file(&file_path).unwrap_or_else(|reason| die!("{}", reason));

    let (result, visible) = match format {
        InputFormat::Vensim => {
            let contents = model_text(&file_path, bytes);
            // `input.path` is the user's intent: `Some` for a named model file
            // (anchors the external-data root), `None` for stdin (pipe or
            // `< file`) where no data root can be inferred.
            (open_vensim_model(input.path.as_deref(), &contents), None)
        }
        InputFormat::Protobuf => (open_binary(&mut BufReader::new(bytes.as_slice())), None),
        InputFormat::Xmile => (
            saying_what_is_lost(open_xmile_with_warnings(&mut BufReader::new(
                bytes.as_slice(),
            ))),
            None,
        ),
        InputFormat::Systems => {
            let contents = model_text(&file_path, bytes);
            let systems_model = simlin_formats::systems::parse(&contents)
                .unwrap_or_else(|e| die!("model '{}' parse error: {}", &file_path, e));
            let visible = simlin_formats::systems::translate::visible_stocks(&systems_model);
            let project = simlin_formats::systems::translate::translate(
                &systems_model,
                simlin_formats::systems::translate::DEFAULT_ROUNDS,
            );
            (project, Some(visible))
        }
    };

    match result {
        Ok(project) => (project, visible),
        Err(err) => die!("model '{}' error: {}", &file_path, err),
    }
}

/// The project a file opened as, once what it does not keep of the file is
/// said on STDERR, where it is not part of any output.
fn saying_what_is_lost(
    opened: Result<(DatamodelProject, Vec<ImportWarning>)>,
) -> Result<DatamodelProject> {
    opened.map(|(project, warnings)| {
        if let Some(summary) = ImportWarning::summary(&warnings) {
            eprintln!("warning: {summary}");
        }
        project
    })
}

/// Parse a Vensim MDL model, resolving any `GET DIRECT *` external-data
/// references against the filesystem.
///
/// `path` carries the user's intent, not filesystem metadata:
///
/// - `Some(model_path)` -- the user named a model file on the command line.
///   Its parent directory roots a [`FilesystemDataProvider`], so a relative
///   reference like `GET DIRECT CONSTANTS('data/a.csv', ...)` resolves to a
///   sibling of the model file (matching Vensim's relative-to-model
///   resolution). A bare filename resolves companions against the CWD.
/// - `None` -- the model was read from stdin (whether a pipe or a `< file`
///   redirection). There is no model path to anchor a data root, so no
///   provider is built and any external-data reference remains unresolved;
///   the engine reports a clear "no DataProvider configured" error.
///
/// Keying on the path argument rather than `is_file()` of stdin's
/// `/dev/stdin` sentinel matters: under `simlin simulate < model.mdl`,
/// `/dev/stdin` resolves to a regular file, so an `is_file()` check would
/// wrongly build a provider rooted at `/dev`.
fn open_vensim_model(path: Option<&Path>, contents: &str) -> Result<datamodel::Project> {
    match path {
        Some(model_path) => {
            // A bare filename (e.g. `model.mdl`) has an empty parent; its data
            // companions live in the current directory, so use "." there.
            let base_dir = match model_path.parent() {
                Some(p) if !p.as_os_str().is_empty() => p,
                _ => Path::new("."),
            };
            let provider = FilesystemDataProvider::new(base_dir);
            saying_what_is_lost(open_vensim_with_data_and_warnings(
                contents,
                Some(&provider),
            ))
        }
        // stdin (pipe or `< file`): no model path to anchor a data root.
        None => saying_what_is_lost(open_vensim_with_warnings(contents)),
    }
}

fn open_binary(reader: &mut dyn BufRead) -> Result<datamodel::Project> {
    // The whole input: a protobuf is binary, and any field holding a zero byte
    // (a `double` like `dt = 1.0`) would end a delimiter-bounded read early.
    let mut contents_buf: Vec<u8> = vec![];
    reader.read_to_end(&mut contents_buf).map_err(|err| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::VensimConversion,
            Some(format!("reading protobuf input: {err}")),
        )
    })?;

    let stored = project_io::Project::decode_from_slice(&contents_buf).map_err(|err| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::VensimConversion,
            Some(format!("{err}")),
        )
    })?;
    serde::deserialize(stored)
}

/// Print TSV output filtered to only the visible stocks, in declaration
/// order with original (non-canonicalized) names. Matches the Python
/// `systems` package behavior.
fn print_filtered_tsv(results: &Results, visible: &VisibleStocks) {
    // Map canonical ident -> offset in the results data
    let ident_to_offset: std::collections::HashMap<&str, usize> = results
        .offsets
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();

    // Time is always at offset 0 in the engine's results layout. No visible
    // stock shares its header: the systems reader refuses a stock named for
    // one of the run's clock names.
    let mut columns: Vec<(&str, usize)> = vec![("time", 0)];
    for (original_name, canonical_ident) in visible {
        if let Some(&offset) = ident_to_offset.get(canonical_ident.as_str()) {
            columns.push((original_name.as_str(), offset));
        }
    }

    // Header
    for (col_idx, (name, _)) in columns.iter().enumerate() {
        if col_idx > 0 {
            print!("\t");
        }
        print!("{name}");
    }
    println!();

    // Data rows
    for row in results.iter() {
        if row[0] > results.specs.stop {
            break;
        }
        for (col_idx, (_, offset)) in columns.iter().enumerate() {
            if col_idx > 0 {
                print!("\t");
            }
            print!("{}", row[*offset]);
        }
        println!();
    }
}

/// Print TSV comparison output filtered to only the visible stocks.
/// Each timestep produces two rows: "reference" and "simlin", showing
/// the reference and simulation values side by side for visible stocks only.
fn print_filtered_tsv_comparison(results: &Results, reference: &Results, visible: &VisibleStocks) {
    use simlin_base::common::{Canonical, Ident};

    // Build columns: (display_name, sim_offset, ref_offset) triples.
    // Time is always at offset 0 in the engine's results layout, and no
    // visible stock shares its header (see `print_filtered_tsv`).
    struct Col<'a> {
        name: &'a str,
        sim_off: usize,
        ref_off: Option<usize>,
    }
    let time_ident = Ident::<Canonical>::from_str_unchecked("time");
    let mut columns: Vec<Col> = vec![Col {
        name: "time",
        sim_off: 0,
        ref_off: reference.offsets.get(&time_ident).copied(),
    }];
    for (original_name, canonical_ident) in visible {
        let ident = Ident::<Canonical>::from_str_unchecked(canonical_ident);
        if let Some(&sim_off) = results.offsets.get(&ident) {
            let ref_off = reference.offsets.get(&ident).copied();
            columns.push(Col {
                name: original_name.as_str(),
                sim_off,
                ref_off,
            });
        }
    }

    // Header
    print!("series\t");
    for (i, col) in columns.iter().enumerate() {
        if i > 0 {
            print!("\t");
        }
        print!("{}", col.name);
    }
    println!();

    // Data rows
    for (row, ref_row) in results.iter().zip(reference.iter()) {
        if row[0] > results.specs.stop {
            break;
        }
        print!("reference\t");
        for (i, col) in columns.iter().enumerate() {
            if i > 0 {
                print!("\t");
            }
            if let Some(off) = col.ref_off {
                print!("{}", ref_row[off]);
            }
        }
        println!();
        print!("simlin\t");
        for (i, col) in columns.iter().enumerate() {
            if i > 0 {
                print!("\t");
            }
            print!("{}", row[col.sim_off]);
        }
        println!();
    }
}

/// Print one diagnostic to STDERR.
///
/// Everything goes to STDERR, warnings included: STDOUT carries the TSV result
/// table, and a diagnostic interleaved with it would corrupt a redirected or
/// piped run (the same reason the MDL export warnings go to STDERR, #856).
/// `message` already opens with the diagnostic's own severity word, so a
/// warning reads as a warning and `grep '^error'` finds only real errors
/// (GH #919); `error.severity` is here for callers that need to route further.
fn print_formatted_error(error: &FormattedError) {
    if matches!(
        error.kind,
        FormattedErrorKind::Variable | FormattedErrorKind::Units
    ) {
        eprintln!();
    }
    if let Some(message) = &error.message {
        eprintln!("{message}");
    }
}

fn report_formatted_errors(formatted: &FormattedErrors) {
    for error in &formatted.errors {
        print_formatted_error(error);
    }
}

/// Everything there is to say of a project, in a terminal's words; with what there is
/// to say of its loops, for a run `with_loops`.
///
/// The datamodel is what makes a diagnostic legible in a terminal:
/// `collect_formatted_errors` renders the offending equation with the span
/// underlined.
///
/// `FormattedErrors::push` owns the severity rule, so an advisory `Warning`
/// (a unit mismatch) is reported to the user but never raises
/// `has_model_errors` / `has_variable_errors`.
fn formatted_diagnostics(
    compilation: &Compilation,
    project: &DatamodelProject,
    with_loops: bool,
) -> FormattedErrors {
    let mut all = compilation.diagnostics(project).to_vec();
    if with_loops {
        all.extend(loop_advice(project));
    }
    collect_formatted_errors(&all, project)
}

/// What a run came to: its rows, its loops if they were asked for, and why it
/// stopped if it did not come to its end.
struct Ran {
    results: Results,
    loops: Option<LoopAnalysis>,
    stopped: Option<Error>,
}

/// Runs a model, and works out the loops of the run if they are asked for.
fn run_simulation(compilation: &Compilation, with_loops: bool) -> Result<Ran> {
    let simulation = compilation.simulation()?;
    let mut run = simulation.run()?;
    let stopped = match run.run_to_end() {
        Ok(()) => None,
        Err(err) if err.code == ErrorCode::RunStopped => Some(err),
        Err(err) => return Err(err),
    };
    let loops = with_loops.then(|| run.loops(&simulation)).transpose()?;
    Ok(Ran {
        results: run.into_results(),
        loops,
        stopped,
    })
}

/// Tells of a run that stopped, after the rows up to there.
fn report_stop(stopped: Option<Error>) {
    if let Some(err) = stopped {
        print_formatted_error(&format_simulation_error("main", &err));
        std::process::exit(EXIT_FAILURE);
    }
}

/// Whether why there is no run is already explained by the diagnostics printed
/// before it.
///
/// `NotSimulatable` is the generic "this model has model-level errors" signal,
/// so it adds nothing once those errors have been printed. It is redundant only
/// when a real *error* was printed: `has_model_errors` counts `Error`-severity
/// diagnostics only, so a model whose sole diagnostic is an advisory warning
/// still reports why its simulation could not be built (GH #919).
///
/// pattern: Functional Core -- pure, so the suppression rule is directly testable.
fn simulation_error_is_redundant(err: &Error, formatted: &FormattedErrors) -> bool {
    err.code == ErrorCode::NotSimulatable && formatted.has_model_errors
}

fn handle_simulation_error(err: &Error, formatted: &FormattedErrors) {
    if simulation_error_is_redundant(err, formatted) {
        return;
    }
    let formatted_error = format_simulation_error("main", err);
    print_formatted_error(&formatted_error);
}

/// The loops of a run for a person to read: a line for each, with its share of
/// what the loops it competes with did, and then which led and when.
fn loop_report(analysis: &LoopAnalysis) -> Vec<String> {
    let list = analysis.list();
    let mut lines = vec![match (list.loops.len(), list.total) {
        (0, Some(0)) => "# The model has no feedback loops.".to_string(),
        (0, _) => "# No feedback loop is known.".to_string(),
        (1, Some(1)) => "# 1 feedback loop:".to_string(),
        (n, Some(total)) if n == total => format!("# {n} feedback loops:"),
        (n, Some(total)) => format!("# {n} of {total} feedback loops, those that did the most:"),
        (n, None) => format!("# {n} feedback loops, of more than are known:"),
    }];
    lines.extend(analysis.note().map(|note| format!("# {note}")));
    if analysis.every > 1 {
        lines.push(format!(
            "# Scored at one of every {} of the {} saved times.",
            analysis.every,
            analysis.time.len()
        ));
    }
    let what_it_did = |l: &LoopSummary| {
        let polarity = match l.polarity {
            LoopPolarity::Reinforcing => "reinforcing",
            LoopPolarity::MostlyReinforcing => "mostly reinforcing",
            LoopPolarity::Balancing => "balancing",
            LoopPolarity::MostlyBalancing => "mostly balancing",
            LoopPolarity::Undetermined => "undetermined",
        };
        if let Some(why) = &l.not_scored {
            format!("({polarity}, not scored: {why})")
        } else if analysis.has_scores() {
            format!("({polarity}, {:.1}%)", l.mean * 100.0)
        } else {
            format!("({polarity})")
        }
    };
    for l in &list.loops {
        let name = l.name.iter().map(|name| format!(" \"{name}\""));
        lines.push(format!(
            "{}{} := {} {}",
            l.id,
            name.collect::<String>(),
            l.variables().join(" -> "),
            what_it_did(l)
        ));
        let elements = l.elements.iter();
        lines.extend(elements.map(|e| format!("  {} {}", e.id, what_it_did(e))));
    }
    for (p, partition) in list.partitions.iter().enumerate() {
        let led = list
            .periods
            .iter()
            .filter(|period| period.partition == Some(p));
        let led: Vec<String> = led
            .map(|period| {
                let differ = period.elements_differ.iter();
                format!(
                    "{} to {}: {}{}",
                    period.start,
                    period.end,
                    period.dominant_loops.join(", "),
                    differ
                        .map(|which| format!(" (the elements differ: {which})"))
                        .collect::<String>()
                )
            })
            .collect();
        if !led.is_empty() {
            lines.push(format!("# Led in {}:", partition.stocks.join(", ")));
            lines.extend(led);
        }
    }
    lines
}

fn simulate(project: &DatamodelProject, with_loops: bool) -> Ran {
    let compilation = Compilation::new(project, "main");
    let formatted = formatted_diagnostics(&compilation, project, with_loops);
    report_formatted_errors(&formatted);
    match run_simulation(&compilation, with_loops) {
        Ok(ran) => {
            for line in ran.loops.iter().flat_map(loop_report) {
                eprintln!("{line}");
            }
            ran
        }
        Err(err) => {
            handle_simulation_error(&err, &formatted);
            die!("failed to create simulation");
        }
    }
}

fn write_output_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            // Require write access to the existing file before replacing it.
            // Resolve symlinks so the replacement leaves the link in place.
            let target = fs::canonicalize(path)?;
            File::options().write(true).open(&target)?;
            return atomic_write(&target, bytes);
        }
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        Err(_) if !fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) => {
            return atomic_write(path, bytes);
        }
        _ => {}
    }

    // Write directly to special files and follow dangling symlinks as before.
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.flush()
}

fn write_output(output: Option<&Path>, bytes: &[u8]) {
    let result = match output.filter(|path| *path != Path::new("/dev/stdout")) {
        Some(path) => write_output_file(path, bytes),
        None => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(bytes).and_then(|()| stdout.flush())
        }
    };
    if let Err(err) = result {
        match output {
            Some(path) => die!("error writing to '{}': {err}", path.display()),
            None => die!("error writing to stdout: {err}"),
        }
    }
}

/// A run's numbers in a file of Vensim's, Stella's or another's to compare with, or why
/// they cannot be read.
fn read_reference(path: &Path) -> std::result::Result<Results, String> {
    let name = path.to_string_lossy();
    let read = if name.ends_with(".dat") {
        load_dat(&name)
    } else if name.ends_with(".csv") {
        load_csv(&name, b',')
    } else {
        load_csv(&name, b'\t')
    };
    read.map_err(|err| format!("cannot read the reference '{name}': {err}"))
}

/// The equations of every model as LaTeX.
fn latex_of(project: &DatamodelProject) -> String {
    let mut out = String::new();

    for model in &project.models {
        let model_name = &model.name;
        // Skip stdlib models (implicitly added for module expansion)
        if model_name.starts_with(datamodel::STDLIB_PREFIX) {
            continue;
        }

        out.push_str(&format!("% {model_name}\n"));
        out.push_str("\\begin{align*}\n");

        let mut vars: Vec<(String, &datamodel::Variable)> = model
            .variables
            .iter()
            .map(|v| (simlin_base::canonicalize(v.get_ident()).into_owned(), v))
            .collect();
        vars.sort_by(|a, b| a.0.cmp(&b.0));

        let var_count = vars.len();
        for (i, (var_name, var)) in vars.into_iter().enumerate() {
            let stock = match var {
                datamodel::Variable::Stock(stock) => Some(stock),
                _ => None,
            };
            let is_stock = stock.is_some();
            let subscript = if is_stock { "(t_0)" } else { "" };
            let display_name = str::replace(var_name.as_str(), "_", "\\_");
            let continuation = if !is_stock && i == var_count - 1 {
                ""
            } else {
                " \\\\"
            };
            let eqn = match var.get_equation() {
                Some(Equation::Scalar(text) | Equation::ApplyToAll(_, text)) => {
                    equation_to_latex(text, false)
                }
                Some(Equation::Arrayed(..)) => Some("TODO(array)".to_owned()),
                None => None,
            };
            let eqn = eqn.unwrap_or_else(|| "\\varnothing".to_owned());
            out.push_str(&format!(
                "\\mathrm{{{display_name}}}{subscript} & = {eqn}{continuation}\n"
            ));

            if let Some(stock) = stock {
                let inflows = datamodel::distinct_stock_flows(&stock.inflows).flows;
                let outflows = datamodel::distinct_stock_flows(&stock.outflows).flows;
                let continuation = if i == var_count - 1 { "" } else { " \\\\" };
                let use_parens = inflows.len() + outflows.len() > 1;
                let mut flow_eqn = inflows
                    .iter()
                    .map(|inflow| {
                        format!("\\mathrm{{{}}}", str::replace(inflow.as_str(), "_", "\\_"))
                    })
                    .collect::<Vec<_>>()
                    .join(" + ");
                if !outflows.is_empty() {
                    flow_eqn = format!(
                        "{}-{}",
                        flow_eqn,
                        outflows
                            .iter()
                            .map(|outflow| format!(
                                "\\mathrm{{{}}}",
                                str::replace(outflow.as_str(), "_", "\\_")
                            ))
                            .collect::<Vec<_>>()
                            .join(" - ")
                    );
                }
                if use_parens {
                    flow_eqn = format!("({flow_eqn}) ");
                } else {
                    flow_eqn = format!("{flow_eqn} \\cdot ");
                }
                out.push_str(&format!(
                        "\\mathrm{{{display_name}}}(t) & = \\mathrm{{{display_name}}}(t - dt) + {flow_eqn} dt{continuation}\n"
                    ));
            }
        }

        out.push_str("\\end{align*}\n");
    }
    out
}

fn main() {
    let cli = Cli::parse();

    match cli.command {
        Command::GenStdlib { stdlib_dir, output } => {
            if let Err(err) =
                gen_stdlib::generate(&stdlib_dir.to_string_lossy(), &output.to_string_lossy())
            {
                die!("gen-stdlib failed: {}", err);
            }
        }
        Command::VdfDump { path } => {
            if let Err(err) = vdf_dump::dump_vdf(&path.to_string_lossy()) {
                die!("vdf-dump failed: {}", err);
            }
        }
        Command::Simulate {
            input,
            no_output,
            ltm,
        } => {
            let (project, visible) = open_model(&input);
            let Ran {
                results, stopped, ..
            } = simulate(&project, ltm);
            if !no_output {
                if let Some(visible) = &visible {
                    print_filtered_tsv(&results, visible);
                } else {
                    results.print_tsv();
                }
            }
            report_stop(stopped);
        }
        Command::Convert {
            input,
            to,
            model_only,
            output,
        } => {
            let (project, _) = open_model(&input);

            let buf: Vec<u8> = match to {
                OutputFormat::Xmile => match to_xmile(&project) {
                    Ok(s) => {
                        let mut bytes = s.into_bytes();
                        bytes.push(b'\n');
                        bytes
                    }
                    Err(err) => die!("error converting to XMILE: {}", err),
                },
                OutputFormat::Mdl => match to_mdl_with_warnings(&project) {
                    Ok((s, warnings)) => {
                        // Print lossiness warnings to STDERR so they do not
                        // corrupt the MDL when STDOUT is the output file (#856).
                        for w in &warnings {
                            eprintln!("warning: MDL export: {}", w.message);
                        }
                        s.into_bytes()
                    }
                    Err(err) => die!("error converting to MDL: {}", err),
                },
                OutputFormat::Protobuf => {
                    let pb_project = match serde::serialize(&project) {
                        Ok(pb) => pb,
                        Err(err) => die!("protobuf serialization failed: {}", err),
                    };
                    if model_only {
                        if pb_project.models.len() != 1 {
                            die!("--model-only specified, but more than 1 model in this project");
                        }
                        pb_project.models[0].encode_to_vec()
                    } else {
                        pb_project.encode_to_vec()
                    }
                }
            };

            write_output(output.as_deref(), &buf);
        }
        Command::Equations { input, output } => {
            let (project, _) = open_model(&input);
            write_output(output.as_deref(), latex_of(&project).as_bytes());
        }
        Command::Render {
            input,
            to,
            model,
            output,
        } => {
            let (project, _) = open_model(&input);
            let buf = render_diagram(&project, &model, &to)
                .unwrap_or_else(|err| die!("error rendering model '{}': {}", model, err));
            write_output(output.as_deref(), &buf);
        }
        Command::Debug {
            input,
            reference,
            ltm,
        } => {
            let (project, visible) = open_model(&input);
            let reference_data = read_reference(&reference).unwrap_or_else(|why| die!("{}", why));
            let Ran {
                results, stopped, ..
            } = simulate(&project, ltm);
            if let Some(visible) = &visible {
                print_filtered_tsv_comparison(&results, &reference_data, visible);
            } else {
                results.print_tsv_comparison(Some(&reference_data));
            }
            report_stop(stopped);
        }
    }
}

#[cfg(test)]
mod open_model_tests {
    use super::*;

    /// A model file the CLI cannot read is refused with the path and the
    /// OS's reason -- the message `open_model` dies with -- never a panic.
    #[test]
    fn an_unreadable_model_file_is_refused_with_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent.mdl");
        let missing = missing.to_string_lossy().into_owned();
        let reason = read_model_file(&missing).expect_err("a missing file is refused");
        assert!(
            reason.contains(&missing),
            "the refusal names the path: {reason}"
        );

        let present = dir.path().join("present.xmile");
        std::fs::write(&present, b"<xmile/>").unwrap();
        assert_eq!(
            read_model_file(&present.to_string_lossy()).unwrap(),
            b"<xmile/>"
        );
    }
}

#[cfg(test)]
mod reference_tests {
    use super::*;

    /// What a reference has that is no table of numbers is told with the file, and
    /// where in it: a mistake in it is found by looking.
    #[test]
    fn a_reference_that_cannot_be_read_is_refused_in_a_sentence() {
        let why = |path: &Path| read_reference(path).expect_err("it is refused");
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/test-models/tests");
        // Its rows have fewer cells than its columns have names.
        let told = why(&tests.join("get_data_args_3d_xls/output.tab"));
        assert!(told.contains("output.tab': "), "{told}");
        assert!(told.contains("12 fields"), "{told}");

        let dir = tempfile::tempdir().unwrap();
        let of = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            why(&path)
        };
        let told = of("a.csv", "Time,population\n0,1\n1,many\n");
        assert!(told.contains("'population' is 'many' in row 2"), "{told}");
        let told = of("a.tab", "Time\tpopulation\n0\t\n");
        assert!(
            told.contains("'population' is empty in the first row"),
            "{told}"
        );
        assert!(why(&dir.path().join("none.csv")).contains("none.csv': "));
        assert!(why(&dir.path().join("none.dat")).contains("none.dat': "));
    }
}

#[cfg(test)]
mod open_binary_tests {
    use super::*;

    fn teacup_protobuf() -> (DatamodelProject, Vec<u8>) {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/test-models/samples/teacup/teacup_w_diagram.xmile"
        );
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
        let project = open_xmile(&mut BufReader::new(bytes.as_slice()))
            .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"));
        let encoded = serde::serialize(&project).unwrap().encode_to_vec();
        (project, encoded)
    }

    /// A protobuf project reads back whole. Every real project's encoding
    /// holds zero bytes (`dt = 1.0` alone is six of them), so a reader that
    /// stops at a delimiter hands the decoder a truncated message.
    #[test]
    fn a_protobuf_project_reads_back_whole() {
        let (project, encoded) = teacup_protobuf();
        assert!(
            encoded.contains(&0),
            "the fixture must carry a zero byte to exercise the whole read"
        );

        let decoded = open_binary(&mut BufReader::new(encoded.as_slice()))
            .unwrap_or_else(|e| panic!("the encoded project decodes: {e}"));
        assert_eq!(
            decoded,
            serde::deserialize(serde::serialize(&project).unwrap()).unwrap()
        );
    }

    /// Bytes that are not a whole project are refused with the decoder's
    /// reason, never a panic.
    #[test]
    fn a_truncated_protobuf_is_refused() {
        let (_, encoded) = teacup_protobuf();
        let truncated = &encoded[..encoded.len() / 2];
        let err = open_binary(&mut BufReader::new(truncated))
            .expect_err("half a message is not a project");
        assert_eq!(err.code, ErrorCode::VensimConversion);
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;

    fn teacup() -> DatamodelProject {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/test-models/samples/teacup/teacup_w_diagram.xmile"
        );
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
        open_xmile(&mut BufReader::new(bytes.as_slice()))
            .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"))
    }

    /// Every format: the rows come from the format enumeration, and the match
    /// has no wildcard arm, so a new format does not compile without one.
    fn every_format() -> [RenderFormat; 2] {
        [RenderFormat::Svg, RenderFormat::Scene]
    }

    /// `render` writes what the libsimlin entry point of the same name
    /// returns: the SVG document, or the scene as its contract's JSON (the
    /// `version` key first, camelCase keys).
    #[test]
    fn render_writes_each_format_as_its_ffi_twin_returns_it() {
        let project = teacup();
        for format in every_format() {
            let bytes = render_diagram(&project, "main", &format)
                .unwrap_or_else(|e| panic!("{format:?}: {e}"));
            let text = String::from_utf8(bytes).expect("both formats are UTF-8");
            match format {
                RenderFormat::Svg => {
                    assert!(text.starts_with("<svg "), "{text}");
                    assert_eq!(text, simlin_diagram::render_svg(&project, "main").unwrap());
                }
                RenderFormat::Scene => {
                    assert!(
                        text.starts_with("{\"version\":1,\"modelName\":\"main\","),
                        "{}",
                        &text[..text.len().min(80)]
                    );
                    assert!(text.contains("\"contentBounds\":{"));
                }
            }
        }
    }

    /// A model the project does not hold is refused in every format, with
    /// the renderer's reason.
    #[test]
    fn render_refuses_a_missing_model_in_every_format() {
        let project = teacup();
        for format in every_format() {
            let err = render_diagram(&project, "absent", &format)
                .expect_err("a missing model is refused");
            assert!(err.contains("not found"), "{format:?}: {err}");
        }
    }
}

#[cfg(test)]
mod open_vensim_model_tests {
    use super::*;
    use simlin_base::common::{Canonical, Ident};

    /// Compile and run a datamodel project to completion, as the `simulate`
    /// subcommand does.
    fn run_to_first_row(project: &DatamodelProject) -> Results {
        run_simulation(&Compilation::new(project, "main"), false)
            .unwrap_or_else(|e| panic!("simulation failed: {e}"))
            .results
    }

    fn scalar_value(results: &Results, name: &str) -> f64 {
        let ident = Ident::<Canonical>::new(name);
        let off = results.offsets[&ident];
        results.iter().next().unwrap()[off]
    }

    /// AC5.1/AC5.2: a `GET DIRECT CONSTANTS` model opened through the CLI's
    /// `open_vensim_model` resolves its companion CSV (relative to the model
    /// file) and the resolved value drives simulation.
    ///
    /// `directconst.mdl`'s `a = GET DIRECT CONSTANTS('data/a.csv', ',', 'B2')`
    /// reads cell B2 of `data/a.csv` (`a,\n,2050`), i.e. `2050`. The expected
    /// `directconst.dat` confirms `a -> 2050`. The assertion is tied to the
    /// actual CSV contents, not to zero/NaN.
    #[test]
    fn resolves_get_direct_constants_from_filesystem() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/sdeverywhere/models/directconst/directconst.mdl"
        ));
        let contents = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));

        let project = open_vensim_model(Some(path), &contents)
            .unwrap_or_else(|e| panic!("open_vensim_model failed: {e}"));

        let results = run_to_first_row(&project);
        let a = scalar_value(&results, "a");
        assert!(
            (a - 2050.0).abs() < 1e-6,
            "a must resolve to the CSV value 2050 (data/a.csv cell B2), got {a}"
        );
    }

    /// AC5.3: a model referencing a missing data file produces a clear,
    /// file-level diagnostic (the `FilesystemDataProvider` "cannot resolve
    /// data file" error surfaced through `open_vensim_model`), NOT a silent
    /// zero or a generic message. The model file is written into a real
    /// (existing) temp directory so the base-directory canonicalize
    /// succeeds and the failure is specifically the missing CSV.
    #[test]
    fn missing_data_file_yields_clear_diagnostic() {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let mdl_path = dir.path().join("missing.mdl");
        let mut f = std::fs::File::create(&mdl_path).unwrap();
        write!(
            f,
            "{{UTF-8}}\n\
             a = GET DIRECT CONSTANTS('does_not_exist.csv', ',', 'B2') ~~|\n\
             INITIAL TIME = 0 ~~|\n\
             FINAL TIME = 1 ~~|\n\
             TIME STEP = 1 ~~|\n\
             SAVEPER = TIME STEP ~~|\n"
        )
        .unwrap();
        let contents = std::fs::read_to_string(&mdl_path).unwrap();

        let err = open_vensim_model(Some(&mdl_path), &contents)
            .expect_err("opening a model with a missing data file must error, not silently zero");
        let msg = format!("{err}");
        assert!(
            msg.contains("does_not_exist.csv"),
            "diagnostic must name the offending file; got: {msg}"
        );
        assert!(
            msg.contains("cannot resolve data file"),
            "diagnostic must be the file-level 'cannot resolve data file' error, \
             not a generic message; got: {msg}"
        );
    }

    /// Reading a `GET DIRECT` model from stdin (`path == None`) must NOT build
    /// a `FilesystemDataProvider`: there is no model path to anchor a data
    /// root, whether stdin is a pipe or a `< file` redirection. The null
    /// provider surfaces the engine's "no DataProvider configured" error
    /// rather than silently resolving companions against some unrelated
    /// directory (the `/dev`-rooted provider an `is_file()` check on the
    /// `/dev/stdin` sentinel would have wrongly built under `< file`).
    #[test]
    fn stdin_get_direct_yields_null_provider_error() {
        // Reuse the real `GET DIRECT CONSTANTS` fixture's contents, but feed
        // it through the stdin branch (no path argument).
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/sdeverywhere/models/directconst/directconst.mdl"
        ));
        let contents = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));

        let err = open_vensim_model(None, &contents).expect_err(
            "stdin (no path) must not build a data provider, so a GET DIRECT \
             reference must surface the null-provider error",
        );
        let msg = format!("{err}");
        assert!(
            msg.contains("no DataProvider configured"),
            "stdin must use the null provider (no FilesystemDataProvider built); \
             expected the 'no DataProvider configured' error, got: {msg}"
        );
    }

    /// A run that stops on its way has the rows up to there, and says when it
    /// stopped and why.
    #[test]
    fn a_run_that_stops_gives_the_rows_up_to_there() {
        let xml = include_str!("../../../test/conveyors/minimal_conveyor.xmile")
            .replace("<len>4</len>", "<len>4 - TIME</len>");
        let project = open_xmile(&mut std::io::BufReader::new(xml.as_bytes())).unwrap();
        let run =
            |project: &DatamodelProject| run_simulation(&Compilation::new(project, "main"), false);
        let ran = run(&project).unwrap();
        assert_eq!(ran.results.step_count, 17, "at 0 to 4, by quarters");
        let stopped = ran.stopped.expect("it stops");
        let message = format_simulation_error("main", &stopped).message;
        assert_eq!(
            message.as_deref(),
            Some(
                "error running model 'main': run_stopped -- Students: at time 4 the transit time is 0, and it has to be more than 0"
            )
        );
        // One that does not begin is an error, with nothing to print.
        let mut project = project;
        project.sim_specs.stop = -1.0;
        assert!(run(&project).is_err());
    }

    /// A queue is opened and saved, and not simulated: `simulate` says so.
    #[test]
    fn a_queue_model_says_that_it_is_not_simulated() {
        let xml = include_str!("../../../test/queues/queue_drain.xmile");
        let project = open_xmile(&mut std::io::BufReader::new(xml.as_bytes()))
            .expect("parse queue_drain.xmile");
        let compilation = Compilation::new(&project, "main");
        assert!(run_simulation(&compilation, false).is_err());
        let formatted = collect_formatted_errors(compilation.diagnostics(&project), &project);
        let [only] = &formatted.errors[..] else {
            panic!("one thing is said: {:?}", formatted.errors)
        };
        assert_eq!(only.code, ErrorCode::NotSimulated);
        let message = only.message.as_deref().unwrap_or_default();
        assert!(
            message.contains("queues are opened and saved, but not simulated"),
            "{message}"
        );
    }

    #[test]
    fn simulate_conveyor_model_via_run_simulation() {
        let xml = include_str!("../../../test/conveyors/minimal_conveyor.xmile");
        let project = open_xmile(&mut std::io::BufReader::new(xml.as_bytes()))
            .expect("parse minimal_conveyor.xmile");
        let results = run_to_first_row(&project);
        // The minimal conveyor holds Students at its steady state of 1000.
        assert!(
            (scalar_value(&results, "students") - 1000.0).abs() < 1e-6,
            "conveyor model must simulate to steady state"
        );
    }
}

/// What the CLI actually prints for a diagnostic: the severity word (GH #919 --
/// an advisory `Warning` must not read as a compilation failure) and the source
/// snippet that makes the reason legible.
#[cfg(test)]
mod diagnostic_reporting_tests {
    use super::*;
    use simlin_engine::Simulation;

    /// What `simulate` has to say of a model that it is asked for the loops of.
    fn cli_diagnostics(project: &DatamodelProject) -> FormattedErrors {
        formatted_diagnostics(&Compilation::new(project, "main"), project, true)
    }

    /// What `simulate` does with a model that it is asked for the loops of.
    fn with_loops(project: &DatamodelProject) -> Result<Ran> {
        run_simulation(&Compilation::new(project, "main"), true)
    }

    fn messages(formatted: &FormattedErrors) -> Vec<String> {
        formatted
            .errors
            .iter()
            .filter_map(|e| e.message.clone())
            .collect()
    }

    /// A project whose module graph is a cycle (`a -> b -> a`) that `main`
    /// reaches through an instance a per-element helper reads
    /// (`x[d] = SMTH1(m.out + y[d], 1)`): the shape whose loop detection
    /// recurses into the instance's sub-model layout.
    fn module_cycle_project() -> DatamodelProject {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>cycle</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
  <sim_specs method="Euler" time_units="Month"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <dimensions><dim name="d"><elem name="north"/><elem name="south"/></dim></dimensions>
  <model><variables>
    <aux name="driver"><eqn>2</eqn></aux>
    <aux name="y"><eqn>1</eqn><dimensions><dim name="d"/></dimensions></aux>
    <module name="m" simlin:model_name="a" xmlns:simlin="https://simlin.com/XMILE/v1.0">
      <connect to="m.inp" from=".driver"/>
    </module>
    <aux name="x"><eqn>SMTH1(m.out + y[d], 1)</eqn><dimensions><dim name="d"/></dimensions></aux>
  </variables></model>
  <model name="a"><variables>
    <aux name="inp"><eqn>1</eqn></aux>
    <aux name="out" access="output"><eqn>inp * 2</eqn></aux>
    <module name="to_b" simlin:model_name="b" xmlns:simlin="https://simlin.com/XMILE/v1.0">
      <connect to="to_b.binp" from="out"/>
    </module>
  </variables></model>
  <model name="b"><variables>
    <aux name="binp"><eqn>1</eqn></aux>
    <module name="to_a" simlin:model_name="a" xmlns:simlin="https://simlin.com/XMILE/v1.0">
      <connect to="to_a.inp" from="binp"/>
    </module>
  </variables></model>
</xmile>"#;
        open_xmile(&mut std::io::BufReader::new(xml.as_bytes())).expect("parse the cyclic project")
    }

    /// What `--ltm` prints: each loop with what it was of what went on, by the name
    /// the model gives it if it has one, and when each led.
    #[test]
    fn the_loops_of_a_run_are_listed_with_what_they_did() {
        let project = simlin_engine::test_common::TestProject::new("loops")
            .with_sim_time(0.0, 40.0, 1.0)
            .stock("level", "10", &["growth"], &["crowding"], None)
            .flow("growth", "level * 0.4", None)
            .flow("crowding", "level * level * 0.0004", None)
            .build_datamodel();
        let loops = with_loops(&project).expect("it runs").loops;
        let lines = loop_report(&loops.expect("its loops were asked for"));
        assert_eq!(lines[0], "# 2 feedback loops:");
        let growth = lines
            .iter()
            .find(|l| l.starts_with("r2 := growth -> level (reinforcing, "));
        let crowding = lines
            .iter()
            .find(|l| l.starts_with("b1 := crowding -> level (balancing, "));
        assert!(growth.is_some() && crowding.is_some(), "{lines:#?}");
        let led = lines.iter().position(|l| l == "# Led in level:").unwrap();
        assert!(lines[led + 1].starts_with("1 to ") && lines[led + 1].ends_with(": r2"));
        assert!(lines[led + 2].ends_with(" to 40: b1"), "{lines:#?}");
        assert!(!lines.iter().any(|l| l.contains("Scored at")));

        // The loops of an array's elements are one, with each after it.
        let regions = simlin_engine::test_common::TestProject::new("regions")
            .with_sim_time(0.0, 10.0, 1.0)
            .named_dimension("region", &["north", "south"])
            .array_stock("people[region]", "10", &["births"], &[], None)
            .array_flow("births[region]", "people * 0.1", None)
            .build_datamodel();
        let loops = with_loops(&regions).expect("it runs").loops;
        let lines = loop_report(&loops.expect("its loops were asked for"));
        let listed = [
            "# 1 feedback loop:",
            "r1 := births -> people (reinforcing, 100.0%)",
            "  r1[north] (reinforcing, 100.0%)",
            "  r1[south] (reinforcing, 100.0%)",
            "# Led in people[north], people[south]:",
            "1 to 10: r1",
        ];
        assert_eq!(lines, listed);

        let apart = simlin_engine::test_common::TestProject::new("apart")
            .with_sim_time(0.0, 10.0, 1.0)
            .named_dimension("region", &["north", "south"])
            .array_with_ranges("rate[region]", vec![("north", "0.3"), ("south", "0.05")])
            .array_stock("people[region]", "10", &["births"], &["deaths"], None)
            .array_flow("births[region]", "people * rate", None)
            .array_flow("deaths[region]", "people * 0.1", None)
            .build_datamodel();
        let loops = with_loops(&apart).expect("it runs").loops;
        let lines = loop_report(&loops.expect("its loops were asked for"));
        let last = "1 to 10: r2 (the elements differ: r2 in north; b1 in south)";
        assert_eq!(lines.last().map(|l| &l[..]), Some(last));

        // Of more loops than are listed it is said how many there are, and of more
        // than could be looked at that there are more.
        let crowd = simlin_engine::test_common::TestProject::new("crowd");
        let crowd = crowd.with_sim_time(0.0, 9.0, 1.0);
        let crowd = (0..9).fold(crowd, |project, i| {
            let flow = format!("f{i}");
            let of = |j: usize| {
                let sign = ["", "-"][(i * i + 3 * j) % 5 % 2];
                format!("s{j} * {sign}0.0{}", 1 + (i + 2 * j) % 5)
            };
            let sum: Vec<String> = (0..9).map(of).collect();
            project
                .stock(&format!("s{i}"), &format!("{}", 1 + i), &[&flow], &[], None)
                .flow(&flow, &sum.join(" + "), None)
        });
        let crowd = crowd
            .stock("people", "10", &["births"], &[], None)
            .flow("births", "people * 0.1", None)
            .build_datamodel();
        let loops = with_loops(&crowd).expect("it runs").loops;
        let lines = loop_report(&loops.expect("its loops were asked for"));
        assert!(lines[0].starts_with("# 200 of "), "{}", lines[0]);
        assert!(lines[0].ends_with(" feedback loops, those that did the most:"));
        assert!(lines.iter().any(|l| l.contains("births -> people")));
        let simulation = Simulation::compile(&crowd, "main").expect("it compiles");
        let mut run = simulation.run().expect("it runs");
        run.run_to_end().expect("it runs");
        let stopped = simulation
            .loops_of(&run.history(), &mut || false)
            .expect("loops");
        let first = &loop_report(&stopped)[0];
        assert!(
            first.ends_with(" feedback loops, of more than are known:"),
            "{first}"
        );

        // Of a model at rest it is said that no loop was active.
        let rests = simlin_engine::test_common::TestProject::new("rests")
            .with_sim_time(0.0, 5.0, 1.0)
            .stock("level", "100", &["inflow"], &[], None)
            .flow("inflow", "(100 - level) / 5", None)
            .build_datamodel();
        let loops = with_loops(&rests).expect("it runs").loops;
        let lines = loop_report(&loops.expect("its loops were asked for"));
        assert_eq!(lines[0], "# 1 feedback loop:");
        assert!(lines[1].starts_with("# No loop was active"), "{lines:#?}");

        // Of a run too long to score every row of it is said how many are.
        let loops = with_loops(&project).expect("it runs").loops;
        let mut long = loops.expect("its loops were asked for");
        long.every = 4;
        let says = "# Scored at one of every 4 of the 41 saved times.";
        assert_eq!(loop_report(&long)[1], says);
    }

    /// A model that only one of the engine's two compilers can make, for a delay of
    /// the sixth order, has its loops as any other has, and nothing to say of them:
    /// a file whose delays are on none, and a delay that is on one.
    #[test]
    fn a_model_that_one_compiler_makes_has_its_loops() {
        let of_file = open_model(&InputArgs {
            path: Some(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../test/test-models/tests/subscripted_delays/test_subscripted_delays.mdl"
                )
                .into(),
            ),
            format: None,
        });
        let project = simlin_engine::test_common::TestProject::new("delayed")
            .with_sim_time(0.0, 40.0, 0.25)
            .stock("level", "10", &["growth"], &[], None)
            .flow("growth", "DELAYN(level * 0.2, 3, 6)", None)
            .build_datamodel();
        let listed = |project: &DatamodelProject| {
            let loops = with_loops(project).expect("it runs").loops;
            assert_eq!(messages(&cli_diagnostics(project)), [""; 0]);
            loop_report(&loops.expect("its loops were asked for"))
        };
        assert_eq!(listed(&of_file.0), ["# The model has no feedback loops."]);
        let lines = listed(&project);
        assert_eq!(lines[0], "# 1 feedback loop:");
        assert_eq!(lines[1], "r1 := growth -> level (reinforcing, 100.0%)");
        assert_eq!(lines[2], "# Led in level:");
        assert!(lines[3].ends_with(" to 40: r1"), "{lines:#?}");
    }

    /// `simulate --ltm` on a module cycle: there is no run to list loops of, and
    /// the diagnostics pass reports the cycle as the model error that makes the run
    /// die after printing it.
    #[test]
    fn a_module_cycle_has_no_loops_and_the_diagnostics_report_it() {
        let project = module_cycle_project();
        assert!(with_loops(&project).is_err());

        let formatted = cli_diagnostics(&project);
        let messages = messages(&formatted);
        assert!(
            messages
                .iter()
                .any(|m| m.contains("error in model") && m.contains("this module contains itself")),
            "the cycle is reported as an error of a module: {messages:?}"
        );
        assert!(
            formatted.has_variable_errors,
            "an error-severity diagnostic, so the simulate path dies after printing it"
        );
    }

    /// An advisory renders as a warning and leaves the error flags clear, so the run
    /// reports success and `handle_simulation_error` stays armed; and the loops of a
    /// model with a conveyor are told with the others, one that has no score too.
    #[test]
    fn a_conveyor_is_run_and_its_loops_are_told() {
        let xml = include_str!("../../../test/conveyors/leaky_conveyor.xmile")
            .replace("<len>2</len>", "<len>1.7</len>");
        let project =
            open_xmile(&mut std::io::BufReader::new(xml.as_bytes())).expect("the model opens");

        let formatted = cli_diagnostics(&project);
        let messages = messages(&formatted);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("warning in model"), "{messages:?}");
        assert!(!formatted.has_model_errors && !formatted.has_variable_errors);

        // Through `run_simulation`, since the failure paths of `simulate` end the
        // process and would take the test binary with them.
        let ran = with_loops(&project).expect("the model runs");
        assert!(ran.results.step_count > 0 && ran.stopped.is_none());
        let lines = loop_report(&ran.loops.expect("its loops were asked for"));
        let listed = [
            "# 3 feedback loops:",
            "# A loop that passes a leak has no score, since there is no rule for it: what it \
             did is not known, and the shares are of what the others did.",
            "b3 := belt -> departing (balancing, 100.0%)",
            "b1 := belt -> spillage (balancing, not scored: passes a leak)",
            "b2 := belt -> seepage (balancing, not scored: passes a leak)",
        ];
        assert_eq!(lines[..5], listed);

        // Where a model has too many loops to list those, it is said that there are
        // some.
        let xml = include_str!("../../../test/conveyors/covid19_severity.stmx");
        let project =
            open_xmile(&mut std::io::BufReader::new(xml.as_bytes())).expect("the model opens");
        let ran = with_loops(&project).expect("the model runs");
        let lines = loop_report(&ran.loops.expect("its loops were asked for"));
        assert!(lines[0].ends_with(" feedback loops, of more than are known:"));
        let note = &lines[1];
        assert!(note.starts_with("# A loop that passes a leak"), "{note}");
        assert!(
            note.ends_with("too many loops to list every such one."),
            "{note}"
        );
        // The simplest are there: that testing takes people off, and that some die.
        for leak in ["testing_symptomatic", "contagious_deaths"] {
            let is_it = |l: &&String| {
                l.contains(leak) && l.ends_with("(balancing, not scored: passes a leak)")
            };
            let shown = lines.iter().filter(is_it);
            assert!(shown.count() > 0, "{leak}: {lines:#?}");
        }
    }

    /// The other direction: a genuine equation error still renders as an error
    /// and still raises the variable-error flag.
    #[test]
    fn equation_error_still_reports_as_an_error() {
        let project = simlin_engine::test_common::TestProject::new("cli-error")
            .aux("bad", "1 + bogus", None)
            .build_datamodel();

        let formatted = cli_diagnostics(&project);
        let messages = messages(&formatted);
        assert!(
            messages
                .iter()
                .any(|m| m.contains("error in model 'main' variable 'bad'")),
            "a real equation error must render as an error: {messages:?}"
        );
        assert!(
            formatted.has_variable_errors,
            "an Error-severity diagnostic raises the variable-error flag"
        );
    }

    /// Where an equation cannot be read is what a modeler acts on, so the CLI
    /// renders the snippet, with the place under it.
    #[test]
    fn a_parse_error_prints_the_equation_it_could_not_parse() {
        let project = simlin_engine::test_common::TestProject::new("cli-parse")
            .aux("bad", "1 +", None)
            .build_datamodel();

        let formatted = cli_diagnostics(&project);
        let messages = messages(&formatted);
        let parse_message = messages
            .iter()
            .find(|m| m.contains("unrecognized_eof"))
            .unwrap_or_else(|| panic!("expected a parse diagnostic: {messages:?}"));
        assert_eq!(
            parse_message.lines().take(2).collect::<Vec<_>>(),
            ["    1 +", "      ~"],
            "the parse error must lead with the equation it could not parse: {parse_message:?}"
        );
    }

    /// `NotSimulatable` is suppressed only when a real model error explained it.
    /// A warning-only diagnostic set must let the failure through, or the user
    /// is told "failed to create simulation" with no reason at all.
    #[test]
    fn only_real_model_errors_suppress_the_simulation_error() {
        let not_simulatable = Error::new(ErrorKind::Simulation, ErrorCode::NotSimulatable, None);
        let other = Error::new(ErrorKind::Simulation, ErrorCode::CircularDependency, None);

        let clean = FormattedErrors::default();
        assert!(!simulation_error_is_redundant(&not_simulatable, &clean));

        let with_model_error = FormattedErrors {
            has_model_errors: true,
            ..Default::default()
        };
        assert!(simulation_error_is_redundant(
            &not_simulatable,
            &with_model_error
        ));
        assert!(
            !simulation_error_is_redundant(&other, &with_model_error),
            "only the generic NotSimulatable error is redundant"
        );
    }
}
