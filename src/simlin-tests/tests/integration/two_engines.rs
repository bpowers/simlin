// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The two engines side by side, for as long as there are two: every corpus
//! model compiled by simlin-compiler and to the bytecode VM, and everything a
//! host can see of the one held to the other.
//!
//! That is the names of the values and their order, which of them may be set
//! and how setting another is refused, the values where a run stops part of the
//! way, a number set there, a reset, the numbers taken back, and the results
//! after an edit.
//!
//! [`EXPECTED`] lists every model for which they differ, in what, and why. It
//! is a ratchet both ways: a model that starts to differ fails the sweep, and
//! so does one that is listed and stops.

use std::collections::BTreeSet;
use std::path::PathBuf;

use simlin_base::Results;
use simlin_base::common::{Canonical, ErrorCode, Ident};
use simlin_base::datamodel::{self, Project};
use simlin_engine::Vm;
use simlin_engine::db::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, LtmOverlay, SimlinDb,
    collect_all_diagnostics, sync_from_datamodel_incremental,
};
use simlin_engine::queue_compile::compile_sim;
use simlin_engine::simulation::{Compilation, Run, Simulation};
use simlin_formats::FilesystemDataProvider;

use crate::test_helpers::corpus;

/// What the two are compared in, in the order it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// Only simlin-compiler runs it.
    OnlyNew,
    /// Only the bytecode VM runs it.
    OnlyOld,
    /// The names of the values, or their order.
    Names,
    /// Which values may be set, or how another is refused.
    Settable,
    /// The values where a run stops a third of the way.
    Stop,
    /// A run that is given a number there and goes on.
    Given,
    /// The same run again after a reset, the number held from the start.
    Reset,
    /// A run with the number taken back: the model's own.
    Own,
    /// A run of the model after an edit of one of its equations.
    Edit,
}

/// One engine's run, as the comparison uses either.
trait Engine {
    fn names(&self) -> Vec<(String, usize)>;
    fn is_settable(&self, name: &str) -> bool;
    fn set(&mut self, name: &str, value: f64) -> Result<(), ErrorCode>;
    fn clear(&mut self);
    fn reset(&mut self);
    fn run_to(&mut self, time: f64);
    fn value(&self, name: &str) -> f64;
    fn results(&self) -> Results;
}

struct Bytecode(Vm, std::sync::Arc<simlin_engine::CompiledSimulation>);
struct Compiler(Run, Simulation);

fn ident(name: &str) -> Ident<Canonical> {
    Ident::from_str_unchecked(name)
}

impl Engine for Bytecode {
    fn names(&self) -> Vec<(String, usize)> {
        let offsets = self.1.offsets.iter();
        offsets.map(|(n, at)| (n.to_string(), *at)).collect()
    }
    fn is_settable(&self, name: &str) -> bool {
        self.1.is_constant_offset(self.1.offsets[&ident(name)])
    }
    fn set(&mut self, name: &str, value: f64) -> Result<(), ErrorCode> {
        self.0
            .set_value(&ident(name), value)
            .map_or_else(|e| Err(e.code), |_| Ok(()))
    }
    fn clear(&mut self) {
        self.0.clear_values()
    }
    fn reset(&mut self) {
        self.0.reset()
    }
    fn run_to(&mut self, time: f64) {
        self.0.run_to(time).expect("it runs")
    }
    fn value(&self, name: &str) -> f64 {
        self.0.get_value_now(self.1.offsets[&ident(name)])
    }
    fn results(&self) -> Results {
        self.0.clone().into_results()
    }
}

