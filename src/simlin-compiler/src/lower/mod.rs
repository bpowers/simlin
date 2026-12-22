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
mod conveyor;
mod equation;
mod expand;
mod expression;
mod library;
mod models;
mod notes;
mod past_end;
mod reads;
mod reference;

use crate::finding::{Finding, FindingKind, Limits, Misread, Place};
use crate::ir::{Axis, AxisId, AxisSet, ExprId, Exprs, Op, VarId, points};
use crate::names::HIDDEN;
use crate::project::Project;
use crate::table::Table;
use simlin_base::dimensions::Dims;
use simlin_base::names::{Map, Names, PATH, Sym};
use simlin_base::parse::{Ast, Node, NodeId, Span};

pub use conveyor::FlatConveyor;
pub use equation::{pin, point};
#[cfg(test)]
pub use library::functions as library_functions;
pub use notes::element_name;
pub use reads::{Read, Reads, reads};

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
    /// What is on the belt of a conveyor: `equations` have it go on, `initial`
    /// load it, and `tables.0` is its conveyor in `Flat::conveyors`.
    Belt,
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

impl Var {
    /// Where in `dims` a dimension is, by where it was declared.
    fn kept(&self, declared: usize) -> usize {
        let at = self
            .declared
            .iter()
            .position(|&d| usize::from(d) == declared);
        at.unwrap_or(declared)
    }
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

/// A text that a person wrote: one clause of a variable, or its initial
/// equation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Text {
    pub var: VarId,
    pub clause: u32,
    pub initial: bool,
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
    /// The text that its operations' spans are in. It is that of the variable
    /// it was made for, if it was made for one, and for what is given to a
    /// function that of the variable that calls it. A stock's flows and a
    /// module's connection have none.
    pub text: Option<Text>,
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
    /// The model, an index into the models read: the project's own come first.
    pub model: usize,
    /// Its first variable; the model's are from there on, in order.
    pub first: u32,
    /// What the names of its variables start with.
    pub prefix: String,
    /// The module it is of, or the variable whose equation calls it; none for a
    /// model that is not used in another.
    pub by: Option<VarId>,
    /// The models being expanded, this one last.
    path: Vec<usize>,
    /// The variables, by index in the model, that take their value from
    /// outside.
    pub bound: Vec<u32>,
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
    pub conveyors: Vec<FlatConveyor>,
    /// What conveyors keep from step to step besides their belts, such as the part of a
    /// unit that has come.
    pub kept: Vec<VarId>,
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

    /// What each element of a variable has after the variable's name, and its
    /// number, in the order of the dimensions as they were declared, which is
    /// not always the order they are kept in. One of one element is named as one
    /// value is, without a subscript.
    pub fn elements(&self, v: VarId) -> impl Iterator<Item = (String, u32)> + '_ {
        let var = self.var(v);
        let order: Vec<usize> = (0..var.dims.len()).map(|d| var.kept(d)).collect();
        let dims: Vec<Axis> = order.iter().map(|&k| var.dims[k]).collect();
        (0..var.len).map(move |e| {
            if var.len == 1 {
                return (String::new(), 0);
            }
            let mut on = vec![0; dims.len()];
            let mut names = Vec::with_capacity(dims.len());
            for ((&k, d), p) in order.iter().zip(&dims).zip(point(e, &dims)) {
                on[k] = p;
                names.push(self.dims.element_name(d.dim, p, &self.names));
            }
            let element = var.dims.iter().zip(on).fold(0, |n, (d, p)| n * d.len + p);
            (format!("[{}]", names.join(",")), element)
        })
    }

    /// What one element of a variable has after the variable's name
    /// ([`Self::elements`]).
    pub fn subscripts(&self, v: VarId, element: u32) -> String {
        let var = self.var(v);
        if var.len == 1 {
            return String::new();
        }
        let on = point(element, &var.dims);
        let name = |d: usize| {
            let k = var.kept(d);
            self.dims.element_name(var.dims[k].dim, on[k], &self.names)
        };
        let names: Vec<String> = (0..on.len()).map(name).collect();
        format!("[{}]", names.join(","))
    }

    /// For a variable that nobody wrote, the names from the function called in
    /// the equation it was made for to its own. The name it was given has them
    /// ([`crate::names::hidden`]).
    fn path(&self, v: VarId) -> Option<Vec<String>> {
        let owner = self.name(self.var(v).owner);
        let name = self.name(v);
        let rest = name.trim_start_matches(HIDDEN).strip_prefix(&owner)?;
        Some(rest.split(PATH).skip(2).map(str::to_string).collect())
    }

    /// The function called in the equation that a variable nobody wrote was made
    /// for, the outermost where one calls another.
    pub fn called(&self, v: VarId) -> Option<String> {
        self.path(v)?.into_iter().next()
    }

    /// Whether what a variable's equation says is a function's own, and not a
    /// part of an equation that a person wrote: what is made for one is a part
    /// of it, and so is the argument that a parameter stands for.
    pub fn is_inside(&self, v: VarId) -> bool {
        let var = self.var(v);
        let scope = &self.scopes[var.scope as usize];
        let is_argument = || !var.made && scope.bound.contains(&(v.0 - scope.first));
        match self.path(v).filter(|_| !var.written) {
            Some(path) => path.len() > 2 || path.len() == 2 && !is_argument(),
            None => false,
        }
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
            variable: Some(variable),
            place,
            ..Finding::of_model(kind, &model.name, message)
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
    misread: Option<Misread>,
}

