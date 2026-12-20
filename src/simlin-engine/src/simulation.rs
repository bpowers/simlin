// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A model compiled to run, and a run of it: what a host simulates with.
//!
//! [`simlin_compiler`] does the work, on a project of its own form
//! ([`crate::project`]). What a run gives here has the names and the columns that
//! the hosts have, and what is wrong is said in their words ([`crate::findings`]).
//!
//! Where a host is WebAssembly it can have code of a model's equations work out
//! the steps of a run ([`crate::wasm`]), which gives the same numbers in less time.
//!
//! A run is made in one way whether anyone will ask for its loops or not, and
//! [`crate::loops`] works them out when they are asked for.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use simlin_base::common::{Canonical, Error, ErrorCode, ErrorKind, Ident, IdentMap, Result};
use simlin_base::datamodel;
use simlin_base::results::{Method, Results, Specs};
use simlin_base::sim_err;
use simlin_compiler::Finding;
use simlin_compiler::{Meanings, Reads};

use crate::diagnostic::Diagnostic;
use crate::{findings, loops, project, units};

/// A model that is ready to run, any number of times. A clone shares it.
#[derive(Clone, Debug)]
pub struct Simulation {
    specs: Specs,
    pub(crate) program: Arc<Program>,
}

/// What simlin-compiler makes of a model, with its values as columns.
#[derive(Debug)]
pub(crate) struct Program {
    compiled: Arc<simlin_compiler::Compiled>,
    /// The column of each value by its name, and the place of each column in a
    /// run's memory. The first column is the clock's time (`TIME_OFF`), which
    /// has no name where the model has a variable of that name.
    columns: IdentMap<Ident<Canonical>, usize>,
    pub(crate) places: Vec<u32>,
    /// The names that the model gives loops, and the loops of its structure once
    /// they were asked for.
    pub(crate) given_names: loops::GivenNames,
    pub(crate) structure: OnceLock<Option<Arc<loops::Named>>>,
}

impl Program {
    fn new(compiled: simlin_compiler::Compiled, given_names: loops::GivenNames) -> Program {
        const TIME: u32 = simlin_compiler::Compiled::TIME;
        let values = compiled.values();
        let mut places = Vec::with_capacity(values.len() + 1);
        if values.first().is_none_or(|v| v.1 != TIME) {
            places.push(TIME);
        }
        let first = places.len();
        places.extend(values.iter().map(|v| v.1));
        let columns = values.into_iter().zip(first..);
        Program {
            columns: columns
                .map(|((name, _), column)| (Ident::from_unchecked(name), column))
                .collect(),
            places,
            compiled: Arc::new(compiled),
            given_names,
            structure: OnceLock::new(),
        }
    }
}

/// What a model of a project comes to, and what there is to say of the project.
///
/// It is all in the contents of the project, so a host that asks more than once
/// can keep it for as long as those stay as they are. A clone shares it.
#[derive(Clone, Debug)]
pub struct Compilation {
    /// The model that runs, by the name it was asked for.
    pub(crate) main: String,
    made: Result<Simulation>,
    said: Arc<Said>,
}

/// What there is to say of a project, put into the host's words when it is
/// asked for.
#[derive(Debug, Default)]
struct Said {
    found: Vec<Finding>,
    /// What there is to say of its units.
    units: Vec<Finding>,
    all: OnceLock<Vec<Diagnostic>>,
}

impl Compilation {
    /// Compiles the model `main` of a project.
    pub fn new(project: &datamodel::Project, main: &str) -> Compilation {
        let checked = simlin_compiler::check(&project::project(project, main));
        let made = match checked.compiled {
            Ok(compiled) => Ok(Simulation::of(project, main, compiled)),
            Err(findings) => Err(refusal(main, &findings)),
        };
        Compilation {
            main: main.to_string(),
            made,
            said: Arc::new(Said {
                found: checked.findings,
                units: checked.units,
                all: OnceLock::new(),
            }),
        }
    }