impl Engine for Compiler {
    fn names(&self) -> Vec<(String, usize)> {
        let names = self.0.names().into_iter();
        names
            .map(|n| (n.clone(), self.1.column(&ident(&n)).unwrap()))
            .collect()
    }
    fn is_settable(&self, name: &str) -> bool {
        self.1.is_settable(self.1.column(&ident(name)).unwrap())
    }
    fn set(&mut self, name: &str, value: f64) -> Result<(), ErrorCode> {
        self.0
            .set_value(&ident(name), value)
            .map_or_else(|e| Err(e.code), |_| Ok(()))
    }
    fn clear(&mut self) {
        self.0.clear_values()
    }
    fn reset(&mut self) {
        self.0.reset()
    }
    fn run_to(&mut self, time: f64) {
        self.0.run_to(time).expect("it runs")
    }
    fn value(&self, name: &str) -> f64 {
        self.0.value(self.1.column(&ident(name)).unwrap())
    }
    fn results(&self) -> Results {
        self.0.clone().into_results()
    }
}

/// A name that the bytecode compiler made for a helper, which no host shows.
fn is_helper(name: &str) -> bool {
    name.split('\u{b7}').any(|part| part.starts_with('$'))
}

fn same(a: f64, b: f64) -> bool {
    a == b || a.is_nan() && b.is_nan() || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-6)
}

/// The first value two results differ in.
fn difference(old: &Results, new: &Results) -> Option<String> {
    if old.step_count != new.step_count {
        return Some(format!("{} rows and {}", old.step_count, new.step_count));
    }
    let mut shared: Vec<_> = new
        .offsets
        .iter()
        .filter_map(|(n, at)| Some((n, *at, *old.offsets.get(n)?)))
        .collect();
    shared.sort();
    for (row, (a, b)) in old.iter().zip(new.iter()).enumerate() {
        for &(name, new_at, old_at) in &shared {
            if !same(a[old_at], b[new_at]) {
                return Some(format!(
                    "{name} in row {row} is {} and {}",
                    a[old_at], b[new_at]
                ));
            }
        }
    }
    None
}

fn old_engine(project: &Project, main: &str) -> Option<Bytecode> {
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let build = compile_sim(&mut db, sync.project, project, main, LtmOverlay::Off).ok()?;
    Some(Bytecode(
        Vm::new(build.compiled.clone()).ok()?,
        build.compiled,
    ))
}

fn new_engine(project: &Project, main: &str) -> Option<Compiler> {
    let compilation = Compilation::new(project, main);
    let simulation = compilation.simulation()?;
    Some(Compiler(simulation.run().ok()?, simulation.clone()))
}

/// Whether a model has a conveyor or a queue, which one engine alone runs.
fn is_special(project: &Project) -> bool {
    project
        .models
        .iter()
        .flat_map(|m| m.variables.iter())
        .any(|v| match v {
            datamodel::Variable::Stock(s) => {
                s.compat.conveyor.is_some() || s.compat.queue.is_some()
            }
            datamodel::Variable::Flow(f) => f.compat.overflow,
            _ => false,
        })
}

/// The project with the equation of its first number changed.
fn edited(project: &Project, main: &str) -> Option<Project> {
    let mut project = project.clone();
    let model = project.models.iter_mut().find(|m| m.name == main)?;
    let at = model.variables.iter().position(|v| {
        matches!(v, datamodel::Variable::Aux(datamodel::Aux { equation: datamodel::Equation::Scalar(text), gf: None, .. }) if text.trim().parse::<f64>().is_ok())
    })?;
    let mut variables: Vec<_> = model.variables.iter().cloned().collect();
    if let datamodel::Variable::Aux(aux) = &mut variables[at]
        && let datamodel::Equation::Scalar(text) = &mut aux.equation
    {
        *text = format!("({text}) * 1.25 + 0.5");
    }
    model.variables = variables.into();
    Some(project)
}