impl Fault {
    /// One that is at no place in a text.
    fn of_all(kind: FindingKind, message: impl Into<String>) -> Box<Fault> {
        Box::new(Fault {
            kind,
            span: None,
            message: message.into(),
            misread: None,
        })
    }

    /// The same at a place in a text.
    fn at(mut self: Box<Fault>, span: Span) -> Box<Fault> {
        self.span = Some(span);
        self
    }

    /// The same, for a host to say in words of its own.
    fn of(mut self: Box<Fault>, misread: Misread) -> Box<Fault> {
        self.misread = Some(misread);
        self
    }

    /// The same of what no text says: a stock's flow, or a connection.
    fn nowhere(mut self: Box<Fault>) -> Box<Fault> {
        self.span = None;
        self
    }
}

/// What is lowered, or why it is not: in a box, since an equation is as many
/// calls deep as it has terms, and each has room for this.
type Lowered<T> = Result<T, Box<Fault>>;

/// What is wrong with a variable, and in which of its texts if it is in one: a
/// clause, and whether its initial equation.
type Failed = (Option<(usize, bool)>, Box<Fault>);

fn fault<T>(kind: FindingKind, span: Span, message: impl Into<String>) -> Lowered<T> {
    Err(Fault::of_all(kind, message).at(span))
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
    /// Whether what it goes through is lined up with the dimensions of the equation:
    /// for an array function where one value belongs, whose stars are where they
    /// would be in a variable over what the equation is over.
    lined: bool,
    /// The references in it that are to an array where the equation is, by its name or
    /// by the name of the equation's dimension.
    here: Vec<Here>,
}

/// A reference to an array where the equation is.
struct Here {
    span: Span,
    /// The subscripts that say so, and none where the array's name does, which has so
    /// many dimensions.
    subscripts: Vec<Span>,
    dimensions: usize,
}

impl Inner {
    /// The set of the axes it goes through.
    fn axes(&self) -> AxisSet {
        self.through.iter().fold(0, |set, &a| set | 1 << a)
    }
}

/// A project whose models are read, each once, to be made into flat lists of
/// variables: that of the model that runs, and those of the models it does not
/// use.
pub struct Models<'a>(Lower<'a>);

struct Lower<'a> {
    project: &'a Project,
    limits: Limits,
    names: Names,
    ast: Ast,
    /// The project's models, and after them those of the module functions it
    /// calls.
    models: Vec<models::Model>,
    /// How many tables the project's models have as they are written: the first
    /// of any flat list's.
    tables: usize,
    by_name: Map<Sym, usize>,
    /// The models that are called as functions.
    calls: Map<Sym, usize>,
    /// The models whose name a later one has.
    hides: Vec<usize>,
    /// For each model that was made into a flat list, by itself or in another,
    /// the variables that were given their value in every use, by index: nobody
    /// has looked at their own texts. `None` for one that nobody has looked at.
    given: Vec<Option<Vec<u32>>>,
    flat: Flat,
    findings: Vec<Finding>,
    axes: Axes,
    /// The text being lowered, for the equations that are made of it.
    text: Option<Text>,
    /// Whether the subscript worked out last is before the first element, if it
    /// is a number that is no element.
    before: Option<bool>,
    /// What was made for conveyors so far.
    made: conveyor::Made,
    /// The variables whose equations are still to be lowered.
    todo: Vec<VarId>,
    /// How many expansions have been given names.
    hidden: usize,
    /// The numbers the model holds so far, and whether that is more than there
    /// is room for: then nothing more is made.
    size: u64,
    full: bool,
    /// The way round a circle of models, till the module of the model that runs
    /// which it is in is told of it.
    circle: Option<String>,
}

