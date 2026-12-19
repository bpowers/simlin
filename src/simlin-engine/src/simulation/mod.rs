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
//! is refused.
//!
//! A caller that needs the bytecode itself asks for it by its own name
//! ([`crate::queue_compile::compile_sim`]): the code generator that makes
//! WebAssembly of it, and the analysis of loops.

mod project;

use std::sync::Arc;

use simlin_base::common::{Canonical, Error, ErrorCode, ErrorKind, Ident, IdentMap, Result};
use simlin_base::datamodel;
use simlin_base::results::{Method, Results, Specs};
use simlin_base::sim_err;

use crate::db::{LtmOverlay, SimlinDb, SourceProject};
use crate::queue_compile::SimBuild;
use crate::vm::Vm;

/// Whether the bytecode VM runs a model, and not simlin-compiler: it does where
/// loops are asked for, and where any model of the project has a conveyor, a
/// queue or a queue's overflow.
///
/// That it is any model, and not only the one that runs, is since one in
/// another model is an error that the bytecode compiler words
/// (`ConveyorInSubmodelUnsupported` and its like).
fn runs_on_bytecode(project: &datamodel::Project, overlay: LtmOverlay) -> bool {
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

/// A model that is ready to run, any number of times. A clone shares it.
#[derive(Clone)]
pub struct Simulation {
    specs: Specs,
    program: Program,
}

#[derive(Clone)]
enum Program {
    Arrays(Arc<Arrays>),
    Bytecode(Arc<SimBuild>),
}

/// What simlin-compiler makes of a model, with its values as columns.
struct Arrays {
    compiled: Arc<simlin_compiler::Compiled>,
    /// The column of each value by its name, and the place of each column in a
    /// run's memory.
    columns: IdentMap<Ident<Canonical>, usize>,
    places: Vec<u32>,
}

impl Arrays {
    fn new(compiled: simlin_compiler::Compiled) -> Arrays {
        let values = compiled.values();
        let name = |(column, (name, _)): (usize, &(String, u32))| {
            (Ident::from_unchecked(name.clone()), column)
        };
        Arrays {
            columns: values.iter().enumerate().map(name).collect(),
            places: values.iter().map(|v| v.1).collect(),
            compiled: Arc::new(compiled),
        }
    }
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
        if runs_on_bytecode(project, overlay) {
            let build = crate::queue_compile::compile_sim(db, source, project, main, overlay)?;
            return Ok(Simulation {
                specs: build.compiled.specs.clone(),
                program: Program::Bytecode(Arc::new(build)),
            });
        }
        Self::compile_arrays(project, main).map_err(|findings| {
            // What the bytecode compiler says is what is said where both
            // refuse.
            let old = crate::db::compile_project_incremental(db, source, main, overlay);
            old.err().unwrap_or_else(|| in_words(&findings))
        })
    }

    /// The same without a database, where none is needed: `None` where the
    /// bytecode VM runs the model, or where it has something wrong with it that
    /// a database is needed to say.
    pub fn compile_contents(
        project: &datamodel::Project,
        main: &str,
        overlay: LtmOverlay,
    ) -> Option<Simulation> {
        if runs_on_bytecode(project, overlay) {
            return None;
        }
        Self::compile_arrays(project, main).ok()
    }

    fn compile_arrays(
        project: &datamodel::Project,
        main: &str,
    ) -> std::result::Result<Simulation, Vec<simlin_compiler::Finding>> {
        let compiled = simlin_compiler::compile(&project::project(project, main))?;
        // A model may have specs of its own.
        let specs = project
            .models
            .iter()
            .rfind(|m| {
                datamodel::canonical_model_name(&m.name) == datamodel::canonical_model_name(main)
            })
            .and_then(|m| m.sim_specs.as_ref())
            .unwrap_or(&project.sim_specs);
        Ok(Simulation {
            specs: Specs::from(specs),
            program: Program::Arrays(Arc::new(Arrays::new(compiled))),
        })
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

    /// Whether its runs have loop scores. A model with a conveyor or a queue
    /// has none, asked for or not.
    pub fn has_loop_scores(&self, overlay: LtmOverlay) -> bool {
        overlay == LtmOverlay::On
            && matches!(&self.program, Program::Bytecode(build) if !build.special)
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
                    .map_err(|finding| in_words(&[finding]))?;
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

/// A run of a [`Simulation`], which can stop at any step, be read and given
/// other numbers, and go on.
///
/// Its clock is counted in steps ([`Specs`]), and rests at a step that it has
/// not taken: its stocks as the last step left them, everything else worked out
/// from those. After the last step that is one step past the stop time.
#[derive(Clone)]
pub struct Run {
    specs: Specs,
    machine: Machine,
}

#[derive(Clone)]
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
            Machine::Arrays { run, .. } => run.to_step(step).map_err(|f| in_words(&[f])),
            Machine::Bytecode(vm) => vm.run_until_step(step),
        }
    }

    /// Works out the values at the start, if the run is still before it.
    pub fn run_initials(&mut self) -> Result<()> {
        match &mut self.machine {
            Machine::Arrays { run, .. } => run.start().map_err(|f| in_words(&[f])),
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
            let [moving, still] = run.row(row);
            data.extend(arrays.places.iter().map(|&place| {
                let place = place as usize;
                moving
                    .get(place)
                    .copied()
                    .unwrap_or_else(|| still[place - moving.len()])
            }));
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

/// What is wrong with a project, as one error: the first finding, by its kind.
fn in_words(findings: &[simlin_compiler::Finding]) -> Error {
    let first = &findings[0];
    let details = match &first.variable {
        Some(variable) => format!("{variable}: {}", first.message),
        None => first.message.clone(),
    };
    Error::new(ErrorKind::Simulation, code(first.kind), Some(details))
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
        FindingKind::Table => ErrorCode::BadTable,
        FindingKind::Clock => ErrorCode::BadSimSpecs,
        FindingKind::TooLarge | FindingKind::Unsupported => ErrorCode::NotSimulatable,
    }
}
