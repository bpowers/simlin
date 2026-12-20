// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A run of a compiled project, which can stop at any step and go on from
//! there.

use std::collections::HashMap;
use std::sync::Arc;

use crate::arithmetic::STEP_TOLERANCE;
use crate::belt::Belts;
use crate::compiled::Compiled;
use crate::finding::{Finding, FindingKind, Limits};
use crate::machine::{self, Kept, Shared};
use crate::program::{Instruction, Program};
use crate::wasm::Generated;

/// How the stocks are integrated.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Euler,
    RungeKutta2,
    RungeKutta4,
}

/// When a run is.
#[derive(Clone, PartialEq, Debug)]
pub struct Specs {
    pub start: f64,
    pub stop: f64,
    /// The time from one step to the next.
    pub dt: f64,
    /// The time from one saved row to the next. A run saves a step at most
    /// once, so less than `dt` is `dt`.
    pub save: f64,
    pub method: Method,
}

/// The steps a run takes and those it saves. A step's time is counted from the
/// start, never added up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    /// The last step.
    last: u64,
    /// The steps from one saved row to the next, which need not be a whole
    /// number.
    every: f64,
    pub(crate) rows: usize,
}

impl Grid {
    /// The steps of a run by `specs`, or what is wrong with those.
    fn new(specs: &Specs, limits: &Limits) -> Result<Grid, String> {
        let Specs {
            start,
            stop,
            dt,
            save,
            ..
        } = *specs;
        for (what, v) in [("start", start), ("stop", stop), ("save step", save)] {
            if !v.is_finite() {
                return Err(format!(
                    "the {what} of a run has to be a number, and is {v}"
                ));
            }
        }
        if !(dt > 0.0 && dt.is_finite()) {
            return Err(format!(
                "the time step has to be a number above 0, and is {dt}"
            ));
        }
        if stop < start {
            return Err(format!(
                "the run ends at {stop}, before it starts at {start}"
            ));
        }
        let steps = ((stop - start) / dt + STEP_TOLERANCE).floor();
        if steps > limits.steps {
            let most = limits.steps;
            return Err(format!(
                "a run from {start} to {stop} by {dt} would take {steps} steps, and the most there can be is {most}"
            ));
        }
        // A quotient too large for a number is of a run that saves one row.
        let every = (save.max(dt) / dt).min(f64::MAX);
        let every = if (every - every.round()).abs() <= STEP_TOLERANCE {
            every.round()
        } else {
            every
        };
        // The quotient is the last row to within one, which the rule that rows
        // are saved by settles.
        let mut grid = Grid {
            last: steps as u64,
            every,
            rows: (steps / every) as usize,
        };
        while grid.saved(grid.rows) <= steps {
            grid.rows += 1;
        }
        Ok(grid)
    }

    /// The step a row is of: the first at or after the time it is due.
    pub(crate) fn saved(&self, row: usize) -> f64 {
        (row as f64 * self.every - STEP_TOLERANCE).ceil()
    }
}

/// A run: its memory, the step it stands at, and the rows it has saved.
///
/// It stands at a step that it has not taken, with every value worked out for
/// it, so what is read between two calls is of one time. After the last step
/// that is one step past the end.
#[derive(Clone, Debug)]
pub struct Run {
    compiled: Arc<Compiled>,
    specs: Specs,
    grid: Grid,
    memory: Vec<f64>,
    kept: Kept,
    /// What works out the values of a step in the interpreter's place, if there is
    /// something that does.
    generated: Option<Arc<Generated>>,
    /// The numbers given for places of the model's own.
    given: Vec<(u32, f64)>,
    /// Those that were given as it started, and each number that a place has had
    /// since with the step that it has it from.
    first: Vec<(u32, f64)>,
    later: Vec<(u64, u32, f64)>,
    /// Why it cannot go on from the step it stands at, if it cannot.
    stopped: Option<Box<Finding>>,
    /// Whether what is worked out once has to be again, for a number that was
    /// given since.
    stale: bool,
    started: bool,
    /// The step it stands at.
    step: u64,
    /// The rows saved, one after another, each the part of memory that changes
    /// from step to step.
    rows: Vec<f64>,
    saved: usize,
    /// What the rest of memory was, where a number that was given part of the
    /// way has changed it: by its place, each value and the row it is no longer
    /// of.
    before: HashMap<u32, Vec<(usize, f64)>>,
    /// How many values those are.
    past: u64,
    /// For Runge-Kutta, the stocks as a step began and the slopes so far.
    stocks: Vec<f64>,
    slopes: Vec<f64>,
}

