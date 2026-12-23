// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The rules of units: what is claimed of each equation.
//!
//! Each equation is walked once. Where the language wants two units to be the
//! same, the walk claims that they are: at once if both are known, or else as a
//! product of unknown units that has to come to nothing. Nothing is tried twice,
//! so all of it takes time in proportion to the equations.

use std::collections::HashSet;

use super::algebra::{ANY, DIMENSIONLESS, Powers, UnitId, Units, include};
use super::{Said, Units as Project};
use crate::belt::Part;
use crate::ir::{
    Access, ArrayFunction, Axis, Binary, ExprId, Index, Op, Reducer, Ternary, Unary, VarId, points,
};
use crate::lower::{Class, Flat};
use crate::project::Variable;
use simlin_base::names::Map;

/// What a claim says are the same.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Why {
    /// A variable's equation, and the variable.
    Equation(ExprId),
    /// Two parts of the first.
    Parts(ExprId, ExprId, ExprId),
    /// The arm of an `IF` that is always taken, and the second, which is not: by
    /// its place among those that were passed over for the first.
    Arms(ExprId, u32),
    /// The quotient of a `SAFEDIV`, and the second, which it gives for none.
    Fallback(ExprId, ExprId),
    /// How long a `DELAY` is, and the time.
    DelayTime(ExprId),
    /// What the root is taken of, and the square of a new unknown.
    Root(ExprId, u32),
    /// A flow, and this stock over the time.
    Flow(VarId),
    /// What an equation of a conveyor comes to, and what that has to have.
    Option(ExprId, Wants),
}

/// The units that a part of a conveyor has to have.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wants {
    Time,
    /// Those of the conveyor.
    Contents(VarId),
    /// Those over the time.
    Flow(VarId),
    /// None: a linear leak takes a fraction of what comes in.
    Fraction,
    /// None over the time: an exponential one takes a fraction in each unit of it.
    Rate,
}

/// How the equations of a flow of a conveyor are to be read, which are not what
/// the flow comes to.
#[derive(Clone, Copy)]
enum Driven {
    /// It has none that counts.
    End,
    /// They are those of this variable, and what the flow asks for.
    Asks(VarId),
    /// They are those of this variable, and the fraction that leaks.
    Leaks(VarId, Wants),
}

/// The variable a claim is made of, and its equation in `Flat::equations` that
/// the claim's operations are in, whose axes they are over.
#[derive(Clone, Copy)]
pub struct At {
    pub var: VarId,
    pub equation: Option<u32>,
}

/// That a product of units is dimensionless.
pub struct Claim {
    pub at: At,
    pub why: Why,
    pub known: UnitId,
    /// Its unknowns, a run of `Checker::unknowns`.
    pub unknowns: (u32, u32),
    /// How many of them are still to be found.
    pub open: u32,
    /// Whether it waits for its turn.
    pub is_ready: bool,
}

/// In place of the number of an unknown where nothing is being claimed.
pub const NOBODY: u32 = u32::MAX;

pub struct Checker<'a> {
    pub project: &'a Project<'a>,
    pub flat: &'a Flat,
    pub units: Units,
    /// The units of each variable, and after them those of each new unknown.
    pub of: Vec<Option<UnitId>>,
    /// Those that are said in terms of a function's parameters.
    in_terms: Map<u32, (&'a Said, u32)>,
    /// The unknown factors of the expression being walked. Each part of it owns
    /// those above where it began, so a product has its operands' side by side
    /// and nothing is copied.
    pub factors: Powers,
    /// Where the expression being walked is.
    pub at: At,
    /// Whether each variable takes its value from outside the use of the model
    /// it is in.
    pub is_port: Vec<bool>,
    /// Set when every claim is made, and expressions are walked again to say
    /// what their units are.
    pub telling: bool,
    /// The claims that are told to be false: what one is about is not to put what
    /// it is a part of in the wrong as well.
    pub told: HashSet<Why>,
    pub claims: Vec<Claim>,
    pub unknowns: Powers,
    /// Room to work out a claim's unknowns in.
    room: Powers,
    /// Claims found false, by what the two sides differ.
    pub untrue: Vec<(At, Why, UnitId)>,
    /// What each unit that stands in for one to be found turned out to be.
    pub stands_for: Map<u32, UnitId>,
    driven: Map<u32, Driven>,
    /// The conveyors by their variables, each by its place in the flat list.
    conveyors: Map<u32, usize>,
    /// Whether each variable was made for a conveyor.
    is_of_conveyor: Vec<bool>,
    /// The equations of conveyors that are not their variable's own, and what
    /// each is of.
    pub options: Map<u32, &'static str>,
}