/// Everything the two differ in for a model, each with the first difference
/// found; and whether both ran.
fn compare(project: &Project) -> (Vec<(Part, String)>, bool) {
    let main = project
        .default_model()
        .map_or("main", |m| &m.name)
        .to_string();
    let (old, new) = (old_engine(project, &main), new_engine(project, &main));
    let (mut old, mut new) = match (old, new) {
        (Some(old), Some(new)) => (old, new),
        (None, None) => return (Vec::new(), false),
        (Some(_), None) => return (vec![(Part::OnlyOld, String::new())], false),
        (None, Some(_)) => return (vec![(Part::OnlyNew, String::new())], false),
    };
    let mut found = Vec::new();
    let mut say = |part, what: Option<String>| found.extend(what.map(|w| (part, w)));

    let in_order = |mut names: Vec<(String, usize)>| {
        names.sort_by_key(|n| n.1);
        names
            .into_iter()
            .map(|n| n.0)
            .filter(|n| !is_helper(n))
            .collect::<Vec<_>>()
    };
    let (old_names, names) = (in_order(old.names()), in_order(new.names()));
    let at = old_names.iter().zip(&names).position(|(a, b)| a != b);
    let at = at.or((old_names.len() != names.len()).then(|| old_names.len().min(names.len())));
    say(
        Part::Names,
        at.map(|k| {
            format!(
                "{:?} and {:?}, {} and {} names",
                old_names.get(k),
                names.get(k),
                old_names.len(),
                names.len()
            )
        }),
    );

    let old_set: BTreeSet<&String> = old_names.iter().collect();
    let shared: Vec<&String> = names.iter().filter(|n| old_set.contains(n)).collect();
    let mut wrong = shared
        .iter()
        .find(|n| old.is_settable(n) != new.is_settable(n))
        .map(|n| format!("{n}: {} and {}", old.is_settable(n), new.is_settable(n)));
    let unsettable = shared
        .iter()
        .find(|n| !old.is_settable(n) && !new.is_settable(n));
    for name in unsettable
        .map(|n| n.as_str())
        .into_iter()
        .chain(["no_such_variable"])
    {
        let (a, b) = (old.set(name, 1.0), new.set(name, 1.0));
        if a != b || a.is_ok() {
            wrong = wrong.or(Some(format!("setting {name}: {a:?} and {b:?}")));
        }
    }
    say(Part::Settable, wrong);

    let specs = new.0.specs().clone();
    let third = specs.time_at(specs.final_step() / 3);
    old.run_to(third);
    new.run_to(third);
    let stopped = shared.iter().find(|n| !same(old.value(n), new.value(n)));
    say(
        Part::Stop,
        stopped.map(|n| format!("{n} is {} and {}", old.value(n), new.value(n))),
    );

    let settable: Vec<&&String> = shared
        .iter()
        .filter(|n| old.is_settable(n) && new.is_settable(n))
        .collect();
    // One in the middle, so that it is not always a control variable.
    if let Some(name) = settable.get(settable.len() / 2) {
        let value = old.value(name) * 1.5 + 0.25;
        assert_eq!(
            (old.set(name, value), new.set(name, value)),
            (Ok(()), Ok(())),
            "{name}"
        );
        old.run_to(f64::INFINITY);
        new.run_to(f64::INFINITY);
        let what = difference(&old.results(), &new.results());
        say(
            Part::Given,
            what.map(|w| format!("with {name} at {value}, {w}")),
        );
        old.reset();
        new.reset();
        old.run_to(f64::INFINITY);
        new.run_to(f64::INFINITY);
        let what = difference(&old.results(), &new.results());
        say(
            Part::Reset,
            what.map(|w| format!("with {name} at {value}, {w}")),
        );
    }
    old.reset();
    new.reset();
    old.clear();
    new.clear();
    old.run_to(f64::INFINITY);
    new.run_to(f64::INFINITY);
    say(Part::Own, difference(&old.results(), &new.results()));

    if let Some(project) = edited(project, &main) {
        let what = match (old_engine(&project, &main), new_engine(&project, &main)) {
            (Some(mut old), Some(mut new)) => {
                old.run_to(f64::INFINITY);
                new.run_to(f64::INFINITY);
                difference(&old.results(), &new.results())
            }
            _ => Some("one of them refuses it".to_string()),
        };
        say(Part::Edit, what);
    }
    (found, true)
}