/// What a run was made from and every number it was given on its way, which is
/// all there is to know to make it again as far as it went.
#[derive(Clone, Debug)]
pub struct History {
    pub(crate) compiled: Arc<Compiled>,
    pub(crate) specs: Specs,
    pub(crate) first: Vec<(u32, f64)>,
    pub(crate) later: Vec<(u64, u32, f64)>,
    /// How many steps it took, and whether the last of them is one that it could not
    /// go on from.
    pub(crate) step: u64,
    pub(crate) stopped: bool,
}

/// A step of a run with every value worked out for it, before it is taken.
pub(crate) struct Seen<'a> {
    pub step: u64,
    pub memory: &'a [f64],
}

/// A part of a program.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Phase {
    Start,
    Once,
    Step,
    Advance,
    Lag,
}

pub(crate) fn instructions(p: &Program, phase: Phase) -> &[Instruction] {
    match phase {
        Phase::Start => &p.start,
        Phase::Once => &p.once,
        Phase::Step => &p.step,
        Phase::Advance => &p.advance,
        Phase::Lag => &p.lag,
    }
}

fn finding(kind: FindingKind, message: String) -> Box<Finding> {
    Box::new(Finding::of_model(kind, "", message))
}

impl Run {
    /// A run by `specs`, at its start. It is refused where no run can be made
    /// by them, or none that there is room for.
    pub fn new(compiled: Arc<Compiled>, specs: Specs) -> Result<Run, Box<Finding>> {
        let limits = compiled.limits();
        let grid = Grid::new(&specs, limits).map_err(|m| finding(FindingKind::Clock, m))?;
        let p = compiled.program();
        let numbers = grid.rows as u64 * u64::from(p.row);
        let mut rows = Vec::new();
        if numbers > limits.saved || rows.try_reserve_exact(numbers as usize).is_err() {
            let message = format!(
                "the run would be saving {numbers} numbers, and the most there can be is {}",
                limits.saved
            );
            return Err(finding(FindingKind::TooLarge, message));
        }
        let stocks = vec![0.0; p.stocks.len as usize];
        if let Some(wrong) = compiled
            .needs_euler()
            .filter(|_| specs.method != Method::Euler)
        {
            return Err(Box::new(wrong));
        }
        let kept = Kept {
            hints: vec![0; p.hints as usize],
            delays: vec![(Vec::new(), 0); p.delays as usize],
            belts: Belts::new(p.belts.len, limits, (grid.last + 1) as f64),
        };
        Ok(Run {
            memory: vec![0.0; p.image.len()],
            specs,
            grid,
            kept,
            generated: None,
            given: Vec::new(),
            first: Vec::new(),
            later: Vec::new(),
            stopped: None,
            stale: false,
            started: false,
            step: 0,
            rows,
            saved: 0,
            before: HashMap::new(),
            past: 0,
            slopes: stocks.clone(),
            stocks,
            compiled,
        })
    }

    /// What it is a run of.
    pub fn compiled(&self) -> &Arc<Compiled> {
        &self.compiled
    }

    /// Has generated code work out the values of each step from here on, which has to
    /// be of what this is a run of ([`Generated::is_of`]).
    pub fn work_out_by(&mut self, generated: Arc<Generated>) {
        self.generated = Some(generated);
    }

    pub fn is_generated(&self) -> bool {
        self.generated.is_some()
    }

    /// How many times the values of a step are worked out from here to the end.
    pub(crate) fn evaluations_left(&self) -> f64 {
        let steps = (self.grid.last + 1).saturating_sub(self.step) as f64;
        steps
            * match self.specs.method {
                Method::Euler => 1.0,
                Method::RungeKutta2 => 3.0,
                Method::RungeKutta4 => 5.0,
            }
    }

    pub fn specs(&self) -> &Specs {
        &self.specs
    }

    pub(crate) fn grid(&self) -> &Grid {
        &self.grid
    }

    pub(crate) fn memory(&self) -> &[f64] {
        &self.memory
    }

    pub fn history(&self) -> History {
        let first = if self.started {
            &self.first
        } else {
            &self.given
        };
        let stopped = self.started && self.stopped.is_some();
        History {
            compiled: self.compiled.clone(),
            specs: self.specs.clone(),
            first: first.clone(),
            later: self.later.clone(),
            step: self.step + u64::from(stopped),
            stopped,
        }
    }

    /// The last step the run takes, the first being 0.
    pub fn last_step(&self) -> u64 {
        self.grid.last
    }