impl<'a> Checker<'a> {
    /// Makes every claim that a flat list's equations make.
    pub fn new(project: &'a Project<'a>, units: Units, flat: &'a Flat) -> Checker<'a> {
        let count = flat.vars.len();
        let mut c = Checker {
            project,
            flat,
            units,
            of: vec![None; count],
            in_terms: Map::default(),
            factors: Powers::new(),
            at: At {
                var: VarId(0),
                equation: None,
            },
            is_port: vec![false; count],
            telling: false,
            told: HashSet::new(),
            claims: Vec::with_capacity(count),
            unknowns: Powers::with_capacity(count * 2),
            room: Powers::new(),
            untrue: Vec::new(),
            stands_for: Map::default(),
            driven: Map::default(),
            conveyors: Map::default(),
            is_of_conveyor: vec![false; count],
            options: Map::default(),
        };
        c.find_conveyors();
        for scope in &flat.scopes {
            for p in &scope.bound {
                c.is_port[(scope.first + p) as usize] = true;
            }
            let said = project.said.get(scope.model).into_iter().flatten();
            for (v, said) in (scope.first..).zip(said) {
                match said {
                    Some(said) if said.parameters.is_empty() => c.of[v as usize] = Some(said.unit),
                    Some(said) => _ = c.in_terms.insert(v, (said, scope.first)),
                    None => {}
                }
            }
        }
        // What a call is expanded into comes after the call, so from the last
        // use of a model to the first most units are known when they are read.
        let mut end = count as u32;
        for scope in flat.scopes.iter().rev() {
            (scope.first..end).for_each(|v| c.walk_variable(VarId(v)));
            end = scope.first;
        }
        c
    }

    /// Finds what is not an equation of its own variable. A conveyor's stand for
    /// what a person says of it, and what is worked out by those has no units to
    /// check.
    fn find_conveyors(&mut self) {
        if self.flat.conveyors.is_empty() {
            return;
        }
        for (i, c) in self.flat.conveyors.iter().enumerate() {
            self.conveyors.insert(c.var.0, i);
            let wants = if c.shape.is_exponential {
                Wants::Rate
            } else {
                Wants::Fraction
            };
            let ends = c.outflows.iter().take(1).map(|f| (f, Driven::End));
            let leaks = c.outflows.iter().skip(1).zip(&c.fractions);
            let leaks = leaks.map(|(f, &by)| (f, Driven::Leaks(by, wants)));
            let asks = c.asked.iter().map(|(f, by)| (f, Driven::Asks(*by)));
            let all = ends.chain(leaks).chain(asks);
            self.driven.extend(all.map(|(f, driven)| (f.0, driven)));
        }
        for (v, var) in self.flat.vars.iter().enumerate().filter(|(_, v)| v.made) {
            // No text has them.
            let all = [var.equations, var.initial].into_iter();
            let mut all = all.flat_map(|range| self.flat.equations(range));
            self.is_of_conveyor[v] = var.class == Class::Belt || all.all(|e| e.text.is_none());
        }
        for driven in self.driven.values() {
            if let Driven::Asks(by) | Driven::Leaks(by, _) = driven {
                self.is_of_conveyor[by.0 as usize] = true;
            }
        }
    }

    /// What a variable is said to have for units, if anything is.
    pub fn is_said(&self, v: VarId) -> bool {
        let var = self.flat.var(v);
        let scope = &self.flat.scopes[var.scope as usize];
        let said = self.project.said.get(scope.model);
        let said = said.and_then(|all| all.get((v.0 - scope.first) as usize));
        !var.made && said.is_some_and(Option::is_some)
    }

    /// The flows of a stock: all that its net flow reads. One that
    /// something is wrong with has no net flow, and has them as they are written,
    /// but for those that there are none of.
    fn flows_of(&self, v: VarId) -> Vec<VarId> {
        let var = self.flat.var(v);
        let mut flows = Vec::new();
        if var.class == Class::Stock {
            for e in self.flat.equations(var.equations) {
                self.flat.exprs.reads(e.x, &mut |flow, _| flows.push(flow));
            }
        } else if let Some([inflows, outflows]) = self.written(v).and_then(|v| v.kind.flows()) {
            let scope = &self.flat.scopes[var.scope as usize];
            let model = self.project.project.models[scope.model].variables.len();
            let named = (scope.first..).take(model).map(VarId);
            for name in inflows.iter().chain(&outflows) {
                let name = self.flat.names.get(name);
                let is_it = |&flow: &VarId| Some(self.flat.var(flow).name) == name;
                flows.extend(named.clone().find(is_it));
            }
        }
        flows
    }

    /// A variable as a person wrote it, if it is of a model of theirs.
    fn written(&self, v: VarId) -> Option<&'a Variable> {
        let scope = &self.flat.scopes[self.flat.var(v).scope as usize];
        let model = self.project.project.models.get(scope.model)?;
        model.variables.get((v.0 - scope.first) as usize)
    }

