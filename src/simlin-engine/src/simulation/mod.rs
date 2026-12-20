// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A model compiled to run, and a run of it: what a host simulates with,
//! whichever of the two engines does the work.
//!
//! **Which engine runs a model:** [`simlin_compiler`] runs every model, except
//! that the bytecode VM runs one with a conveyor or a queue
//! ([`runs_on_bytecode`]).
//!
//! There is no setting and no second try: a model that simlin-compiler refuses
//! is refused, for WebAssembly too. A caller that needs the bytecode itself asks
//! for it by its own name ([`bytecode`]): the code generator that makes
//! WebAssembly of it, which is all that has a use for a database. Everything
//! else is in the contents of the project alone.
//!
//! A run is made in one way whether anyone will ask for its loops or not, and
//! [`loops`] works them out when they are asked for.

mod findings;
mod key;
pub mod loops;
mod project;
#[cfg(test)]
mod tests;
pub mod units;
#[cfg(test)]
mod units_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use simlin_base::common::{Canonical, Error, ErrorCode, ErrorKind, Ident, IdentMap, Result};
use simlin_base::datamodel;
use simlin_base::results::{Method, Results, Specs};
use simlin_base::sim_err;
use simlin_compiler::Finding;
pub use simlin_compiler::{Read, Reads};

use crate::db::{LtmOverlay, SimlinDb, SourceProject};
use crate::diagnostic::Diagnostic;
use crate::queue_compile::SimBuild;
use crate::vm::Vm;

pub use key::key;

/// Whether the bytecode VM runs a model, and not simlin-compiler: it does where
/// any model of the project has a conveyor, a queue or a queue's overflow.
///
/// That it is any model, and not only the one that runs, is since one in
/// another model is an error that the bytecode compiler words
/// (`ConveyorInSubmodelUnsupported` and its like).
pub fn runs_on_bytecode(project: &datamodel::Project) -> bool {
    let is_special = |v: &datamodel::Variable| match v {
        datamodel::Variable::Stock(s) => s.compat.conveyor.is_some() || s.compat.queue.is_some(),
        datamodel::Variable::Flow(f) => f.compat.overflow,
        datamodel::Variable::Aux(_) | datamodel::Variable::Module(_) => false,
    };
    let mut models = project.models.iter();
    models.any(|m| m.variables.iter().any(is_special))
}

/// The bytecode of the model `main` of a project, which `db` holds as `source`,
/// with loop scores if `overlay` asks for them; or why there is none, which is
/// simlin-compiler's to say where it can run the model.
pub fn bytecode(
    db: &mut SimlinDb,
    source: SourceProject,
    project: &datamodel::Project,
    main: &str,
    overlay: LtmOverlay,
) -> Result<SimBuild> {
    if !runs_on_bytecode(project) {
        Simulation::compile(project, main)?;
    }
    crate::queue_compile::compile_sim(db, source, project, main, overlay)
}

/// A model that is ready to run, any number of times. A clone shares it.
#[derive(Clone, Debug)]
pub struct Simulation {
    specs: Specs,
    program: Program,
}

#[derive(Clone, Debug)]
enum Program {
    Arrays(Arc<Arrays>),
    Bytecode(Arc<SimBuild>),
}

/// What simlin-compiler makes of a model, with its values as columns.
#[derive(Debug)]
struct Arrays {
    compiled: Arc<simlin_compiler::Compiled>,
    /// The column of each value by its name, and the place of each column in a
    /// run's memory. The first column is the clock's time (`TIME_OFF`), which
    /// has no name where the model has a variable of that name.
    columns: IdentMap<Ident<Canonical>, usize>,
    places: Vec<u32>,
    /// The names that the model gives loops, and the loops of its structure once
    /// they were asked for.
    given_names: loops::GivenNames,
    structure: OnceLock<Option<Arc<loops::Named>>>,
}

