// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project compiled: what a run is made from.

use std::collections::BTreeSet;

use crate::dims::NONE;
use crate::emit::emit;
use crate::finding::{Finding, FindingKind, Limits};
use crate::ir::VarId;
use crate::lower::{Class, Flat, Lowering, Models, Var, in_order, point, too_large};
use crate::machine::held;
use crate::names::PATH;
use crate::order::{Plan, Unordered, order};
use crate::program::Program;
use crate::project::Project;
use crate::units::Units;

/// A project ready to run, any number of times and at any times.
#[derive(Clone, Debug)]
pub struct Compiled {
    flat: Flat,
    program: Program,
    limits: Limits,
    /// For each place in memory, whether it holds a number that a person wrote.
    numbers: Vec<bool>,
    /// For each fixed delay, where its times are, how many it has, and what to
    /// say of it if there is no room for it.
    delays: Vec<(u32, u32, Finding)>,
}

/// What is made of a project, and what there is to say of it.
#[derive(Clone, Debug)]
pub struct Checked {
    /// The model that runs, or all there is to say of it if it cannot.
    pub compiled: Result<Compiled, Vec<Finding>>,
    /// All there is to say of every model: as it is written, and of what it
    /// means. What the model that runs does not use, as a model or as the
    /// equation of an input that is given its value, is told of as if its model
    /// ran by itself.
    pub findings: Vec<Finding>,
    /// What there is to say of the units of every model, and of those that the
    /// project declares. None of it stops a model, and it is there for one that
    /// cannot run too.
    pub units: Vec<Finding>,
}

/// Compiles a project and checks its units, and looks at the models that the one
/// that runs does not use too.
pub fn check(project: &Project) -> Checked {
    let limits = Limits::default();
    let mut models = Models::new(project, limits);
    let mut units = Units::new(project);
    let mut findings = models.notes();
    let mut of_units = units.of_texts();
    let compiled = models.main().and_then(|main| {
        let lowered = models.lower(main);
        of_units.extend(units.check(&lowered.flat));
        finish(project, lowered, limits, emit)
    });
    findings.extend_from_slice(match &compiled {
        Ok(compiled) => compiled.warnings(),
        Err(wrong) => wrong,
    });
    while let Some((model, given)) = models.next() {
        let lowered = models.lower(model);
        of_units.extend(told(project, model, &given, units.check(&lowered.flat)));
        let inputs = given.as_deref().unwrap_or_default();
        let found = match put_in_order(project, lowered, &limits, inputs) {
            Ok((flat, _)) => flat.warnings,
            Err(wrong) => wrong,
        };
        findings.extend(told(project, model, &given, found));
    }
    Checked {
        compiled,
        findings: in_order(project, findings),
        units: in_order(project, of_units),
    }
}

/// What there is to say of the units of a project, for a host that does not want
/// it compiled.
pub fn check_units(project: &Project) -> Vec<Finding> {
    let mut models = Models::new(project, Limits::default());
    let mut units = Units::new(project);
    let mut findings = units.of_texts();
    if let Ok(main) = models.main() {
        findings.extend(units.check(&models.lower(main).flat));
    }
    while let Some((model, given)) = models.next() {
        let found = units.check(&models.lower(model).flat);
        findings.extend(told(project, model, &given, found));
    }
    in_order(project, findings)
}

/// What is told of what was found in a model by itself. Of one that is used,
/// that is only what its inputs that are `given` a value would be if nothing gave
/// them one: none has to be something then.
fn told(
    project: &Project,
    model: usize,
    given: &Option<Vec<u32>>,
    mut found: Vec<Finding>,
) -> Vec<Finding> {
    if let Some(given) = given {
        let model = &project.models[model];
        found.retain(|f| {
            let is_it = |&i: &u32| f.variable.as_ref() == Some(&model.variables[i as usize].name);
            f.model == model.name && f.kind != FindingKind::NoEquation && given.iter().any(is_it)
        });
    }
    found
}

/// Compiles a project, or says all that is wrong with it.
pub fn compile(project: &Project) -> Result<Compiled, Vec<Finding>> {
    compile_within(project, Limits::default())
}

/// Compiles a project that may be no larger than some limits.
pub(crate) fn compile_within(project: &Project, limits: Limits) -> Result<Compiled, Vec<Finding>> {
    compile_by(&mut Models::new(project, limits), project, limits, emit)
}

/// Compiles a project with nothing shared between its equations.
#[cfg(test)]
pub(crate) fn compile_alone(project: &Project, limits: Limits) -> Result<Compiled, Vec<Finding>> {
    let emit = crate::emit::emit_alone;
    compile_by(&mut Models::new(project, limits), project, limits, emit)
}