    /// The simulation, or why there is none.
    pub fn simulation(&self) -> Result<Simulation> {
        self.made.clone()
    }

    /// Why the model does not run, its clock and its size included, if it does
    /// not.
    pub fn refusal(&self) -> Option<Error> {
        match &self.made {
            Ok(simulation) => simulation.run().err(),
            Err(error) => Some(error.clone()),
        }
    }

    /// Everything there is to say of the project it is of, which is `project`.
    pub fn diagnostics(&self, project: &datamodel::Project) -> &[Diagnostic] {
        self.said.all.get_or_init(|| {
            let specs = findings::of_specs(project);
            let Said { found, units, .. } = &*self.said;
            if found.is_empty() && units.is_empty() {
                return specs;
            }
            let given = project::project(project, "");
            let units = units.iter().map(|f| units::diagnostic(&given, f)).collect();
            let found = findings::of_findings(project, &given, found);
            in_order(units, specs, found)
        })
    }
}

/// What there is to say of a project's units, of its specs and of its models, as
/// one list: the units that it declares come first, and those of its models
/// last.
fn in_order(
    mut units: Vec<Diagnostic>,
    specs: Vec<Diagnostic>,
    rest: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    let of_model = units.iter().position(|d| !d.model.is_empty());
    let of_models = units.split_off(of_model.unwrap_or(units.len()));
    let all = [units, specs, rest, of_models];
    all.into_iter().flatten().collect()
}

/// What each variable of a model reads, by its canonical name: the names of that
/// model that its texts have, of an equation that is wrong too, a stock's flows,
/// what a module is connected to, and what the options of a conveyor and of its
/// leaks name. `None` for a model that there is none of.
pub fn reads(project: &datamodel::Project, model: &str) -> Option<BTreeMap<String, Reads>> {
    let model = project.get_model(model)?;
    let name = datamodel::canonical_model_name(&model.name);
    let all = simlin_compiler::reads(&project::project(project, &name), &name)?;
    let names = model.variables.iter().map(|v| v.get_ident());
    let names = names.map(|n| simlin_base::canonicalize(n).into_owned());
    Some(names.zip(all).collect())
}

/// What the equations of a model's variables come to, one that does not run too: for
/// a host that has to know whether two spellings of an equation are the same.
/// `None` for a model that there is none of.
pub fn meanings(project: &datamodel::Project, model: &str) -> Option<Meanings> {
    Meanings::new(&project::project(project, model), model)
}

/// What there is to say of the loops of a project, for a host that was asked for
/// them: which name is of no loop.
pub fn loop_advice(project: &datamodel::Project) -> Vec<Diagnostic> {
    loops::names_of_nothing(project)
}

/// Everything there is to say of a project, for a host that runs its default
/// model.
pub fn diagnostics(project: &datamodel::Project) -> Vec<Diagnostic> {
    let main = project.default_model_name();
    Compilation::new(project, main)
        .diagnostics(project)
        .to_vec()
}

impl Simulation {
    /// Compiles the model `main` of a project.
    pub fn compile(project: &datamodel::Project, main: &str) -> Result<Simulation> {
        match simlin_compiler::compile(&project::project(project, main)) {
            Ok(compiled) => Ok(Self::of(project, main, compiled)),
            Err(findings) => Err(refusal(main, &findings)),
        }
    }

    fn of(
        project: &datamodel::Project,
        main: &str,
        compiled: simlin_compiler::Compiled,
    ) -> Simulation {
        // A model may have specs of its own.
        let main = datamodel::canonical_model_name(main);
        let model = project
            .models
            .iter()
            .rfind(|m| datamodel::canonical_model_name(&m.name) == main);
        let specs = model.and_then(|m| m.sim_specs.as_ref());
        Simulation {
            specs: Specs::from(specs.unwrap_or(&project.sim_specs)),
            program: Arc::new(Program::new(compiled, loops::given_names(project, &main))),
        }
    }