/// A model as a flat list, and all that is wrong with it but for the order of
/// its variables, which is looked for next. A list that something is wrong with
/// has every variable, some of them without equations.
pub struct Lowering {
    pub flat: Flat,
    pub findings: Vec<Finding>,
    /// Whether the variables' order can be looked for: every one was lowered.
    pub is_whole: bool,
}

impl<'a> Lower<'a> {
    fn new(project: &'a Project, limits: Limits) -> Lower<'a> {
        let mut names = Names::default();
        let dims = Dims::new(&project.dimensions, &mut names);
        let mut l = Lower {
            project,
            limits,
            names,
            ast: Ast::default(),
            models: Vec::new(),
            tables: 0,
            by_name: Map::default(),
            calls: Map::default(),
            hides: Vec::new(),
            given: Vec::new(),
            flat: Flat {
                dims,
                ..Flat::default()
            },
            findings: Vec::new(),
            axes: Axes::default(),
            text: None,
            before: None,
            made: conveyor::Made::default(),
            todo: Vec::new(),
            hidden: 0,
            size: 0,
            full: false,
            circle: None,
        };
        l.check_dimensions();
        for m in &project.models {
            l.read_model(m);
        }
        l.tables = l.flat.tables.len();
        l.given = vec![None; l.models.len()];
        for &hidden in &l.hides {
            l.given[hidden] = Some(Vec::new());
        }
        l
    }
}

impl<'a> Models<'a> {
    /// Reads a project's models.
    pub fn new(project: &'a Project, limits: Limits) -> Models<'a> {
        Models(Lower::new(project, limits))
    }

    /// The model that runs, by its place among the models, or what is wrong with
    /// the project if there is none such.
    pub fn main(&mut self) -> Result<usize, Vec<Finding>> {
        let l = &mut self.0;
        let name = &l.project.main;
        if let Some(&main) = l.by_name.get(&l.names.sym(name)) {
            return Ok(main);
        }
        let message = format!("there is no model named '{name}'");
        let mut wrong = std::mem::take(&mut l.findings);
        wrong.push(Finding::of_model(FindingKind::UnknownModel, "", message));
        Err(wrong)
    }

    /// What there is to know of every model as it is written.
    pub fn notes(&mut self) -> Vec<Finding> {
        self.0.notes()
    }

    /// The next model there is something to say of that was not looked at: one
    /// that none of those lowered so far is or uses, or one that they do, with
    /// the inputs that they all give a value, whose own texts are still to be
    /// looked at.
    pub fn next(&self) -> Option<(usize, Option<Vec<u32>>)> {
        self.0.next()
    }

    /// Makes a model into a flat list. What is wrong with the project itself is
    /// among what is wrong with the first.
    pub fn lower(&mut self, main: usize) -> Lowering {
        let l = &mut self.0;
        l.todo.clear();
        l.made = conveyor::Made::default();
        (l.hidden, l.size, l.full) = (0, 0, false);
        let scope = l.expand(main, String::new(), Vec::new(), Vec::new(), None);
        l.connect_all(scope);
        while !l.full
            && let Some(v) = l.todo.pop()
        {
            l.lower_var(v);
        }
        if l.findings.is_empty() {
            l.check_work();
        }
        l.warn_of_tables();
        for scope in &l.flat.scopes {
            // Those of the library come after the project's.
            match l.given.get_mut(scope.model) {
                Some(Some(given)) => given.retain(|i| scope.bound.contains(i)),
                Some(given) => *given = Some(scope.bound.clone()),
                None => {}
            }
        }
        let mut flat = Flat {
            names: std::mem::take(&mut l.names),
            ..std::mem::take(&mut l.flat)
        };
        if l.next().is_some() {
            l.names = flat.names.clone();
            l.flat.dims = flat.dims.clone();
            l.flat.tables = flat.tables[..l.tables].to_vec();
        }
        let mut warnings = std::mem::take(&mut flat.warnings);
        warnings.extend(past_end::reads_of_none(&flat, l.project));
        flat.warnings = in_order(l.project, warnings);
        Lowering {
            flat,
            findings: std::mem::take(&mut l.findings),
            is_whole: !l.full,
        }
    }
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
    let mut told: Vec<Finding> = Vec::with_capacity(findings.len());
    for f in findings {
        let same = told.iter().rev().take_while(|t| key(t) == key(&f));
        if !same.into_iter().any(|t| *t == f) {
            told.push(f);
        }
    }
    told
}

impl Lower<'_> {
    fn next(&self) -> Option<(usize, Option<Vec<u32>>)> {
        if let Some(unused) = self.given.iter().position(|given| given.is_none()) {
            return Some((unused, None));
        }
        let says_more = |c: &models::Clause| {
            let number = |n: NodeId| matches!(self.ast.node(n), Node::Number(_));
            c.initial.is_some() || c.equation.is_some_and(|n| !number(n))
        };
        self.given.iter().enumerate().find_map(|(m, given)| {
            let vars = &self.models[m].vars;
            // A stock has its flows beside its text.
            let has_text = |&i: &u32| {
                let var = &vars[i as usize];
                !var.garbled.is_empty()
                    || matches!(
                        var.kind,
                        models::VarKind::Stock(..) | models::VarKind::Conveyor
                    )
                    || var.clauses.iter().any(says_more)
            };
            let given = given.iter().flatten().copied().filter(has_text);
            let given: Vec<u32> = given.collect();
            (!given.is_empty()).then_some((m, Some(given)))
        })
    }

