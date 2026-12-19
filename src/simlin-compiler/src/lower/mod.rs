// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project to one flat list of arrayed variables, each with its equations as
//! expressions.
//!
//! Everything that is a model of its own in the text -- a module, a macro, a
//! `SMTH1` -- is expanded where it is used into variables like any other
//! (`expand`). So is everything that needs a value of its own to work:
//! `PREVIOUS` is a state that takes its argument's value at the end of each
//! step, `INIT` a value taken once as the run starts, and an array function a
//! variable over the dimensions of its result (`array`). An expansion inside an
//! equation for a whole array is one set of variables over the array's
//! dimensions.

mod array;
mod equation;
mod expand;
mod expression;
mod library;
mod models;
mod past_end;
mod reference;

use crate::dims::Dims;
use crate::finding::{Finding, FindingKind, Limits, Place};
use crate::ir::{Axis, AxisId, AxisSet, ExprId, Exprs, Op, VarId, points};
use crate::names::{Map, Names, Sym};
use crate::parse::{Ast, Span};
use crate::project::Project;
use crate::table::Table;

pub use equation::{pin, point};

/// How a variable gets its value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// Computed from others at each time.
    Value,
    /// Integrated: `equations` are its net flow, `initial` where it starts.
    Stock,
    /// Taken at the end of each step for the next: `equations` are what is
    /// taken, `initial` the first.
    Previous,
    /// What was a fixed time ago: `equations` are what is delayed, `initial`
    /// what holds until then, and `tables.0` is the variable that holds how
    /// long.
    Delayed,
    /// Taken once, as the run starts: `initial` is it.
    Initial,
    /// None: it is lookup tables, one or one for each element.
    Table,
    /// None: it is a module's name.
    Module,
    /// None: there is something wrong with it.
    Broken,
}

/// A run of equations in `Flat::equations`: the first, and the one after the
/// last.
pub type Range = (u32, u32);

/// A variable of the flat project.
#[derive(Clone, Debug)]
pub struct Var {
    /// The use of a model it is in, an index into `Flat::scopes`.
    pub scope: u32,
    /// Its name in that model.
    pub name: Sym,
    pub class: Class,
    /// The dimensions it is over: first those of the equation its model is
    /// expanded in, then its own.
    pub dims: Vec<Axis>,
    /// How many elements it has.
    pub len: u32,
    pub equations: Range,
    /// What holds as the run starts, where that is something else.
    pub initial: Range,
    /// The first of its tables in `Flat::tables` and how many there are: none,
    /// one for all, or one for each element.
    pub tables: (u32, u32),
    /// Whether it is in the model that runs or a module of it. What a function
    /// is expanded to is not.
    pub written: bool,
    /// Whether no model has it: it was made on the way to another's value.
    pub made: bool,
    /// The variable whose equation it was made for, itself if it is `written`.
    pub owner: VarId,
    /// Which of its dimensions, as they were declared, each of `dims` is; empty
    /// where they are in that order.
    pub declared: Vec<u8>,
}

/// The elements of its variable that an equation gives values to, one for each
/// point of its outer axes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// Every one, in order.
    All,
    One(u32),
    /// Those a list in `Flat::parts` says, `NONE` for a point that is another
    /// equation's.
    Part(u32),
}

/// One equation: an expression over `axes`, the first `outer` of them the
/// elements it gives values to.
#[derive(Clone, Debug)]
pub struct Equation {
    pub var: VarId,
    pub target: Target,
    pub axes: Vec<Axis>,
    pub outer: u32,
    pub x: ExprId,
    /// Whether its text says no more than what is there: a number that `x` is
    /// is then one that a person wrote, and not one that a function comes to.
    pub written: bool,
}

impl Equation {
    /// How many points its outer axes have. They are elements of a variable, so
    /// there is room for the number.
    pub fn points(&self) -> u32 {
        self.axes[..self.outer as usize]
            .iter()
            .map(|a| a.len)
            .product()
    }
}

/// One use of a model.
#[derive(Clone, Debug)]
pub struct Scope {
    /// The model, an index into the models read.
    model: usize,
    /// Its first variable; the model's are from there on, in order.
    first: u32,
    /// What the names of its variables start with.
    prefix: String,
    /// The models being expanded, this one last.
    path: Vec<usize>,
    /// The variables, by index in the model, that take their value from
    /// outside.
    bound: Vec<u32>,
    /// The dimensions of the equation it is expanded in.
    outer: Vec<Axis>,
    /// The modules in it, by index in the model, and the scope of each.
    children: Vec<(u32, u32)>,
}