    /// The specs the model has, which [`Simulation::run`] runs under.
    pub fn specs(&self) -> &Specs {
        &self.specs
    }

    /// Whether the other is a clone of this one, from one compile.
    pub fn shares(&self, other: &Simulation) -> bool {
        Arc::ptr_eq(&self.program, &other.program)
    }

    /// How many numbers a row of its results has.
    pub fn row_len(&self) -> usize {
        self.program.places.len()
    }

    /// The column of a value in its results, which every other call that takes
    /// a column means.
    pub fn column(&self, name: &Ident<Canonical>) -> Option<usize> {
        self.program.columns.get(name).copied()
    }

    /// Whether a run may be given another value for a column: only a number
    /// that is written in the model can be.
    pub fn is_settable(&self, column: usize) -> bool {
        let place = self.program.places.get(column);
        place.is_some_and(|&place| self.program.compiled.is_number(place))
    }

    /// A run under the model's own specs, at its start.
    pub fn run(&self) -> Result<Run> {
        self.run_under(self.specs.clone())
    }

    /// A run under `specs`.
    pub fn run_under(&self, specs: Specs) -> Result<Run> {
        if let Some(reason) = specs.refusal() {
            return sim_err!(BadSimSpecs, reason.to_string());
        }
        let clock = simlin_compiler::Specs {
            start: specs.start,
            stop: specs.stop,
            dt: specs.dt,
            save: specs.save_step,
            method: match specs.method {
                Method::Euler => simlin_compiler::Method::Euler,
                Method::RungeKutta2 => simlin_compiler::Method::RungeKutta2,
                Method::RungeKutta4 => simlin_compiler::Method::RungeKutta4,
            },
        };
        let run = simlin_compiler::Run::new(self.program.compiled.clone(), clock)
            .map_err(|finding| in_words(&finding))?;
        Ok(Run {
            specs,
            run,
            program: self.program.clone(),
        })
    }
}

/// A run of the model `main` of a project, for a caller that makes one.
pub fn build_sim(project: &datamodel::Project, main: &str) -> Result<Run> {
    Simulation::compile(project, main)?.run()
}

/// A run of a [`Simulation`], which can stop at any step, be read and given
/// other numbers, and go on.
///
/// Its clock is counted in steps ([`Specs`]), and rests at a step that it has
/// not taken: its stocks as the last step left them, everything else worked out
/// from those. After the last step that is one step past the stop time.
#[derive(Clone, Debug)]
pub struct Run {
    specs: Specs,
    run: simlin_compiler::Run,
    program: Arc<Program>,
}

impl Run {
    pub fn specs(&self) -> &Specs {
        &self.specs
    }

    /// The run that simlin-compiler makes, for a host that has it make a step by
    /// generated code ([`crate::wasm`]).
    pub fn inner(&mut self) -> &mut simlin_compiler::Run {
        &mut self.run
    }

    /// Takes every step up to the one at the stop time.
    pub fn run_to_end(&mut self) -> Result<()> {
        self.run_until_step(f64::INFINITY)
    }

    /// Takes every step at or before `time`: a value set after it holds from
    /// the next one. A time that is not a number is the end.
    pub fn run_to(&mut self, time: f64) -> Result<()> {
        let step = self.specs.step_at_or_before(time) + 1.0;
        self.run_until_step(if step.is_nan() { f64::INFINITY } else { step })
    }

    /// Takes every step before `time`: a value set after it holds from the
    /// first step at or after `time`, the one an equation's `TIME >= time`
    /// first holds at by Euler's method.
    pub fn run_until(&mut self, time: f64) -> Result<()> {
        self.run_until_step(self.specs.step_at_or_after(time))
    }