    fn walk_variable(&mut self, v: VarId) {
        let flat = self.flat;
        let var = flat.var(v);
        for flow in self.flows_of(v) {
            self.flow(v, flow);
        }
        if self.is_of_conveyor[v.0 as usize] {
            return;
        }
        if let Some(&number) = self.conveyors.get(&v.0) {
            return self.conveyor(v, number);
        }
        match self.driven.get(&v.0).copied() {
            Some(Driven::End) => return,
            Some(Driven::Asks(by)) => return self.own_equations(v, by),
            Some(Driven::Leaks(by, wants)) => {
                let what = if wants == Wants::Rate {
                    "leak rate"
                } else {
                    "leak fraction"
                };
                return self.option(v, by, what, Some(wants));
            }
            None => {}
        }
        let is_stock = var.class == Class::Stock;
        let equations = if is_stock { (0, 0) } else { var.equations };
        for i in (equations.0..equations.1).chain(var.initial.0..var.initial.1) {
            let x = flat.equations[i as usize].x;
            self.at = At {
                var: v,
                equation: Some(i),
            };
            self.equation(x);
        }
        if var.class == Class::Delayed {
            let time = self.project.definitions.time;
            let length = VarId(var.tables.0);
            let initial = flat.var(length).initial;
            for i in initial.0..initial.1 {
                self.at = At {
                    var: length,
                    equation: Some(i),
                };
                let x = flat.equations[i as usize].x;
                if let Some(unit) = self.walk(x) {
                    self.claim(0, self.factors.len(), unit, time, Why::DelayTime(x));
                }
                self.factors.clear();
            }
        }
    }

    /// The equations of `by` as those of `v`.
    fn own_equations(&mut self, v: VarId, by: VarId) {
        let flat = self.flat;
        let ranges = [flat.var(by).equations, flat.var(by).initial];
        for i in ranges.into_iter().flat_map(|r| r.0..r.1) {
            self.at = At {
                var: v,
                equation: Some(i),
            };
            self.equation(flat.equations[i as usize].x);
        }
    }

    /// What a conveyor starts with has its units, and so has each part of a list,
    /// and its options have those that they have to.
    fn conveyor(&mut self, v: VarId, number: usize) {
        let flat = self.flat;
        let c = &flat.conveyors[number];
        let starts = flat.var(v).initial;
        for i in starts.0..starts.1 {
            let x = flat.equations[i as usize].x;
            self.at = At {
                var: v,
                equation: Some(i),
            };
            // One that is a list is what the belt has.
            if !matches!(flat.exprs.op(x), Op::Load(of, _) if of == c.belt) {
                self.equation(x);
            }
        }
        let loads = flat.var(c.belt).initial;
        for i in loads.0..loads.1 {
            if let Op::Belt(Part::List, _, _, args) = flat.exprs.op(flat.equations[i as usize].x) {
                self.at = At {
                    var: v,
                    equation: Some(i),
                };
                for &x in &flat.exprs.args(args)[2 + c.fractions.len()..] {
                    self.equation(x);
                }
            }
        }
        for (by, what, wants) in [
            (Some(c.transit_time), "transit time", Some(Wants::Time)),
            (c.capacity, "capacity", Some(Wants::Contents(v))),
            (c.inflow_limit, "inflow limit", Some(Wants::Flow(v))),
            // Conditions, which have none.
            (c.sample, "sample condition", None),
            (c.arrest, "arrest condition", None),
        ] {
            if let Some(by) = by {
                self.option(v, by, what, wants);
            }
        }
    }