/// A project as one list of variables.
#[derive(Clone, Default, Debug)]
pub struct Flat {
    pub names: Names,
    pub vars: Vec<Var>,
    pub equations: Vec<Equation>,
    pub parts: Vec<Vec<u32>>,
    pub exprs: Exprs,
    pub tables: Vec<Table>,
    pub dims: Dims,
    pub scopes: Vec<Scope>,
    /// What there is to say of a project that runs all the same.
    pub warnings: Vec<Finding>,
}

impl Flat {
    pub fn var(&self, v: VarId) -> &Var {
        &self.vars[v.0 as usize]
    }

    pub fn equations(&self, range: Range) -> &[Equation] {
        &self.equations[range.0 as usize..range.1 as usize]
    }

    /// Whether an equation is only a number for each of its elements: those are
    /// in memory from the start, and nothing computes them.
    pub fn is_number(&self, e: &Equation) -> bool {
        let var = self.var(e.var);
        var.class == Class::Value
            && var.initial == (0, 0)
            && matches!(self.exprs.op(e.x), Op::Const(_))
    }

    /// Whether an equation is a number that a person wrote for its elements.
    pub fn is_written_number(&self, e: &Equation) -> bool {
        e.written && self.is_number(e)
    }

    /// The element of its variable an equation gives a value to at a point of
    /// its outer axes, or `NONE`.
    pub fn element(&self, e: &Equation, point: u32) -> u32 {
        match e.target {
            Target::All => point,
            Target::One(element) => element,
            Target::Part(p) => self.parts[p as usize][point as usize],
        }
    }

    /// A variable's name with the modules it is in before it.
    pub fn name(&self, v: VarId) -> String {
        let var = self.var(v);
        format!(
            "{}{}",
            self.scopes[var.scope as usize].prefix,
            self.names.str(var.name)
        )
    }

    /// How many uses of models a variable is inside, the model that runs
    /// included.
    pub fn depth(&self, v: VarId) -> usize {
        self.scopes[self.var(v).scope as usize].path.len()
    }

    /// The variable that a person wrote and that what is said of `v` is about,
    /// a function they wrote included: itself, or the one whose equation it was
    /// made for.
    pub fn in_text(&self, project: &Project, mut v: VarId) -> VarId {
        while self.var(v).made
            || self.scopes[self.var(v).scope as usize].model >= project.models.len()
        {
            v = self.var(v).owner;
        }
        v
    }

    /// What is wrong with a variable, told of the one that a person wrote.
    pub fn finding(
        &self,
        project: &Project,
        v: VarId,
        kind: FindingKind,
        place: Option<Place>,
        message: String,
    ) -> Finding {
        let told = self.in_text(project, v);
        let scope = &self.scopes[self.var(told).scope as usize];
        let model = &project.models[scope.model];
        let variable = model.variables[(told.0 - scope.first) as usize]
            .name
            .clone();
        // Its own text is no place for what is wrong with something made for
        // it.
        let place = place.filter(|_| told == v);
        Finding {
            kind,
            model: model.name.clone(),
            variable: Some(variable),
            place,
            message,
        }
    }
}

/// What is wrong with an equation, and where in its text. Which text that is,
/// whoever chose it knows.
#[derive(Clone)]
struct Fault {
    kind: FindingKind,
    span: Option<Span>,
    message: String,
}

type Lowered<T> = Result<T, Fault>;

fn fault<T>(kind: FindingKind, span: Span, message: impl Into<String>) -> Lowered<T> {
    Err(Fault {
        kind,
        span: Some(span),
        message: message.into(),
    })
}

/// What a variable, an operation and a table take beside the numbers they hold,
/// in numbers.
const VAR: u64 = 32;
pub const OP: u64 = 4;
const TABLE: u64 = 8;

/// How many models deep one may be used in another.
const DEEPEST: usize = 32;

/// The axes of the equation being lowered. An equation that is lowered on the
/// way to another has its own, all of them.
#[derive(Default)]
struct Axes {
    /// Every one there is, the equation's own first.
    all: Vec<Axis>,
    /// Those in use: the equation's own, and those of what is being lowered.
    taken: AxisSet,
    inner: Inner,
}

impl std::ops::Index<AxisId> for Axes {
    type Output = Axis;