    /// Takes every step before step `step`, a count of steps: where the clock's
    /// last place is coarser than a DT two steps can have one time, and only a
    /// count tells them apart.
    pub fn run_until_step(&mut self, step: f64) -> Result<()> {
        self.run.to_step(step).map_err(|f| in_words(&f))
    }

    /// Works out the values at the start, if the run is still before it.
    pub fn run_initials(&mut self) -> Result<()> {
        self.run.start().map_err(|f| in_words(&f))
    }

    /// Goes back to before the start. The values set stay.
    pub fn reset(&mut self) {
        self.run.reset()
    }

    /// Gives a number that is written in the model another value, in this run
    /// from the next step on and after every [`Run::reset`], and says which
    /// column it is.
    pub fn set_value(&mut self, name: &Ident<Canonical>, value: f64) -> Result<usize> {
        let Some(column) = self.column(name) else {
            let message = format!("there is no variable named '{name}' to set");
            return sim_err!(DoesNotExist, message);
        };
        if !self.run.set(self.program.places[column], value) {
            return not_settable(&format!("'{name}'"));
        }
        Ok(column)
    }

    /// [`Run::set_value`] of a column.
    pub fn set_column(&mut self, column: usize, value: f64) -> Result<()> {
        match self.program.places.get(column) {
            Some(&place) if self.run.set(place, value) => Ok(()),
            _ => not_settable(&format!("column {column}")),
        }
    }

    /// Takes back every value set, from the next step on.
    pub fn clear_values(&mut self) {
        self.run.clear()
    }

    /// The column of a value, as [`Simulation::column`].
    pub fn column(&self, name: &Ident<Canonical>) -> Option<usize> {
        self.program.columns.get(name).copied()
    }

    /// How many rows it has saved so far.
    pub fn rows(&self) -> usize {
        self.run.rows()
    }

    /// The names of its values, in no order.
    pub fn names(&self) -> Vec<String> {
        self.program.columns.keys().map(|k| k.to_string()).collect()
    }

    /// A value where the run rests, which has to have started
    /// ([`Run::run_initials`]).
    pub fn value(&self, column: usize) -> f64 {
        self.run.value(self.program.places[column])
    }

    /// A value at each saved step so far. After [`Run::run_initials`] alone
    /// that is the value at the start.
    pub fn series(&self, name: &Ident<Canonical>) -> Option<Vec<f64>> {
        let place = self.program.places[self.column(name)?];
        if self.run.rows() == 0 {
            let at_start = self.run.is_started().then(|| self.run.value(place));
            return Some(at_start.into_iter().collect());
        }
        Some(self.run.series(place).collect())
    }

    /// What it was made from, for the loops of it ([`simlin_compiler::loops`]).
    pub fn history(&self) -> simlin_compiler::History {
        self.run.history()
    }

    /// Whether it has been run at all, as far as it came.
    pub fn is_begun(&self) -> bool {
        self.run.is_started() || self.run.stopped().is_some()
    }

    /// The rows it has saved.
    pub fn into_results(self) -> Results {
        let places = &self.program.places;
        Results {
            offsets: self.program.columns.clone(),
            data: self.run.saved_at(places).into_boxed_slice(),
            step_size: places.len(),
            step_count: self.run.rows(),
            specs: self.specs,
            is_vensim: false,
        }
    }
}

fn not_settable<T>(what: &str) -> Result<T> {
    let message = format!("cannot set value of {what}: not a simple constant");
    sim_err!(BadOverride, message)
}