    /// The equations of `by`, which are of a part of `v` and are to have certain
    /// units, or none that matter.
    fn option(&mut self, v: VarId, by: VarId, what: &'static str, wants: Option<Wants>) {
        let flat = self.flat;
        let own = flat.var(by).equations;
        for i in own.0..own.1 {
            self.options.insert(i, what);
            self.at = At {
                var: v,
                equation: Some(i),
            };
            let x = flat.equations[i as usize].x;
            let unit = self.walk(x).filter(|&unit| unit != ANY);
            if let (Some(unit), Some(wants)) = (unit, wants) {
                let middle = self.factors.len();
                let wanted = self.wanted(wants);
                self.claim(0, middle, unit, wanted, Why::Option(x, wants));
            }
            self.factors.clear();
        }
    }

    pub fn wanted(&mut self, wants: Wants) -> UnitId {
        let time = self.project.definitions.time;
        match wants {
            Wants::Time => time,
            Wants::Contents(v) => self.variable(v),
            Wants::Flow(v) => self.over_time(v),
            Wants::Fraction => DIMENSIONLESS,
            Wants::Rate => self.units.times(DIMENSIONLESS, time, -1),
        }
    }

    /// What an equation computes has the units of its variable.
    fn equation(&mut self, x: ExprId) {
        let v = self.at.var.0;
        if let Some(unit) = self.walk(x).filter(|&unit| unit != ANY) {
            let is_free = !self.is_port[v as usize] && !self.in_terms.contains_key(&v);
            if self.of[v as usize].is_none() && self.factors.is_empty() && is_free {
                self.of[v as usize] = Some(unit);
                return;
            }
            let middle = self.factors.len();
            let own = self.variable(self.at.var);
            self.claim(0, middle, unit, own, Why::Equation(x));
        }
        self.factors.clear();
    }

    /// A flow of a stock has its units over the time.
    fn flow(&mut self, stock: VarId, flow: VarId) {
        self.at = At {
            var: flow,
            equation: None,
        };
        let unit = self.variable(flow);
        let middle = self.factors.len();
        let wanted = self.over_time(stock);
        self.claim(0, middle, unit, wanted, Why::Flow(stock));
        self.factors.clear();
    }

    pub fn over_time(&mut self, stock: VarId) -> UnitId {
        let unit = self.variable(stock);
        self.units.times(unit, self.project.definitions.time, -1)
    }

    /// The units of a variable, itself a factor if they are not known.
    pub fn variable(&mut self, v: VarId) -> UnitId {
        if let Some(unit) = self.of[v.0 as usize] {
            return unit;
        }
        let Some(&(said, first)) = self.in_terms.get(&v.0) else {
            self.factors.push((v.0, 1));
            return DIMENSIONLESS;
        };
        let mut unit = said.unit;
        for &(p, n) in &said.parameters {
            match self.of[(first + p) as usize] {
                Some(given) => unit = self.units.times(unit, given, n),
                None => self.factors.push((first + p, n)),
            }
        }
        unit
    }

    /// The units of an expression, its unknown factors left at the end of
    /// `factors`. None for a number, which has whatever units are wanted of it:
    /// `MAX(0, land)` is land, though `1 dmnl + land` would be a mistake. And
    /// `ANY` for one with something in it that is told of already.
    pub fn walk(&mut self, x: ExprId) -> Option<UnitId> {
        let from = self.factors.len();
        let mut unit = self.taken(x);
        for (i, over) in self.flat.exprs.passed_over(x).iter().enumerate() {
            unit = self.agree(from, unit, over.arm, Why::Arms(x, i as u32));
        }
        unit
    }