    fn index(&self, a: AxisId) -> &Axis {
        &self.all[a as usize]
    }
}

/// What the innermost reduction or array function goes through.
#[derive(Default)]
struct Inner {
    /// The axes it goes through, in the order it met them.
    through: Vec<AxisId>,
    /// Of those, the ones along which it has ranges whose ends change as the
    /// model runs: the axis of each, which is all of its dimension, and the
    /// first and the last element, from 1 on.
    ranges: Vec<(AxisId, [ExprId; 2])>,
    /// The axes of the requests, while an allocation's priorities are lowered: a
    /// dimension of those goes with the one of these that has its elements.
    partners: AxisSet,
}

impl Inner {
    /// The set of the axes it goes through.
    fn axes(&self) -> AxisSet {
        self.through.iter().fold(0, |set, &a| set | 1 << a)
    }
}

struct Lower<'a> {
    project: &'a Project,
    limits: Limits,
    names: Names,
    ast: Ast,
    /// The project's models, and after them those of the module functions it
    /// calls.
    models: Vec<models::Model>,
    by_name: Map<Sym, usize>,
    /// The models that are called as functions.
    calls: Map<Sym, usize>,
    flat: Flat,
    findings: Vec<Finding>,
    axes: Axes,
    /// The variables whose equations are still to be lowered.
    todo: Vec<VarId>,
    /// How many expansions have been given names.
    hidden: usize,
    /// The numbers the model holds so far, and whether that is more than there
    /// is room for: then nothing more is made.
    size: u64,
    full: bool,
}

/// Lowers a project, or says all that is wrong with it.
pub fn lower(project: &Project, limits: Limits) -> Result<Flat, Vec<Finding>> {
    let mut names = Names::default();
    let dims = Dims::new(&project.dimensions, &mut names);
    let mut l = Lower {
        project,
        limits,
        names,
        ast: Ast::default(),
        models: Vec::new(),
        by_name: Map::default(),
        calls: Map::default(),
        flat: Flat {
            dims,
            ..Flat::default()
        },
        findings: Vec::new(),
        axes: Axes::default(),
        todo: Vec::new(),
        hidden: 0,
        size: 0,
        full: false,
    };
    l.check_dimensions();
    if l.findings.is_empty() {
        l.lower_project();
    }
    if !l.findings.is_empty() {
        return Err(in_order(project, l.findings));
    }
    l.warn_of_tables();
    let mut flat = Flat {
        names: l.names,
        ..l.flat
    };
    let mut warnings = std::mem::take(&mut flat.warnings);
    warnings.extend(past_end::reads_of_none(&flat, project));
    flat.warnings = in_order(project, warnings);
    Ok(flat)
}

/// Findings in the order of the project's text, each once.
pub fn in_order(project: &Project, mut findings: Vec<Finding>) -> Vec<Finding> {
    let key = |f: &Finding| {
        let model = project.models.iter().position(|m| m.name == f.model);
        let number = |v: &String| {
            project.models[model?]
                .variables
                .iter()
                .position(|x| x.name == *v)
        };
        (
            model,
            f.variable.as_ref().and_then(number),
            f.place.map(|p| (p.clause, p.initial, p.span.start)),
        )
    };
    findings.sort_by_key(key);
    findings.dedup();
    findings
}