/// Puts a model's variables in order, or says all there is to say of it if it
/// cannot run. A circle that goes by any of its `inputs` is told of that one.
fn put_in_order(
    project: &Project,
    lowered: Lowering,
    limits: &Limits,
    inputs: &[u32],
) -> Result<(Flat, Plan), Vec<Finding>> {
    let Lowering {
        mut flat,
        mut findings,
        is_whole,
    } = lowered;
    if is_whole {
        // Those that something is wrong with have no equations, and leave no
        // circle where there is none.
        match order(&mut flat, limits) {
            Ok(plan) if findings.is_empty() => return Ok((flat, plan)),
            Ok(_) => {}
            Err(wrong) => {
                // A circle that there is at every step is one as the run starts
                // too, and is told once.
                let mut steps: Vec<BTreeSet<VarId>> = Vec::new();
                for w in &wrong {
                    if let Unordered::Circle(vars, false) = w {
                        steps.push(vars.iter().copied().collect());
                    }
                }
                let is_told = |w: &Unordered| match w {
                    Unordered::Circle(vars, true) => {
                        steps.contains(&vars.iter().copied().collect())
                    }
                    _ => false,
                };
                let wrong = wrong.into_iter().filter(|w| !is_told(w));
                findings.extend(wrong.map(|w| unordered(project, &flat, w, limits, inputs)));
            }
        }
    }
    findings.append(&mut flat.warnings);
    Err(in_order(project, findings))
}

fn compile_by(
    models: &mut Models,
    project: &Project,
    limits: Limits,
    emit: fn(&Flat, &Plan, &Limits) -> Program,
) -> Result<Compiled, Vec<Finding>> {
    let main = models.main()?;
    finish(project, models.lower(main), limits, emit)
}

fn finish(
    project: &Project,
    lowered: Lowering,
    limits: Limits,
    emit: fn(&Flat, &Plan, &Limits) -> Program,
) -> Result<Compiled, Vec<Finding>> {
    let (flat, plan) = put_in_order(project, lowered, &limits, &[])?;
    let program = emit(&flat, &plan, &limits);
    let mut numbers = vec![false; program.image.len()];
    // The equations as they are written: one that was taken apart may come to a
    // number at an element.
    for (var, slot) in flat
        .vars
        .iter()
        .zip(&program.slots)
        .filter(|(var, _)| var.written)
    {
        for e in flat
            .equations(var.equations)
            .iter()
            .filter(|e| flat.is_written_number(e))
        {
            let elements = (0..e.points())
                .map(|k| flat.element(e, k))
                .filter(|&e| e != NONE);
            elements.for_each(|e| numbers[(slot.at + e) as usize] = true);
        }
    }
    let delayed = flat
        .vars
        .iter()
        .enumerate()
        .filter(|(_, var)| var.class == Class::Delayed);
    let delays = delayed.map(|(v, var)| {
        let times = program.slots[var.tables.0 as usize].at;
        (
            times,
            var.len,
            flat.finding(
                project,
                VarId(v as u32),
                FindingKind::TooLarge,
                None,
                String::new(),
            ),
        )
    });
    let delays = delays.collect();
    Ok(Compiled {
        flat,
        program,
        limits,
        numbers,
        delays,
    })
}

/// What is said of variables that have no order: whose equations a person has
/// to look at, and what those are.
fn unordered(
    project: &Project,
    flat: &Flat,
    wrong: Unordered,
    limits: &Limits,
    inputs: &[u32],
) -> Finding {
    let (kind, vars, at_start) = match wrong {
        Unordered::Circle(vars, at_start) => (FindingKind::Circle, vars, at_start),
        Unordered::TooLarge(vars) => (FindingKind::TooLarge, vars, false),
    };
    let mut told: Vec<VarId> = vars.iter().map(|&v| flat.in_text(project, v)).collect();
    // A circle that leaves a function goes through the equation that calls it,
    // and that is where it can be undone. One that does not is of the
    // function's own variables, which have the names they are given there.
    let outermost = told.iter().map(|&v| flat.depth(v)).min().unwrap_or(0);
    let written = told.iter().any(|&v| flat.var(v).written);
    told.retain(|&v| flat.var(v).written || !written && flat.depth(v) == outermost);
    let name = |v: VarId| {
        if written {
            flat.name(v)
        } else {
            flat.names.str(flat.var(v).name).to_string()
        }
    };
    let least = told
        .iter()
        .copied()
        // The model's own variables are the first there are, in its order.
        .min_by_key(|&v| (!inputs.contains(&v.0), flat.depth(v), name(v)));
    let Some(first) = least else {
        unreachable!("what has no order is some variables")
    };
    let message = if kind == FindingKind::Circle {
        let mut way: Vec<String> = told.into_iter().map(name).collect();
        way.dedup();
        if way.len() == 1 {
            way.extend_from_within(..);
        }
        let of = if at_start {
            "the initial value of "
        } else {
            ""
        };
        format!(
            "{of}'{}' depends on itself at one time: {}",
            name(first),
            way.join(" \u{2192} ")
        )
    } else {
        too_large(limits)
    };
    flat.finding(project, first, kind, None, message)
}

