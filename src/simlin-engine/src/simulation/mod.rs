// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A model compiled to run, and a run of it: what a host simulates with,
//! whichever of the two engines does the work.
//!
//! **Which engine runs a model:** [`simlin_compiler`] runs every model, except
//! that the bytecode VM runs one with a conveyor or a queue and every run that
//! is asked for its loops ([`runs_on_bytecode`]).
//!
//! There is no setting and no second try: a model that simlin-compiler refuses
//! is refused, for a run with its loops and for WebAssembly too. A caller that
//! needs the bytecode itself asks for it by its own name ([`bytecode`]): the
//! code generator that makes WebAssembly of it.

mod findings;
mod key;
mod project;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use simlin_base::common::{Canonical, Error, ErrorCode, ErrorKind, Ident, IdentMap, Result};
use simlin_base::datamodel;
use simlin_base::results::{Method, Results, Specs};
use simlin_base::sim_err;
use simlin_compiler::Finding;

use crate::db::{LtmOverlay, SimlinDb, SourceProject};
use crate::diagnostic::Diagnostic;
use crate::queue_compile::SimBuild;
use crate::vm::Vm;

pub use key::key;

/// Whether the bytecode VM runs a model, and not simlin-compiler: it does where
/// loops are asked for, and where any model of the project has a conveyor, a
/// queue or a queue's overflow.
///
/// That it is any model, and not only the one that runs, is since one in
/// another model is an error that the bytecode compiler words
/// (`ConveyorInSubmodelUnsupported` and its like).
pub fn runs_on_bytecode(project: &datamodel::Project, overlay: LtmOverlay) -> bool {
    let is_special = |v: &datamodel::Variable| match v {
        datamodel::Variable::Stock(s) => s.compat.conveyor.is_some() || s.compat.queue.is_some(),
        datamodel::Variable::Flow(f) => f.compat.overflow,
        datamodel::Variable::Aux(_) | datamodel::Variable::Module(_) => false,
    };
    overlay == LtmOverlay::On
        || project
            .models
            .iter()
            .any(|m| m.variables.iter().any(is_special))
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
    if let Some(Err(findings)) = Compilation::new(project, main).made {
        return Err(refusal(main, &findings));
    }
    crate::queue_compile::compile_sim(db, source, project, main, overlay)
}

/// Everything a host asks of a project that was changed: whether its model runs,
/// and what there is to say of it.
pub struct Checked {
    pub simulation: Result<Simulation>,
    pub diagnostics: Vec<Diagnostic>,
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
}

impl Arrays {
    fn new(compiled: simlin_compiler::Compiled) -> Arrays {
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
        }
    }
}

/// What simlin-compiler makes of the model `main` of a project: a simulation, or
/// what is wrong with it, or nothing where the bytecode VM runs the model.
///
/// It is all in the contents of the project, so a host that asks more than once
/// can keep it for as long as those stay as they are. A clone shares it.
#[derive(Clone, Debug)]
pub struct Compilation {
    main: String,
    made: Option<std::result::Result<Simulation, Arc<Vec<Finding>>>>,
}

impl Compilation {
    pub fn new(project: &datamodel::Project, main: &str) -> Compilation {
        let compile = || {
            let compiled = simlin_compiler::compile(&project::project(project, main));
            compiled
                .map(|c| Simulation::of_arrays(project, main, c))
                .map_err(Arc::new)
        };
        Compilation {
            main: main.to_string(),
            made: (!runs_on_bytecode(project, LtmOverlay::Off)).then(compile),
        }
    }

    /// Whether the bytecode VM runs the model, so that only a database can say
    /// more of it.
    pub fn needs_database(&self) -> bool {
        self.made.is_none()
    }

    /// The simulation, if simlin-compiler made one.
    pub fn simulation(&self) -> Option<&Simulation> {
        self.made.as_ref()?.as_ref().ok()
    }

    /// Why the model does not run, its clock and its size included, if it does
    /// not and simlin-compiler is what runs it.
    pub fn refusal(&self) -> Option<Error> {
        match self.made.as_ref()? {
            Ok(simulation) => simulation.run().err(),
            Err(findings) => Some(refusal(&self.main, findings)),
        }
    }

    /// The model's simulation without loops, or why there is none. `project` is
    /// the one it is of, which `db` holds as `source`.
    pub fn finish(
        &self,
        db: &mut SimlinDb,
        source: SourceProject,
        project: &datamodel::Project,
    ) -> Result<Simulation> {
        match &self.made {
            Some(Ok(simulation)) => Ok(simulation.clone()),
            Some(Err(findings)) => Err(refusal(&self.main, findings)),
            None => Simulation::on_bytecode(db, source, project, &self.main, LtmOverlay::Off),
        }
    }

    /// What there is to say of the project besides, the advice of the analysis
    /// of loops too if `overlay` asks for it. `project` is as for
    /// [`Self::finish`].
    pub fn check(
        &self,
        db: &mut SimlinDb,
        source: SourceProject,
        project: &datamodel::Project,
        overlay: LtmOverlay,
    ) -> Checked {
        let told = crate::db::collect_all_diagnostics(db, source, overlay);
        let simulation = self.finish(db, source, project);
        Checked {
            // Specs that no run can be made under are a reason too.
            simulation: simulation.and_then(|s| s.run().map(|_| s)),
            diagnostics: self.merge(told, project),
        }
    }