    /// Gives a number of the model's own another value, from the next step on,
    /// and in every run of this after a [`Run::reset`]. Says whether it is one:
    /// nothing else can be given a value.
    pub fn set(&mut self, place: u32, value: f64) -> bool {
        let Some(place) = self.compiled.number_at(place) else {
            return false;
        };
        self.given.retain(|g| g.0 != place);
        self.given.push((place, value));
        self.change(place, value);
        true
    }

    /// Takes back every number given, from the next step on.
    pub fn clear(&mut self) {
        for (place, _) in std::mem::take(&mut self.given) {
            let own = self.compiled.program().image[place as usize];
            self.change(place, if self.started { own } else { 0.0 });
        }
    }

    /// Gives a number another value, which what is worked out once may be by.
    fn change(&mut self, place: u32, value: f64) {
        self.stale = true;
        if self.started {
            self.later.push((self.step, place, value));
        }
        self.remember(place, self.memory[place as usize]);
        self.memory[place as usize] = value;
    }

    /// Notes what a place that does not change from step to step had in the
    /// rows saved so far, before it changes.
    fn remember(&mut self, place: u32, value: f64) {
        let known = self.before.get(&place).and_then(|b| b.last());
        if self.saved > known.map_or(0, |b| b.0) {
            let before = self.before.entry(place).or_default();
            before.push((self.saved, value));
            self.past += 1;
        }
    }

    /// Works out again what is worked out once, if a number was given since.
    fn renew(&mut self) -> Result<(), Box<Finding>> {
        if !self.stale {
            return Ok(());
        }
        // A value of the past is two numbers, itself and its row.
        let numbers = self.rows.capacity() as u64 + self.past * 2;
        let most = self.compiled.limits().saved;
        if numbers > most {
            let message = format!(
                "with the numbers it was given on its way the run would be saving {numbers} numbers, and the most there can be is {most}"
            );
            return Err(finding(FindingKind::TooLarge, message));
        }
        let p = self.compiled.program();
        let still = p.row as usize..p.next as usize;
        let old = (self.saved > 0).then(|| self.memory[still.clone()].to_vec());
        self.phase(Phase::Once);
        for (place, old) in still.zip(old.unwrap_or_default()) {
            if self.memory[place].to_bits() != old.to_bits() {
                self.remember(place as u32, old);
            }
        }
        self.stale = false;
        Ok(())
    }

    /// Goes back to before the start. Numbers that were given stay.
    pub fn reset(&mut self) {
        (self.started, self.step, self.saved) = (false, 0, 0);
        self.later.clear();
        self.stopped = None;
        self.rows.clear();
        self.before.clear();
        self.past = 0;
        self.memory.fill(0.0);
        for &(place, value) in &self.given {
            self.memory[place as usize] = value;
        }
    }

    /// Works out the initial values, and with them all the values of the first
    /// step.
    pub fn start(&mut self) -> Result<(), Box<Finding>> {
        if !self.started {
            self.begin()?;
            self.look()?;
        }
        Ok(())
    }

    /// Takes every step before step `limit`, a count of steps, and stands at
    /// the next one, its values worked out by the numbers as they are given
    /// now. A run that is over takes none and stays as it is, and so does one that
    /// cannot go on, which says so each time it is asked to.
    pub fn to_step(&mut self, limit: f64) -> Result<(), Box<Finding>> {
        self.watch(limit, &mut |_| ())
    }

    /// The same, showing `see` each step as it is taken.
    pub(crate) fn watch(
        &mut self,
        limit: f64,
        see: &mut dyn FnMut(&Seen),
    ) -> Result<(), Box<Finding>> {
        self.begin()?;
        if self.step > self.grid.last {
            return Ok(());
        }
        while self.step <= self.grid.last && (self.step as f64) < limit {
            self.take_step(see)?;
        }
        self.look()
    }

    pub fn to_end(&mut self) -> Result<(), Box<Finding>> {
        self.to_step(f64::INFINITY)
    }

    /// The initial values, if the run has not started.
    fn begin(&mut self) -> Result<(), Box<Finding>> {
        if let Some(why) = &self.stopped {
            return Err(why.clone());
        }
        if self.started {
            return Ok(());
        }
        let p = self.compiled.program();
        self.memory.copy_from_slice(&p.image);
        self.given
            .iter()
            .for_each(|&(place, value)| self.memory[place as usize] = value);
        let Specs {
            start,
            stop,
            dt,
            save,
            ..
        } = self.specs;
        self.memory[..5].copy_from_slice(&[start, dt, start, stop, save]);
        self.kept.hints.fill(0);
        self.kept.delays.fill((Vec::new(), 0));
        let steps = (self.grid.last + 1) as f64;
        self.kept.belts = Belts::new(p.belts.len, self.compiled.limits(), steps);
        self.phase(Phase::Start);
        self.go_on()?;
        self.compiled
            .make_room(&self.memory, &mut self.kept.belts)?;
        (self.started, self.stale) = (true, true);
        self.first.clone_from(&self.given);
        Ok(())
    }