impl Compiled {
    /// What there is to say of a project that runs: of a read past the end of a
    /// dimension, a table that is not one and that nothing uses, and a
    /// connection of a module to nothing.
    pub fn warnings(&self) -> &[Finding] {
        &self.flat.warnings
    }

    /// Where the time is, whatever a model has by that name.
    pub const TIME: u32 = 0;

    /// Every value a person can ask for and its place in memory: the clock's,
    /// then the variables' in the order of their names, a module's where the
    /// module's name is. They are named `time`, `x`, `module·x`, `x[a,b]`: the
    /// names are canonical, and the last subscript goes fastest. An array of one
    /// element is named as one value is, without a subscript. A model's own
    /// variable has a name of the clock's if there is one. No other number is a
    /// place to ask a run for.
    pub fn values(&self) -> Vec<(String, u32)> {
        let is_shown = |var: &Var| var.written && matches!(var.class, Class::Value | Class::Stock);
        let shown = (0..self.flat.vars.len()).filter(|&v| is_shown(&self.flat.vars[v]));
        let mut shown: Vec<(String, usize)> = shown
            .map(|v| (self.flat.name(VarId(v as u32)), v))
            .collect();
        shown.sort_by(|a, b| a.0.split(PATH).cmp(b.0.split(PATH)));
        let mut out = Vec::new();
        for (name, v) in shown {
            let var = &self.flat.vars[v];
            let at = self.program.slots[v].at;
            if var.len == 1 {
                out.push((name, at));
                continue;
            }
            // By the dimensions as they were declared, which are not always as
            // they are kept.
            let kept = |declared: usize| {
                var.declared
                    .iter()
                    .position(|&d| usize::from(d) == declared)
                    .unwrap_or(declared)
            };
            let order: Vec<usize> = (0..var.dims.len()).map(kept).collect();
            let dims: Vec<_> = order.iter().map(|&k| var.dims[k]).collect();
            for e in 0..var.len {
                let mut on = vec![0; dims.len()];
                let mut names = Vec::with_capacity(dims.len());
                for ((&k, d), p) in order.iter().zip(&dims).zip(point(e, &dims)) {
                    on[k] = p;
                    names.push(self.flat.dims.element_name(d.dim, p, &self.flat.names));
                }
                let element = var.dims.iter().zip(on).fold(0, |n, (d, p)| n * d.len + p);
                out.push((format!("{name}[{}]", names.join(",")), at + element));
            }
        }
        let clock = ["time", "dt", "initial_time", "final_time"]
            .into_iter()
            .zip(Self::TIME..);
        let clock = clock.filter(|c| out.iter().all(|v| v.0 != c.0));
        let clock: Vec<(String, u32)> = clock.map(|(n, at)| (n.to_string(), at)).collect();
        out.splice(0..0, clock);
        out
    }

    /// Whether a place holds a number that is written in the model, for an
    /// element or for all of a variable: what a run may be given another of.
    pub fn is_number(&self, place: u32) -> bool {
        self.numbers.get(place as usize).copied().unwrap_or(false)
    }

    pub(crate) fn program(&self) -> &Program {
        &self.program
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// What to say if there is no room for all that the fixed delays hold, of
    /// the one that holds the most, by the memory of a run that has started:
    /// how long a delay is can be known only then.
    pub(crate) fn crowded(&self, memory: &[f64]) -> Option<Finding> {
        let clock = [0, 1, 2, 3].map(|c| memory[c]);
        let most = self.limits.numbers;
        let holds = self.delays.iter().map(|(at, len, finding)| {
            let times = &memory[*at as usize..][..*len as usize];
            (times.iter().map(|&t| held(clock, t)).sum::<f64>(), finding)
        });
        let holds: Vec<(f64, &Finding)> = holds.collect();
        let total: f64 = holds.iter().map(|h| h.0).sum();
        let (_, largest) = holds.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        (total > most as f64).then(|| Finding {
            message: format!(
                "with this delay the model would hold {total} numbers of the past, and the most there can be is {most}"
            ),
            ..largest.clone()
        })
    }
}