impl Arrays {
    fn new(compiled: simlin_compiler::Compiled, given_names: loops::GivenNames) -> Arrays {
        const TIME: u32 = simlin_compiler::Compiled::TIME;
        let values = compiled.values();
        let mut places = Vec::with_capacity(values.len() + 1);
        if values.first().is_none_or(|v| v.1 != TIME) {
            places.push(TIME);
        }
        let first = places.len();
        places.extend(values.iter().map(|v| v.1));
        let columns = values.into_iter().zip(first..);
        Arrays {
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
    main: String,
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
        if runs_on_bytecode(project) {
            let mut db = SimlinDb::default();
            let source = db.sync(project);
            let rest = crate::db::collect_diagnostics_but_units(&db, source, LtmOverlay::Off);
            let all = in_order(units::check(project), rest, Vec::new());
            let made =
                crate::queue_compile::compile_sim(&mut db, source, project, main, LtmOverlay::Off);
            return Compilation {
                main: main.to_string(),
                made: made.map(Simulation::of_bytecode),
                said: Arc::new(Said {
                    all: OnceLock::from(all),
                    ..Said::default()
                }),
            };
        }
        let checked = simlin_compiler::check(&project::project(project, main));
        let made = match checked.compiled {
            Ok(compiled) => Ok(Simulation::of_arrays(project, main, compiled)),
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
/// and what a module is connected to. What a conveyor's options name is not among
/// it. `None` for a model that there is none of.
pub fn reads(project: &datamodel::Project, model: &str) -> Option<BTreeMap<String, Reads>> {
    let model = project.get_model(model)?;
    let name = datamodel::canonical_model_name(&model.name);
    let all = simlin_compiler::reads(&project::project(project, &name), &name)?;
    let names = model.variables.iter().map(|v| v.get_ident());
    let names = names.map(|n| simlin_base::canonicalize(n).into_owned());
    Some(names.zip(all).collect())
}

/// What there is to say of the loops of a project, for a host that was asked for
/// them: which stock keeps a model's from having scores, and which name is of no
/// loop.
pub fn loop_advice(project: &datamodel::Project) -> Vec<Diagnostic> {
    let mut all = Vec::new();
    if runs_on_bytecode(project) {
        let db = &mut SimlinDb::default();
        let source = db.sync(project);
        all = crate::db::collect_diagnostics_but_units(db, source, LtmOverlay::On);
        let of_loops = [ErrorCode::ConveyorLtmDegraded, ErrorCode::QueueLtmDegraded];
        all.retain(|d| of_loops.contains(&d.code()));
    }
    all.extend(loops::names_of_nothing(project));
    all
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
        if runs_on_bytecode(project) {
            let mut db = SimlinDb::default();
            let source = db.sync(project);
            let off = LtmOverlay::Off;
            let build = crate::queue_compile::compile_sim(&mut db, source, project, main, off)?;
            return Ok(Self::of_bytecode(build));
        }
        match simlin_compiler::compile(&project::project(project, main)) {
            Ok(compiled) => Ok(Self::of_arrays(project, main, compiled)),
            Err(findings) => Err(refusal(main, &findings)),
        }
    }

    /// The model on the bytecode VM whether or not that is what runs it, with
    /// the loop scores that the bytecode compiler writes into its runs if
    /// `overlay` asks for them: what simlin-compiler and its loops are held to.
    pub fn on_bytecode(
        db: &mut SimlinDb,
        source: SourceProject,
        project: &datamodel::Project,
        main: &str,
        overlay: LtmOverlay,
    ) -> Result<Simulation> {
        bytecode(db, source, project, main, overlay).map(Self::of_bytecode)
    }

    fn of_bytecode(build: SimBuild) -> Simulation {
        Simulation {
            specs: build.compiled.specs.clone(),
            program: Program::Bytecode(Arc::new(build)),
        }
    }

    fn of_arrays(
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
            program: Program::Arrays(Arc::new(Arrays::new(
                compiled,
                loops::given_names(project, &main),
            ))),
        }
    }

    /// The specs the model has, which [`Simulation::run`] runs under.
    pub fn specs(&self) -> &Specs {
        &self.specs
    }

    /// Whether it can run under other specs than the model's. One with a
    /// conveyor or a queue cannot: what it is made into depends on them.
    pub fn takes_other_specs(&self) -> bool {
        match &self.program {
            Program::Arrays(_) => true,
            Program::Bytecode(build) => !build.special,
        }
    }

    /// Whether the other is a clone of this one, from one compile.
    pub fn shares(&self, other: &Simulation) -> bool {
        match (&self.program, &other.program) {
            (Program::Arrays(a), Program::Arrays(b)) => Arc::ptr_eq(a, b),
            (Program::Bytecode(a), Program::Bytecode(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Whether the loops of its runs have scores ([`loops`]).
    pub fn has_loop_scores(&self) -> bool {
        matches!(&self.program, Program::Arrays(_))
    }

    /// The bytecode, where the VM runs it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn bytecode(&self) -> Option<&Arc<crate::vm::CompiledSimulation>> {
        match &self.program {
            Program::Arrays(_) => None,
            Program::Bytecode(build) => Some(&build.compiled),
        }
    }

    /// How many numbers a row of its results has.
    pub fn row_len(&self) -> usize {
        match &self.program {
            Program::Arrays(a) => a.places.len(),
            Program::Bytecode(build) => build.compiled.n_slots(),
        }
    }

    /// The column of a value in its results, which every other call that takes
    /// a column means.
    pub fn column(&self, name: &Ident<Canonical>) -> Option<usize> {
        match &self.program {
            Program::Arrays(a) => a.columns.get(name).copied(),
            Program::Bytecode(build) => build.compiled.get_offset(name),
        }
    }

    /// Whether a run may be given another value for a column: only a number
    /// that is written in the model can be.
    pub fn is_settable(&self, column: usize) -> bool {
        match &self.program {
            Program::Arrays(a) => {
                let place = a.places.get(column);
                place.is_some_and(|&place| a.compiled.is_number(place))
            }
            Program::Bytecode(build) => build.compiled.is_overridable_offset(
                &build.conveyor_plans,
                &build.queue_plans,
                column,
            ),
        }
    }

    /// A run under the model's own specs, at its start.
    pub fn run(&self) -> Result<Run> {
        self.run_under(self.specs.clone())
    }

    /// A run under `specs`, which the model has to take
    /// ([`Simulation::takes_other_specs`]).
    pub fn run_under(&self, specs: Specs) -> Result<Run> {
        let machine = match &self.program {
            Program::Arrays(arrays) => {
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
                let run = simlin_compiler::Run::new(arrays.compiled.clone(), clock)
                    .map_err(|finding| in_words(&finding))?;
                Machine::Arrays {
                    run: Box::new(run),
                    arrays: arrays.clone(),
                }
            }
            Program::Bytecode(build) => {
                let mut vm = Vm::with_specs(build.compiled.clone(), specs.clone())?;
                if build.special {
                    vm.set_conveyor_plans(build.conveyor_plans.clone());
                    vm.set_queue_plans(build.queue_plans.clone());
                }
                Machine::Bytecode(Box::new(vm))
            }
        };
        Ok(Run { specs, machine })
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
    machine: Machine,
}

#[derive(Clone, Debug)]
enum Machine {
    Arrays {
        run: Box<simlin_compiler::Run>,
        arrays: Arc<Arrays>,
    },
    Bytecode(Box<Vm>),
}

impl Run {
    pub fn specs(&self) -> &Specs {
        &self.specs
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
        match &mut self.machine {
            Machine::Arrays { run, .. } => run.to_step(step).map_err(|f| in_words(&f)),
            Machine::Bytecode(vm) => vm.run_until_step(step),
        }
    }

    /// Works out the values at the start, if the run is still before it.
    pub fn run_initials(&mut self) -> Result<()> {
        match &mut self.machine {
            Machine::Arrays { run, .. } => run.start().map_err(|f| in_words(&f)),
            Machine::Bytecode(vm) => vm.run_initials(),
        }
    }

    /// Goes back to before the start. The values set stay.
    pub fn reset(&mut self) {
        match &mut self.machine {
            Machine::Arrays { run, .. } => run.reset(),
            Machine::Bytecode(vm) => vm.reset(),
        }
    }

    /// Gives a number that is written in the model another value, in this run
    /// from the next step on and after every [`Run::reset`], and says which
    /// column it is.
    pub fn set_value(&mut self, name: &Ident<Canonical>, value: f64) -> Result<usize> {
        match &mut self.machine {
            Machine::Arrays { run, arrays } => {
                let Some(&column) = arrays.columns.get(name) else {
                    let message = format!("there is no variable named '{name}' to set");
                    return sim_err!(DoesNotExist, message);
                };
                if !run.set(arrays.places[column], value) {
                    return not_settable(&format!("'{name}'"));
                }
                Ok(column)
            }
            Machine::Bytecode(vm) => vm.set_value(name, value),
        }
    }

    /// [`Run::set_value`] of a column.
    pub fn set_column(&mut self, column: usize, value: f64) -> Result<()> {
        match &mut self.machine {
            Machine::Arrays { run, arrays } => match arrays.places.get(column) {
                Some(&place) if run.set(place, value) => Ok(()),
                _ => not_settable(&format!("column {column}")),
            },
            Machine::Bytecode(vm) => vm.set_value_by_offset(column, value),
        }
    }

    /// Takes back every value set, from the next step on.
    pub fn clear_values(&mut self) {
        match &mut self.machine {
            Machine::Arrays { run, .. } => run.clear(),
            Machine::Bytecode(vm) => vm.clear_values(),
        }
    }

    /// The column of a value, as [`Simulation::column`].
    pub fn column(&self, name: &Ident<Canonical>) -> Option<usize> {
        match &self.machine {
            Machine::Arrays { arrays, .. } => arrays.columns.get(name).copied(),
            Machine::Bytecode(vm) => vm.get_offset(name),
        }
    }

    /// How many rows it has saved so far.
    pub fn rows(&self) -> usize {
        match &self.machine {
            Machine::Arrays { run, .. } => run.rows(),
            Machine::Bytecode(vm) => vm.saved_rows(),
        }
    }

    /// The names of its values, in no order.
    pub fn names(&self) -> Vec<String> {
        match &self.machine {
            Machine::Arrays { arrays, .. } => {
                arrays.columns.keys().map(|k| k.to_string()).collect()
            }
            Machine::Bytecode(vm) => vm.names_as_strs(),
        }
    }

    /// A value where the run rests, which has to have started
    /// ([`Run::run_initials`]).
    pub fn value(&self, column: usize) -> f64 {
        match &self.machine {
            Machine::Arrays { run, arrays } => run.value(arrays.places[column]),
            Machine::Bytecode(vm) => vm.get_value_now(column),
        }
    }

    /// A value at each saved step so far. After [`Run::run_initials`] alone
    /// that is the value at the start.
    pub fn series(&self, name: &Ident<Canonical>) -> Option<Vec<f64>> {
        match &self.machine {
            Machine::Arrays { run, arrays } => {
                let place = arrays.places[*arrays.columns.get(name)?];
                if run.rows() == 0 {
                    return Some(
                        run.is_started()
                            .then(|| run.value(place))
                            .into_iter()
                            .collect(),
                    );
                }
                Some(run.series(place).collect())
            }
            Machine::Bytecode(vm) => vm.get_series(name),
        }
    }

    /// What it was made from, for the loops of it
    /// ([`simlin_compiler::loops`]); none where the bytecode VM runs it.
    pub fn history(&self) -> Option<simlin_compiler::History> {
        match &self.machine {
            Machine::Arrays { run, .. } => Some(run.history()),
            Machine::Bytecode(_) => None,
        }
    }

    /// The rows it has saved.
    pub fn into_results(self) -> Results {
        let (run, arrays) = match self.machine {
            Machine::Arrays { run, arrays } => (run, arrays),
            Machine::Bytecode(vm) => return vm.into_results(),
        };
        let width = arrays.places.len();
        let mut data = Vec::with_capacity(run.rows() * width);
        for row in 0..run.rows() {
            let places = arrays.places.iter();
            data.extend(places.map(|&place| run.saved(row, place)));
        }
        Results {
            offsets: arrays.columns.clone(),
            data: data.into_boxed_slice(),
            step_size: width,
            step_count: run.rows(),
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
fn in_words(finding: &Finding) -> Error {
    let details = match &finding.variable {
        Some(variable) => format!("{variable}: {}", finding.message),
        None => finding.message.clone(),
    };
    Error::new(ErrorKind::Simulation, code(finding.kind), Some(details))
}

/// The code of a kind of finding.
fn code(kind: simlin_compiler::FindingKind) -> ErrorCode {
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
        FindingKind::NoPort => ErrorCode::BadModuleInputDst,
        FindingKind::RepeatedFlow => ErrorCode::RepeatedStockFlow,
        FindingKind::NoElement => ErrorCode::UnknownElementSubscript,
        FindingKind::NoElementEquation => ErrorCode::MissingElementEquation,
        FindingKind::Unwritten => ErrorCode::UnfilledEquation,
        FindingKind::Clock => ErrorCode::BadSimSpecs,
        FindingKind::UnitText => ErrorCode::UnitDefinitionErrors,
        FindingKind::DuplicateUnit => ErrorCode::DuplicateUnit,
        FindingKind::Units => ErrorCode::UnitMismatch,
        FindingKind::TooLarge | FindingKind::Unsupported => ErrorCode::NotSimulatable,
    }
}