/// Why a model that simlin-compiler refuses does not compile, as one error.
///
/// Each finding has a diagnostic of its own ([`diagnostics`]), of which this is
/// a summary, by the code that says so: a host that lists them leaves it out.
/// The first few variables have what is wrong with them, by the first thing that
/// is, and the others are named.
fn refusal(main: &str, findings: &[Finding]) -> Error {
    let main = datamodel::canonical_model_name(main);
    let whose = |f: &Finding| match &f.variable {
        Some(variable) if datamodel::canonical_model_name(&f.model) != main => {
            Some(format!("{variable} in the model '{}'", f.model))
        }
        variable => variable.clone(),
    };
    let mut named = BTreeSet::new();
    let (mut all, mut rest) = (Vec::new(), Vec::new());
    for f in findings.iter().filter(|f| !f.kind.is_warning()) {
        let whose = whose(f);
        // What is of no variable is of the project, and each is another thing.
        if whose
            .as_ref()
            .is_some_and(|name| !named.insert(name.clone()))
        {
            continue;
        }
        match whose {
            Some(name) if all.len() < 3 => all.push(format!("{name}: {}", f.message)),
            Some(name) => rest.push(name),
            None => all.push(f.message.clone()),
        }
    }
    if !rest.is_empty() {
        all.push(format!("and also in {}", rest.join(", ")));
    }
    let details = Some(all.join("; "));
    Error::new(ErrorKind::Simulation, ErrorCode::NotSimulatable, details)
}

/// One finding as an error, by its kind.
pub(crate) fn in_words(finding: &Finding) -> Error {
    let details = match &finding.variable {
        Some(variable) => format!("{variable}: {}", finding.message),
        None => finding.message.clone(),
    };
    Error::new(ErrorKind::Simulation, code(finding.kind), Some(details))
}

/// The code of a kind of finding.
pub(crate) fn code(kind: simlin_compiler::FindingKind) -> ErrorCode {
    use simlin_compiler::FindingKind;
    match kind {
        FindingKind::Syntax => ErrorCode::UnrecognizedToken,
        FindingKind::Unfinished => ErrorCode::UnrecognizedEof,
        FindingKind::UnknownVariable => ErrorCode::UnknownDependency,
        FindingKind::UnknownFunction => ErrorCode::UnknownBuiltin,
        FindingKind::UnknownDimension => ErrorCode::BadDimensionName,
        FindingKind::UnknownModel => ErrorCode::BadModelName,
        FindingKind::Duplicate => ErrorCode::DuplicateVariable,
        FindingKind::NoEquation => ErrorCode::EmptyEquation,
        FindingKind::Arguments => ErrorCode::BadBuiltinArgs,
        FindingKind::Dimensions => ErrorCode::MismatchedDimensions,
        FindingKind::Subscript => ErrorCode::SubscriptOutOfRange,
        FindingKind::Circle => ErrorCode::CircularDependency,
        FindingKind::Table | FindingKind::NoPoints => ErrorCode::BadTable,
        FindingKind::PastEnd => ErrorCode::SubscriptOutOfRange,
        FindingKind::OneValue => ErrorCode::ArrayFunctionOfOneValue,
        FindingKind::NoPort => ErrorCode::BadModuleInputDst,
        FindingKind::RepeatedFlow => ErrorCode::RepeatedStockFlow,
        FindingKind::NoElement => ErrorCode::UnknownElementSubscript,
        FindingKind::NoElementEquation => ErrorCode::MissingElementEquation,
        FindingKind::Unwritten => ErrorCode::UnfilledEquation,
        FindingKind::Clock => ErrorCode::BadSimSpecs,
        FindingKind::UnitText => ErrorCode::UnitDefinitionErrors,
        FindingKind::DuplicateUnit => ErrorCode::DuplicateUnit,
        FindingKind::Units => ErrorCode::UnitMismatch,
        FindingKind::Stopped => ErrorCode::RunStopped,
        FindingKind::TooManyLeaks => ErrorCode::ConveyorLeakFractionsExceedOne,
        FindingKind::LeakFraction => ErrorCode::ConveyorLeakFractionOutsideRange,
        FindingKind::NotRun => ErrorCode::NotSimulated,
        FindingKind::TooLarge | FindingKind::Unsupported | FindingKind::Conveyor => {
            ErrorCode::NotSimulatable
        }
    }
}

#[cfg(test)]
#[path = "simulation_tests.rs"]
mod tests;