    /// The units of an expression, whatever those are that it was taken in place
    /// of.
    pub fn taken(&mut self, x: ExprId) -> Option<UnitId> {
        let from = self.factors.len();
        let exprs = &self.flat.exprs;
        match exprs.op(x) {
            // The name of an element or a dimension is a number too.
            Op::Const(_) | Op::Position(_) | Op::PositionIn(..) => None,
            Op::Clock(_) => Some(self.project.definitions.time),
            Op::Load(v, access) => {
                self.indexes(access);
                Some(self.variable(v))
            }
            Op::Nowhere(v, ..) => Some(self.variable(v)),
            Op::Unary(Unary::Sqrt, a) => {
                let unit = self.walk(a)?;
                self.half_powers(from, unit, 1, x)
            }
            // A function of a value with units is taken to have them too.
            // Vensim wants none of an exponential, a logarithm or a sine, by its
            // pages on them.
            Op::Unary(_, a) => self.walk(a),
            Op::Binary(op, a, b) => match op {
                Binary::Add
                | Binary::Sub
                | Binary::Max
                | Binary::Min
                | Binary::Quantum
                | Binary::Rem => self.same(x, a, b),
                Binary::Mul => self.product(a, b, 1),
                Binary::Div => self.product(a, b, -1),
                Binary::Mod => {
                    self.visit(b);
                    self.walk(a)
                }
                Binary::Pow => {
                    self.visit(b);
                    let Some(twice) = self.twice(b) else {
                        self.visit(a);
                        return None;
                    };
                    let unit = self.walk(a)?;
                    self.half_powers(from, unit, twice, x)
                }
                Binary::Lt
                | Binary::Le
                | Binary::Gt
                | Binary::Ge
                | Binary::Eq
                | Binary::Ne
                | Binary::And
                | Binary::Or => {
                    self.visit(a);
                    self.visit(b);
                    Some(DIMENSIONLESS)
                }
            },
            Op::Ternary(op, a, b, c) => match op {
                Ternary::If | Ternary::Pick | Ternary::Sshape => {
                    self.visit(a);
                    self.same(x, b, c)
                }
                Ternary::SafeDiv => {
                    let quotient = self.product(a, b, -1);
                    self.agree(from, quotient, c, Why::Fallback(x, c))
                }
                Ternary::Pulse | Ternary::Ramp | Ternary::Step => {
                    [a, b, c].into_iter().for_each(|x| self.visit(x));
                    None
                }
            },
            Op::Lookup(_, table, access, a) => {
                self.visit(a);
                self.indexes(access);
                Some(self.variable(table))
            }
            Op::Reduce(Reducer::Product, along, a) => {
                // How many there are of a product over a part of them, which is
                // 1 for the others, is not known here.
                if let Op::Ternary(Ternary::If, ..) = exprs.op(a) {
                    self.visit(a);
                    return None;
                }
                let n = i32::try_from(points(self.axes(), along)).unwrap_or(i32::MAX);
                let unit = self.walk(a)?;
                self.raise(from, n);
                Some(self.units.power(unit, n))
            }
            Op::Reduce(_, _, a) => self.walk(a),
            Op::Select(_, args) => {
                let args = exprs.args(args);
                self.visit(args[0]);
                args[2..].iter().for_each(|&a| self.visit(a));
                self.walk(args[1])
            }
            // What is on one slat, or what a function makes of all of them.
            Op::Belt(part, belt, _, args) => {
                exprs.args(args).iter().for_each(|&a| self.visit(a));
                let conveyor = &self.flat.conveyors[self.flat.var(belt).tables.0 as usize];
                match part {
                    Part::Slat => Some(self.variable(conveyor.var)),
                    Part::Each(reducer) if reducer != Reducer::Product => {
                        Some(self.variable(conveyor.var))
                    }
                    _ => None,
                }
            }
            Op::Array(function, _, args) => {
                let args = exprs.args(args);
                args[1..].iter().for_each(|&a| self.visit(a));
                let unit = self.walk(args[0]);
                match function {
                    ArrayFunction::ElmMap
                    | ArrayFunction::AllocateAvailable
                    | ArrayFunction::AllocateByPriority => unit,
                    // Where something is in an order, of which one is a number
                    // as an element's name is.
                    ArrayFunction::SortOrder | ArrayFunction::Rank => {
                        self.factors.truncate(from);
                        (function == ArrayFunction::Rank).then_some(DIMENSIONLESS)
                    }
                }
            }
        }
    }