impl Lower<'_> {
    fn check_dimensions(&mut self) {
        let most = self.limits.numbers;
        let mut seen = Map::default();
        let mut say = |kind, message: String| {
            self.findings.push(Finding {
                kind,
                model: String::new(),
                variable: None,
                place: None,
                message,
            });
        };
        for (declared, (name, len)) in self.project.dimensions.iter().zip(self.flat.dims.sizes()) {
            let name_as_written = &declared.name;
            if u64::from(len) > most {
                let text = format!(
                    "the dimension '{name_as_written}' has {len} elements, and the most there can be is {most}"
                );
                say(FindingKind::TooLarge, text);
            }
            if seen.insert(name, ()).is_some() {
                say(
                    FindingKind::Duplicate,
                    format!("two dimensions are named '{name_as_written}'"),
                );
            }
        }
    }

    fn lower_project(&mut self) {
        for m in &self.project.models {
            self.read_model(m);
        }
        let Some(&main) = self.by_name.get(&self.names.sym(&self.project.main)) else {
            let message = format!("there is no model named '{}'", self.project.main);
            let kind = FindingKind::UnknownModel;
            return self.findings.push(Finding {
                kind,
                model: String::new(),
                variable: None,
                place: None,
                message,
            });
        };
        self.expand(main, String::new(), Vec::new(), Vec::new(), None);
        while !self.full
            && let Some(v) = self.todo.pop()
        {
            self.lower_var(v);
        }
        if self.findings.is_empty() {
            self.check_work();
        }
    }

    /// Makes sure there is room for so many numbers more. Once there is not,
    /// there is none for anything.
    fn room(&mut self, more: u64, span: Span) -> Lowered<()> {
        self.size = self.size.saturating_add(more);
        self.full =
            self.size.saturating_add(self.flat.exprs.len() as u64 * OP) > self.limits.numbers;
        if self.full {
            fault(FindingKind::TooLarge, span, too_large(&self.limits))
        } else {
            Ok(())
        }
    }

    /// Makes sure there is room for what the equations work with: each
    /// operation gives a value for every point of its axes, and a reduction
    /// goes through all it combines, unless it goes a position at a time along one
    /// axis.
    fn check_work(&mut self) {
        let exprs = &self.flat.exprs;
        let widest = self
            .flat
            .equations
            .iter()
            .map(|e| points(&e.axes, set_of(e.axes.len())))
            .max()
            .unwrap_or(0);
        // An operation belongs to one equation, so this is the most that it can
        // come to.
        if widest.saturating_mul(exprs.len() as u64) <= self.limits.numbers {
            return;
        }
        let mut total = 0u64;
        for e in &self.flat.equations {
            let mut todo = vec![(e.x, 0)];
            while let Some((x, along)) = todo.pop() {
                let own = if let Op::Reduce(_, set, _) | Op::Select(set, _) = exprs.op(x) {
                    set
                } else {
                    0
                };
                let along = along
                    | exprs
                        .loop_axis(x, &e.axes, &self.limits)
                        .map_or(0, |a| 1 << a);
                // What is read a position at a time is by a list of where each
                // position is.
                let lists = if along == 0 {
                    0
                } else {
                    points(&e.axes, along)
                };
                let values = points(&e.axes, (exprs.axes(x) | own) & !along);
                total = total.saturating_add(values).saturating_add(lists);
                if total > self.limits.numbers {
                    let (v, span) = (e.var, exprs.span(x));
                    let message = too_large(&self.limits);
                    return self.report(
                        v,
                        None,
                        Fault {
                            kind: FindingKind::TooLarge,
                            span: Some(span),
                            message,
                        },
                    );
                }
                exprs.parts(x, &mut |x| todo.push((x, along)));
            }
        }
    }

    /// Says what is wrong with each table that nothing is looked up in: one
    /// that is used is broken by now.
    fn warn_of_tables(&mut self) {
        for v in (0..self.flat.vars.len() as u32).map(VarId) {
            if self.flat.var(v).class == Class::Table
                && let Some((_, fault)) = self.fault_of(v)
            {
                self.warn(v, fault.kind, fault.message);
            }
        }
    }

    /// Records something to say of a variable, which has its value all the
    /// same.
    fn warn(&mut self, v: VarId, kind: FindingKind, message: String) {
        let finding = self.flat.finding(self.project, v, kind, None, message);
        self.flat.warnings.push(finding);
    }

    /// What is wrong with a variable as it is written, and in which of its
    /// texts.
    fn fault_of(&self, v: VarId) -> Option<(Option<(usize, bool)>, Fault)> {
        let var = self.flat.var(v);
        let scope = &self.flat.scopes[var.scope as usize];
        let variables = &self.models[scope.model].vars;
        variables[(v.0 - scope.first) as usize].fault.clone()
    }

    /// Records what is wrong with a variable, which has no value from then on.
    /// `text` is which of its texts the fault is in: a clause, and whether its
    /// initial equation.
    fn report(&mut self, v: VarId, text: Option<(usize, bool)>, fault: Fault) {
        self.flat.vars[v.0 as usize].class = Class::Broken;
        let place = text.zip(fault.span).map(|((clause, initial), span)| Place {
            clause,
            initial,
            span,
        });
        self.findings.push(
            self.flat
                .finding(self.project, v, fault.kind, place, fault.message),
        );
    }
}

/// The set of the first `n` axes.
pub fn set_of(n: usize) -> AxisSet {
    (1 << n) - 1
}

pub fn too_large(limits: &Limits) -> String {
    format!(
        "this makes the model larger than there is room for, which is {} numbers",
        limits.numbers
    )
}