    fn check_dimensions(&mut self) {
        let most = self.limits.numbers;
        let mut seen = Map::default();
        let mut say = |kind, message: String| {
            self.findings.push(Finding::of_model(kind, "", message));
        };
        for (declared, (name, len)) in self.project.dimensions.iter().zip(self.flat.dims.sizes()) {
            let name_as_written = &declared.name;
            if u64::from(len) > most {
                let text = format!(
                    "the dimension '{name_as_written}' has {len} elements, and the most there can be is {most}"
                );
                say(FindingKind::TooLarge, text);
            }
            if let Some(other) = seen.insert(name, name_as_written) {
                let message = models::of_one_name("dimensions", other, name_as_written);
                say(FindingKind::Duplicate, message);
            }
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
                    let fault = Fault::of_all(FindingKind::TooLarge, too_large(&self.limits));
                    return self.report(e.var, None, &fault);
                }
                exprs.parts(x, &mut |x| todo.push((x, along)));
            }
        }
    }

    /// Says what is wrong with each table that nothing is looked up in: one
    /// that is used is broken by now.
    fn warn_of_tables(&mut self) {
        for v in (0..self.flat.vars.len() as u32).map(VarId) {
            if self.flat.var(v).class == Class::Table {
                for (_, fault) in self.faults_of(v).to_vec() {
                    self.warn(v, fault.kind, None, fault.message);
                }
            }
        }
    }

    /// Records something to say of a variable, which has its value all the
    /// same.
    fn warn(&mut self, v: VarId, kind: FindingKind, place: Option<Place>, message: String) {
        let finding = self.flat.finding(self.project, v, kind, place, message);
        self.flat.warnings.push(finding);
    }

    /// What is wrong with a variable as it is written.
    fn faults_of(&self, v: VarId) -> &[Failed] {
        let var = self.flat.var(v);
        let scope = &self.flat.scopes[var.scope as usize];
        let variables = &self.models[scope.model].vars;
        &variables[(v.0 - scope.first) as usize].faults
    }

    /// Records what is wrong with a variable, which has no value from then on.
    /// `text` is which of its texts the fault is in: a clause, and whether its
    /// initial equation.
    fn report(&mut self, v: VarId, text: Option<(usize, bool)>, fault: &Fault) {
        self.flat.vars[v.0 as usize].class = Class::Broken;
        let place = text.zip(fault.span).map(|((clause, initial), span)| Place {
            clause,
            initial,
            span,
        });
        let finding = self
            .flat
            .finding(self.project, v, fault.kind, place, fault.message.clone());
        self.findings.push(Finding {
            misread: fault.misread.clone(),
            ..finding
        });
    }
}

/// A list of things as a sentence has it.
pub fn listed(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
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