    /// Whether what was just worked out has a meaning. A conveyor finds out only
    /// as the model runs that what enters it rides for no time.
    fn go_on(&mut self) -> Result<(), Box<Finding>> {
        let Some(stopped) = self.kept.belts.stopped else {
            return Ok(());
        };
        let why = Box::new(self.compiled.why_stopped(stopped, &self.memory));
        self.stopped = Some(why.clone());
        Err(why)
    }

    fn phase(&mut self, phase: Phase) {
        let p = self.compiled.program();
        let shared = Shared {
            places: &p.places,
            tables: &p.tables,
            shapes: &p.shapes,
        };
        if let Some(generated) = &self.generated
            && generated.work_out(phase, &mut self.memory, &shared, &mut self.kept)
        {
            return;
        }
        machine::run(
            instructions(p, phase),
            &mut self.memory,
            &shared,
            &mut self.kept,
        );
    }

    /// Works out the values at the step it stands at.
    fn look(&mut self) -> Result<(), Box<Finding>> {
        self.renew()?;
        self.memory[0] = self.specs.start + self.step as f64 * self.specs.dt;
        self.phase(Phase::Step);
        Ok(())
    }

    fn take_step(&mut self, see: &mut dyn FnMut(&Seen)) -> Result<(), Box<Finding>> {
        self.look()?;
        let p = self.compiled.program();
        let (row, states, stocks, next) = (
            p.row as usize,
            p.states,
            p.stocks.len as usize,
            p.next as usize,
        );
        let from = states.at as usize;
        if self.specs.method != Method::Euler {
            self.integrate(from..from + stocks, next);
        }
        see(&Seen {
            step: self.step,
            memory: &self.memory,
        });
        if self.step as f64 == self.grid.saved(self.saved) {
            self.rows.extend_from_slice(&self.memory[..row]);
            self.saved += 1;
        }
        if self.specs.method == Method::Euler {
            self.phase(Phase::Advance);
        }
        if states.len as usize > stocks {
            self.phase(Phase::Lag);
            self.go_on()?;
        }
        self.memory
            .copy_within(next..next + states.len as usize, from);
        self.step += 1;
        Ok(())
    }

    /// The stocks' next values by Runge-Kutta: a slope at each of a few stages,
    /// each part of the way along the one before, and their weighed mean.
    /// Leaves every value as it is at the step.
    fn integrate(&mut self, at: std::ops::Range<usize>, next: usize) {
        // For each stage its weight, how far along its slope the next one is,
        // and at what part of the step.
        let stages: &[(f64, f64)] = match self.specs.method {
            Method::RungeKutta4 => &[(1.0, 0.5), (2.0, 0.5), (2.0, 1.0), (1.0, 0.0)],
            Method::RungeKutta2 => &[(1.0, 1.0), (1.0, 0.0)],
            Method::Euler => unreachable!("it has no stages"),
        };
        let (time, dt) = (self.memory[0], self.specs.dt);
        self.stocks.copy_from_slice(&self.memory[at.clone()]);
        self.slopes.fill(0.0);
        for (k, &(weight, far)) in stages.iter().enumerate() {
            if k > 0 {
                self.phase(Phase::Step);
            }
            self.phase(Phase::Advance);
            for (i, (stock, sum)) in self.stocks.iter().zip(&mut self.slopes).enumerate() {
                let slope = self.memory[next + i] - self.memory[at.start + i];
                // The first is not added to 0, which would lose the sign of a
                // -0.
                *sum = if k == 0 { slope } else { *sum + weight * slope };
                self.memory[at.start + i] = stock + slope * far;
            }
            self.memory[0] = time + dt * far;
        }
        // The last stage goes no further, so the time is the step's again.
        let weights: f64 = stages.iter().map(|s| s.0).sum();
        self.memory[at].copy_from_slice(&self.stocks);
        self.phase(Phase::Step);
        for (i, (stock, sum)) in self.stocks.iter().zip(&self.slopes).enumerate() {
            self.memory[next + i] = stock + sum / weights;
        }
    }

    /// The value at a place as the run stands. Before it is started there is
    /// none but the numbers it was given, and every other is 0.
    pub fn value(&self, place: u32) -> f64 {
        self.memory[place as usize]
    }

    /// Whether it has worked out its initial values, before which there are no
    /// values to read.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Why it cannot go on, if it cannot.
    pub fn stopped(&self) -> Option<&Finding> {
        self.stopped.as_deref()
    }