/// Why a model differs. What a reader of the list wants to know, and the sweep
/// does not check.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
enum Why {
    /// The bytecode compiler lacks what the model needs, and simlin-compiler
    /// has it.
    New(&'static str),
    /// The bytecode compiler computes it wrongly, by Vensim's own output: the
    /// entry goes when that is repaired.
    OldIsWrong(&'static str),
    /// simlin-compiler refuses what the model needs, on purpose.
    Refused(&'static str),
}

use Part::{Edit, Given, OnlyNew, OnlyOld, Own, Reset, Stop};
use Why::{New, OldIsWrong, Refused};

const DELAY_FIXED: Why = New("DELAY FIXED");
const ORDER: Why = New("SMOOTH N and DELAY N of an order other than 1 and 3");
const SELECT: Why = OldIsWrong("VECTOR SELECT weighs by the selection, and counts what it selects");
const ALLOCATE: Why = OldIsWrong("the shares of ALLOCATE AVAILABLE and ALLOCATE BY PRIORITY");
const PART_PLACE: Why =
    OldIsWrong("an element's number in a part of a dimension is its place in the whole");

/// Every model the two engines differ in. One row a line, so that a repair
/// takes out exactly the rows it repairs.
#[rustfmt::skip]
const EXPECTED: &[(&str, &[Part], Why)] = &[
    ("test/ltm_dynamic_range_unsupported/model.stmx", &[OnlyOld], Refused("a range whose ends change as the model runs")),
    ("test/sdeverywhere/models/delayfixed/delayfixed.mdl", &[OnlyNew], DELAY_FIXED),
    ("test/sdeverywhere/models/delayfixed/delayfixed.xmile", &[OnlyNew], DELAY_FIXED),
    ("test/sdeverywhere/models/delayfixed2/delayfixed2.mdl", &[OnlyNew], DELAY_FIXED),
    ("test/sdeverywhere/models/delayfixed2/delayfixed2.xmile", &[OnlyNew], DELAY_FIXED),
    ("test/sdeverywhere/models/vector/vector.mdl", &[Given, Reset], SELECT),
    ("test/sdeverywhere/models/vector/vector.xmile", &[Given, Reset], SELECT),
    ("test/sdeverywhere/models/vector_simple/vector_simple.mdl", &[Stop, Given, Reset, Own, Edit], SELECT),
    ("test/test-models/samples/Population/Subscripted Population Model.mdl", &[OnlyNew], ORDER),
    ("test/test-models/tests/allocate_available/test_allocate_available.mdl", &[Stop, Given, Reset, Own], ALLOCATE),
    ("test/test-models/tests/allocate_by_priority/test_allocate_by_priority.mdl", &[Stop, Given, Reset, Own], ALLOCATE),
    ("test/test-models/tests/arguments/test_arguments.mdl", &[OnlyNew], ORDER),
    ("test/test-models/tests/arguments/test_arguments.xmile", &[OnlyNew], ORDER),
    ("test/test-models/tests/conditional_subscripts/test_conditional_subscripts.mdl", &[Stop, Given, Reset, Own], PART_PLACE),
    ("test/test-models/tests/delay_fixed/test_delay_fixed.mdl", &[OnlyNew], DELAY_FIXED),
    ("test/test-models/tests/delay_numeric_error/test_delay_numeric_error.mdl", &[OnlyNew], ORDER),
    ("test/test-models/tests/delay_pipeline/test_pipeline_delays.mdl", &[OnlyNew], DELAY_FIXED),
    ("test/test-models/tests/delay_pipeline/test_pipeline_delays.xmile", &[OnlyNew], DELAY_FIXED),
    ("test/test-models/tests/delay_xmile/test_delay_xmile.xmile", &[OnlyNew], DELAY_FIXED),
    ("test/test-models/tests/forecast/test_forecast.mdl", &[OnlyNew], New("FORECAST")),
    ("test/test-models/tests/game/test_game.mdl", &[OnlyNew], New("GAME")),
    ("test/test-models/tests/power/power.mdl", &[OnlyNew], New("POWER")),
    ("test/test-models/tests/subscript_aggregation/test_subscript_aggregation.mdl", &[OnlyNew], New("PROD")),
    ("test/test-models/tests/subscript_definition/test_subscript_definition.mdl", &[Stop, Given, Reset, Own], PART_PLACE),
    ("test/test-models/tests/subscript_logicals/test_subscript_logicals.mdl", &[Stop, Given, Reset, Own], PART_PLACE),
    ("test/test-models/tests/subscript_switching/subscript_switching.mdl", &[OnlyNew], New("one array read over another dimension that has its elements")),
    ("test/test-models/tests/subscript_switching/subscript_switching.xmile", &[OnlyNew], New("one array read over another dimension that has its elements")),
    ("test/test-models/tests/subscripted_delays/test_subscripted_delays.mdl", &[OnlyNew], ORDER),
    ("test/test-models/tests/subscripted_delays/test_subscripted_delays.xmile", &[OnlyNew], ORDER),
    ("test/test-models/tests/subscripted_trig/test_subscripted_trig.mdl", &[OnlyNew], New("COSH")),
    ("test/test-models/tests/vector_select/test_vector_select.mdl", &[Stop, Given, Reset, Own], SELECT),
];

/// A corpus model, with the data files beside it; `None` for a file no reader
/// reads.
fn open(path: &str) -> Option<Project> {
    let file = PathBuf::from("../..").join(path);
    let bytes = std::fs::read(&file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    if path.ends_with(".txt") {
        let model = simlin_formats::systems::parse(&text).ok()?;
        simlin_formats::systems::translate::translate(&model, 5).ok()
    } else if path.to_lowercase().ends_with(".mdl") {
        let provider = FilesystemDataProvider::new(file.parent()?);
        simlin_formats::open_vensim_with_data(&text, Some(&provider)).ok()
    } else {
        simlin_formats::open_xmile(&mut text.as_bytes()).ok()
    }
}

/// Holds models to the list, and says how many ran on both engines.
fn sweep(paths: &[String]) -> usize {
    let mut both = 0;
    let mut wrong = Vec::new();
    for path in paths {
        let Some(project) = open(path) else { continue };
        // One engine alone runs these, whoever asks.
        if is_special(&project) {
            continue;
        }
        let (found, ran) = compare(&project);
        both += usize::from(ran);
        let listed = EXPECTED.iter().find(|row| row.0 == path);
        let parts: Vec<Part> = found.iter().map(|f| f.0).collect();
        if parts != listed.map_or(&[][..], |row| row.1) {
            wrong.push(format!(
                "{path}: listed {listed:?}, and differs in {found:#?}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} models:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    both
}

/// Modules, arrays, tables, delays, a macro, the systems format, and one of
/// each kind that is listed.
#[test]
fn a_few_models_are_the_same_on_both_engines() {
    let paths = [
        "test/test-models/samples/teacup/teacup.xmile",
        "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
        "test/test-models/samples/SIR/SIR.mdl",
        "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
        "test/test-models/tests/lookups_inline/test_lookups_inline.mdl",
        "test/test-models/tests/macro_multi_expression/test_macro_multi_expression.mdl",
        "test/test-models/tests/delay_fixed/test_delay_fixed.mdl",
        "test/test-models/tests/subscript_logicals/test_subscript_logicals.mdl",
        "test/ltm_dynamic_range_unsupported/model.stmx",
        "test/systems-format/hiring.txt",
    ];
    for path in paths {
        assert!(PathBuf::from("../..").join(path).exists(), "{path}");
    }
    assert_eq!(sweep(&paths.map(String::from)), 8);
}

#[test]
#[ignore = "every corpus model on both engines; run under the gates profile"]
fn every_corpus_model_is_the_same_on_both_engines_or_is_listed() {
    let mut paths = corpus();
    let systems = std::fs::read_dir("../../test/systems-format").expect("the systems models");
    let systems = systems
        .flatten()
        .map(|e| format!("test/systems-format/{}", e.file_name().to_string_lossy()));
    paths.extend(systems.filter(|p| p.ends_with(".txt")));
    for (path, ..) in EXPECTED {
        assert!(
            paths.iter().any(|p| p == path),
            "{path} is listed and not there"
        );
    }
    let both = sweep(&paths);
    // Fewer means that the walk or a reader broke, and that this checks
    // nothing.
    assert!(both >= 400, "{both} models ran on both engines");
}

/// Whether a row is about an equation, whose errors are for the engine that
/// runs the model to judge.
fn is_equation_error(d: &Diagnostic) -> bool {
    use DiagnosticCategory::{Assembly, Equation, Model};
    d.severity == DiagnosticSeverity::Error
        && !d.model.is_empty()
        && matches!(d.category(), Equation | Model | Assembly)
}

/// The errors that simlin-compiler alone finds in the corpus: the file, the
/// variable, and a part of what is said.
const ONLY_NEW_SAYS: &[(&str, &str, &str)] = &[
    (
        "test/ai-information/WithModulesAndArrays.stmx",
        "z in module",
        "'module_1' is a module",
    ),
    (
        "test/ltm_dynamic_range_unsupported/model.stmx",
        "total",
        "a range whose ends change",
    ),
];

#[test]
#[ignore = "every corpus model checked by both compilers; run under the gates profile"]
fn what_is_said_of_every_corpus_model() {
    let mut added = Vec::new();
    let (mut kept, mut dropped) = (0, 0);
    for path in corpus() {
        let Some(project) = open(&path) else { continue };
        let main = project
            .default_model()
            .map_or("main", |m| &m.name)
            .to_string();
        let mut db = SimlinDb::default();
        let source = sync_from_datamodel_incremental(&mut db, &project, None).project;
        let told = collect_all_diagnostics(&db, source, LtmOverlay::Off);
        let checked =
            Compilation::new(&project, &main).check(&mut db, source, &project, LtmOverlay::Off);
        let said = checked.diagnostics;
        if is_special(&project) {
            assert_eq!(told, said, "{path}: the bytecode VM runs it");
            continue;
        }
        // The warnings, the units and the project's own rows are as they were.
        let rest = |all: &[Diagnostic]| -> Vec<Diagnostic> {
            all.iter()
                .filter(|d| !is_equation_error(d))
                .cloned()
                .collect()
        };
        assert_eq!(rest(&told), rest(&said), "{path}");
        let errors: Vec<&Diagnostic> = said.iter().filter(|d| is_equation_error(d)).collect();
        let told: Vec<&Diagnostic> = told.iter().filter(|d| is_equation_error(d)).collect();
        for d in errors.iter().filter(|d| !told.contains(d)) {
            let reason = d.reason().unwrap_or_default().to_string();
            added.push((path.clone(), d.variable.clone().unwrap_or_default(), reason));
        }
        kept += told.iter().filter(|d| errors.contains(d)).count();
        dropped += told.iter().filter(|d| !errors.contains(d)).count();
        match checked.simulation {
            Ok(_) => assert!(
                errors.iter().all(|d| d.model != main),
                "{path}: {errors:#?}"
            ),
            Err(error) => assert!(
                !errors.is_empty() || error.details.is_some(),
                "{path} is refused and nothing says why: {error:?}"
            ),
        }
    }
    println!("{kept} errors kept, {dropped} dropped");
    let expected = |row: &(String, String, String)| {
        ONLY_NEW_SAYS
            .iter()
            .any(|e| (e.0, e.1) == (&row.0, &row.1) && row.2.contains(e.2))
    };
    assert!(
        added.iter().all(expected) && added.len() == ONLY_NEW_SAYS.len(),
        "{added:#?}"
    );
    // The point of it: today's compiler's word on what only it lacks is gone.
    assert!(dropped > 50, "{dropped} dropped");
}