    /// The axes of the equation being walked.
    fn axes(&self) -> &'a [Axis] {
        let equation = self.at.equation;
        equation.map_or(&[], |e| &self.flat.equations[e as usize].axes)
    }

    /// Walks a part whose units say nothing of those of the whole.
    fn visit(&mut self, x: ExprId) {
        let from = self.factors.len();
        self.walk(x);
        self.factors.truncate(from);
    }

    fn indexes(&mut self, access: Access) {
        for i in self.flat.exprs.indexes(access) {
            if let Index::Computed(x) = *i {
                self.visit(x);
            }
        }
    }

    fn raise(&mut self, from: usize, n: i32) {
        self.factors[from..]
            .iter_mut()
            .for_each(|f| f.1 = f.1.saturating_mul(n));
    }

    /// The units of `a` times `b` to the power `n`.
    pub fn product(&mut self, a: ExprId, b: ExprId, n: i32) -> Option<UnitId> {
        let left = self.walk(a);
        let middle = self.factors.len();
        let right = self.walk(b);
        self.raise(middle, n);
        right.map_or(left, |right| {
            let left = left.unwrap_or(DIMENSIONLESS);
            Some(self.units.times(left, right, n))
        })
    }

    /// The units that two parts of `x` share.
    fn same(&mut self, x: ExprId, a: ExprId, b: ExprId) -> Option<UnitId> {
        let from = self.factors.len();
        let unit = self.walk(a);
        self.agree(from, unit, b, Why::Parts(x, a, b))
    }

    /// The units that what was walked since `from` shares with `b`: those of the
    /// first of them that has any.
    fn agree(&mut self, from: usize, unit: Option<UnitId>, b: ExprId, why: Why) -> Option<UnitId> {
        let middle = self.factors.len();
        let other = self.walk(b);
        let (Some(left), Some(right)) = (unit, other) else {
            return unit.or(other);
        };
        let is_wrong = left == ANY || right == ANY || self.told.contains(&why);
        if !is_wrong && self.claim(from, middle, left, right, why) {
            self.factors.truncate(middle);
            return unit;
        }
        self.factors.truncate(from);
        Some(ANY)
    }

    /// Twice a power, if it is a number and that is a whole one.
    pub fn twice(&self, power: ExprId) -> Option<i32> {
        let Op::Const(n) = self.flat.exprs.op(power) else {
            return None;
        };
        let is_half = (n * 2.0).fract() == 0.0 && n.abs() < f64::from(i32::MAX / 2);
        is_half.then_some((n * 2.0) as i32)
    }

    /// The units met since `from`, to the power of half of `twice`. Where that
    /// is not whole they have to be a square; whether they are may not be known
    /// yet, and then the root is a new unknown.
    fn half_powers(&mut self, from: usize, unit: UnitId, twice: i32, x: ExprId) -> Option<UnitId> {
        let is_whole = twice % 2 == 0;
        let n = if is_whole { twice / 2 } else { twice };
        self.raise(from, n);
        let unit = self.units.power(unit, n);
        if is_whole {
            return Some(unit);
        }
        if from == self.factors.len() {
            let unit = self.settled(unit);
            let root = self.units.root(unit, 2);
            if !self.is_certain(unit) {
                return Some(root.unwrap_or(unit));
            }
            if root.is_none() && !self.telling {
                self.untrue.push((self.at, Why::Root(x, NOBODY), unit));
            }
            return root.or(Some(ANY));
        }
        let mut root = NOBODY;
        if !self.telling {
            root = self.of.len() as u32;
            self.of.push(None);
            let middle = self.factors.len();
            self.factors.push((root, 2));
            self.claim(from, middle, unit, DIMENSIONLESS, Why::Root(x, root));
        }
        self.factors.truncate(from);
        self.factors.push((root, 1));
        Some(DIMENSIONLESS)
    }

    /// Claims that `left`, with the factors from `from` on, is the same as
    /// `right`, with those from `middle` on, and says whether that may be so.
    fn claim(&mut self, from: usize, middle: usize, left: UnitId, right: UnitId, why: Why) -> bool {
        let is_same = from == self.factors.len() && left == right;
        if self.telling || is_same || left == ANY || right == ANY {
            return true;
        }
        let known = self.units.times(left, right, -1);
        self.room.clear();
        for (i, &(v, e)) in self.factors.iter().enumerate().skip(from) {
            let e = if i < middle { e } else { e.saturating_neg() };
            include(&mut self.room, v, e);
        }
        if self.room.is_empty() {
            if known != DIMENSIONLESS {
                self.untrue.push((self.at, why, known));
            }
            return known == DIMENSIONLESS;
        }
        let start = self.unknowns.len() as u32;
        self.unknowns.extend(&self.room);
        self.claims.push(Claim {
            at: self.at,
            why,
            known,
            unknowns: (start, self.unknowns.len() as u32),
            open: 0,
            is_ready: false,
        });
        true
    }
}