    /// How many rows it has saved.
    pub fn rows(&self) -> usize {
        self.saved
    }

    /// The value at a place in a row that it has saved.
    pub fn saved(&self, row: usize, place: u32) -> f64 {
        let width = self.compiled.program().row;
        if place < width {
            return self.rows[row * width as usize + place as usize];
        }
        let was = self.before.get(&place);
        let was = was.and_then(|b| b.iter().find(|b| row < b.0));
        was.map_or(self.memory[place as usize], |b| b.1)
    }

    /// The values at some places in the rows that it has saved, a row after another.
    pub fn saved_at(&self, places: &[u32]) -> Vec<f64> {
        let width = self.compiled.program().row as usize;
        let mut all = Vec::with_capacity(self.saved * places.len());
        for (at, row) in self.rows.chunks(width).enumerate() {
            let one = |&place: &u32| match row.get(place as usize) {
                Some(&value) => value,
                // Mostly no number was given on the way, and it is what it is now.
                None if self.before.is_empty() => self.memory[place as usize],
                None => self.saved(at, place),
            };
            all.extend(places.iter().map(one));
        }
        all
    }

    /// The value at a place in each row that it has saved.
    pub fn series(&self, place: u32) -> impl Iterator<Item = f64> + '_ {
        (0..self.saved).map(move |row| self.saved(row, place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(start: f64, stop: f64, dt: f64, save: f64) -> Result<Grid, String> {
        Grid::new(
            &Specs {
                start,
                stop,
                dt,
                save,
                method: Method::Euler,
            },
            &Limits::default(),
        )
    }

    /// The step of each row that a run saves.
    #[track_caller]
    fn saves(start: f64, stop: f64, dt: f64, save: f64, last: u64, steps: &[f64]) {
        let g = grid(start, stop, dt, save).unwrap();
        assert_eq!((g.last, g.rows), (last, steps.len()));
        assert_eq!((0..g.rows).map(|r| g.saved(r)).collect::<Vec<_>>(), steps);
    }

    #[test]
    fn a_run_saves_the_step_at_or_after_each_save_time() {
        saves(0.0, 3.0, 1.0, 1.0, 3, &[0.0, 1.0, 2.0, 3.0]);
        saves(5.0, 5.0, 1.0, 1.0, 0, &[0.0]);
        // Less than a step is a step.
        saves(0.0, 1.0, 0.5, 0.1, 2, &[0.0, 1.0, 2.0]);
        saves(0.0, 3.0, 0.5, 0.75, 6, &[0.0, 2.0, 3.0, 5.0, 6.0]);
        // The quotients are a little under 3 and 10.
        saves(0.0, 0.3, 0.1, 0.1, 3, &[0.0, 1.0, 2.0, 3.0]);
        saves(1900.0, 1901.0, 0.1, 0.5, 10, &[0.0, 5.0, 10.0]);
        // The stop is between two steps.
        saves(0.0, 1.0, 0.3, 0.3, 3, &[0.0, 1.0, 2.0, 3.0]);
        saves(0.0, 1.0, 1.0, 1e300, 1, &[0.0]);
        // More steps between two rows than there are numbers.
        saves(0.0, 1.0, 0.5, 1e308, 2, &[0.0]);
    }

    #[test]
    fn a_clock_that_no_run_can_be_made_by() {
        let nan = f64::NAN;
        for (g, says) in [
            (
                grid(0.0, 1.0, 0.0, 1.0),
                "the time step has to be a number above 0, and is 0",
            ),
            (grid(0.0, 1.0, -1.0, 1.0), "above 0, and is -1"),
            (grid(0.0, 1.0, nan, 1.0), "above 0, and is NaN"),
            (grid(0.0, 1.0, f64::INFINITY, 1.0), "above 0, and is inf"),
            (
                grid(5.0, 1.0, 1.0, 1.0),
                "the run ends at 1, before it starts at 5",
            ),
            (
                grid(0.0, nan, 1.0, 1.0),
                "the stop of a run has to be a number",
            ),
            (
                grid(nan, 1.0, 1.0, 1.0),
                "the start of a run has to be a number",
            ),
            (
                grid(0.0, 1.0, 1.0, f64::INFINITY),
                "the save step of a run has to be a number",
            ),
            (
                grid(0.0, 1.0, 1e-13, 1.0),
                "would take 10000000000000 steps, and the most there can be is 100000000",
            ),
        ] {
            assert!(
                g.as_ref().is_err_and(|e| e.contains(says)),
                "{g:?} does not say '{says}'"
            );
        }
    }
}