    /// What the bytecode compiler `told` of the project, as it is where
    /// simlin-compiler runs the model.
    fn merge(&self, told: Vec<Diagnostic>, project: &datamodel::Project) -> Vec<Diagnostic> {
        match &self.made {
            None => told,
            Some(made) => {
                let mut found = findings::Found::default();
                match made {
                    Ok(simulation) => found.warnings = simulation.warnings().to_vec(),
                    Err(faults) => found.faults = faults.to_vec(),
                }
                findings::merge(told, project, &self.main, &found)
            }
        }
    }
}

/// Everything there is to say of `project`, which `db` holds as `source`, for a
/// host that runs its default model.
pub fn diagnostics(
    db: &SimlinDb,
    source: SourceProject,
    project: &datamodel::Project,
    overlay: LtmOverlay,
) -> Vec<Diagnostic> {
    let main = project.default_model().map_or("main", |m| &m.name);
    let told = crate::db::collect_all_diagnostics(db, source, overlay);
    Compilation::new(project, main).merge(told, project)
}

impl Simulation {
    /// Compiles the model `main` of `project`, which `db` holds as `source`.
    /// With loops asked for (`overlay`), its runs have their scores.
    pub fn compile(
        db: &mut SimlinDb,
        source: SourceProject,
        project: &datamodel::Project,
        main: &str,
        overlay: LtmOverlay,
    ) -> Result<Simulation> {
        if overlay == LtmOverlay::On {
            return Self::on_bytecode(db, source, project, main, overlay);
        }
        Compilation::new(project, main).finish(db, source, project)
    }

    /// Compiles a model of a project that no database holds, without loops.
    pub fn compile_alone(project: &datamodel::Project, main: &str) -> Result<Simulation> {
        let compilation = Compilation::new(project, main);
        if let Some(simulation) = compilation.simulation() {
            return Ok(simulation.clone());
        }
        let mut db = SimlinDb::default();
        let sync = crate::db::sync_from_datamodel_incremental(&mut db, project, None);
        compilation.finish(&mut db, sync.project, project)
    }

    fn on_bytecode(
        db: &mut SimlinDb,
        source: SourceProject,
        project: &datamodel::Project,
        main: &str,
        overlay: LtmOverlay,
    ) -> Result<Simulation> {
        let build = bytecode(db, source, project, main, overlay)?;
        Ok(Simulation {
            specs: build.compiled.specs.clone(),
            program: Program::Bytecode(Arc::new(build)),
        })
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
            program: Program::Arrays(Arc::new(Arrays::new(compiled))),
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

    /// Whether its runs have loop scores. A model with a conveyor or a queue
    /// has none, asked for or not.
    pub fn has_loop_scores(&self, overlay: LtmOverlay) -> bool {
        overlay == LtmOverlay::On
            && matches!(&self.program, Program::Bytecode(build) if !build.special)
    }

    /// The bytecode, where the VM runs it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn bytecode(&self) -> Option<&Arc<crate::vm::CompiledSimulation>> {
        match &self.program {
            Program::Arrays(_) => None,
            Program::Bytecode(build) => Some(&build.compiled),
        }
    }

    /// What simlin-compiler has to say of the model as it is.
    fn warnings(&self) -> &[Finding] {
        match &self.program {
            Program::Arrays(a) => a.compiled.warnings(),
            Program::Bytecode(_) => &[],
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

/// A run of the model `main` of `project`, which `db` holds as `source`:
/// [`Simulation::compile`], for a caller that makes one run.
pub fn build_sim(
    db: &mut SimlinDb,
    source: SourceProject,
    project: &datamodel::Project,
    main: &str,
    overlay: LtmOverlay,
) -> Result<Run> {
    Simulation::compile(db, source, project, main, overlay)?.run()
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
/// The first few are whole, and of the others it has the names.
fn refusal(main: &str, findings: &[Finding]) -> Error {
    let main = datamodel::canonical_model_name(main);
    let one = |f: &Finding| match &f.variable {
        Some(variable) if datamodel::canonical_model_name(&f.model) != main => {
            format!("{variable} in the model '{}': {}", f.model, f.message)
        }
        Some(variable) => format!("{variable}: {}", f.message),
        None => f.message.clone(),
    };
    let (first, rest) = findings.split_at(findings.len().min(3));
    let mut all: Vec<String> = first.iter().map(one).collect();
    let rest: Vec<&str> = rest.iter().filter_map(|f| f.variable.as_deref()).collect();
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
        FindingKind::UnknownVariable => ErrorCode::UnknownDependency,
        FindingKind::UnknownFunction => ErrorCode::UnknownBuiltin,
        FindingKind::UnknownDimension => ErrorCode::BadDimensionName,
        FindingKind::UnknownModel => ErrorCode::BadModelName,
        FindingKind::Duplicate => ErrorCode::DuplicateVariable,
        FindingKind::NoEquation => ErrorCode::EmptyEquation,
        FindingKind::Arguments => ErrorCode::BadBuiltinArgs,
        FindingKind::Dimensions => ErrorCode::MismatchedDimensions,
        FindingKind::Subscript => ErrorCode::Generic,
        FindingKind::Circle => ErrorCode::CircularDependency,
        FindingKind::Table | FindingKind::NoPoints => ErrorCode::BadTable,
        FindingKind::PastEnd => ErrorCode::SubscriptOutOfRange,
        FindingKind::NoPort => ErrorCode::BadModuleInputDst,
        FindingKind::Clock => ErrorCode::BadSimSpecs,
        FindingKind::TooLarge | FindingKind::Unsupported => ErrorCode::NotSimulatable,
    }
}
