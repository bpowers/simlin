// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A conveyor's equations.
//!
//! What is on a conveyor is a state that the machine keeps for it
//! ([`crate::belt`]). The rest is equations like any other, put in order by what
//! they read: how much leaves by each outflow, how much of what each inflow asks
//! for its capacity and its limit let in, and the numbers it is given. So
//! whatever reads one of its flows reads what that comes to, and conveyors in a
//! chain or a ring do not wait for each other.
//!
//! They deal in amounts and not in rates, so that whole units stay whole at any
//! time step, and what one conveyor lets go is what another takes in.
//!
//! [`crate::belt`] has the addresses of isee's pages, which are cited by title.

use std::ops::{Add, Div, Mul, Sub};
use std::rc::Rc;

use super::equation::Context;
use super::models::{Model, ModelVar, VarKind, unknown_variable};
use super::reference::Read;
use super::{Class, Failed, Fault, Flat, Lower, Lowered, Var};
use crate::arithmetic::STEP_TOLERANCE;
use crate::belt::{Leak, Part, Place, ROUNDING, Shape};
use crate::dims::{DimId, Pairing};
use crate::finding::FindingKind;
use crate::function::Function;
use crate::ir::{Binary, Clock, ExprId, Op, Unary, VarId};
use crate::names::Map;
use crate::parse::{Node, NodeId, Span, parse};
use crate::project::{self, ConveyorOption, Kind, Spread};

/// The conveyors of a model and their flows, each by its index in the model.
#[derive(Default)]
pub struct Conveyors {
    all: Map<u32, Rc<Conveyor>>,
    leaves: Map<u32, Leaves>,
    /// The conveyor a flow enters.
    enters: Map<u32, u32>,
}

/// How a flow leaves a conveyor.
#[derive(Clone, Copy)]
struct Leaves {
    conveyor: u32,
    /// Which of its outflows it is, 0 for the one that is no leak.
    port: u32,
    /// Whether the leak has its fraction, and the flow's own equation is not it.
    has_fraction: bool,
}

impl Conveyors {
    /// Whether a flow is what a conveyor makes of it, and not what its equation
    /// comes to.
    pub fn drive(&self, flow: u32) -> bool {
        self.leaves.contains_key(&flow) || self.enters.contains_key(&flow)
    }

    /// Whether nothing reads the equation of a flow: what leaves at the end of a
    /// conveyor has none that counts, and nor has a leak that says its fraction.
    pub fn is_unread(&self, flow: u32) -> bool {
        let leaves = self.leaves.get(&flow);
        leaves.is_some_and(|l| l.port == 0 || l.has_fraction)
    }
}

/// A conveyor as it is read, its flows by their index in the model.
struct Conveyor {
    shape: Shape,
    /// Each with the name of the variable whose table says where what it brings is
    /// put.
    inflows: Vec<(u32, Option<String>)>,
    /// The one that is no leak and then the leaks, each leak with its fraction
    /// where that is not the flow's own equation.
    outflows: Vec<(u32, Option<NodeId>)>,
    /// As [`project::Conveyor::options`] has them.
    options: [Option<(ConveyorOption, NodeId)>; 5],
}

/// A conveyor of the flat project, by the variables that have what is worked out
/// for it. Those that nobody wrote are over the dimensions of the one that they
/// are for.
#[derive(Clone, Debug)]
pub struct FlatConveyor {
    pub var: VarId,
    pub shape: Shape,
    /// What is on it.
    pub belt: VarId,
    pub transit_time: VarId,
    pub capacity: Option<VarId>,
    pub inflow_limit: Option<VarId>,
    pub sample: Option<VarId>,
    pub arrest: Option<VarId>,
    pub inflows: Vec<VarId>,
    /// For each inflow that comes from no other conveyor, what it asks for.
    pub asked: Vec<(VarId, VarId)>,
    /// The one that is no leak, and then the leaks.
    pub outflows: Vec<VarId>,
    /// The fraction of each leak.
    pub fractions: Vec<VarId>,
    /// What leaves at its end if what another conveyor leaks onto it comes a step
    /// late; nothing if none of that comes at once.
    pub late: Vec<super::Equation>,
    /// What its loops are scored by, over its dimensions: its net flow, and what
    /// would leave at its end if what is on it were mixed. No run works them out.
    pub for_loops: [super::Equation; 2],
}

/// What has been made so far for the conveyors of a flat project.
#[derive(Default)]
pub struct Made {
    belts: Map<VarId, VarId>,
    /// For a flow of a conveyor, the variable that has what its own equation
    /// comes to; none if something is wrong with that.
    given: Map<VarId, Option<VarId>>,
    /// For a flow, the variable that has how much it moves in a step.
    moved: Map<VarId, VarId>,
}

/// What an equation says that nobody wrote: values of variables where the
/// equation's own is, and what is done with them.
#[derive(Clone)]
enum Sum {
    /// All that a variable has there: the sum over a dimension that the equation
    /// is not over.
    Of(VarId),
    Number(f64),
    Clock(Clock),
    Floor(Box<Sum>),
    Two(Binary, Box<[Sum; 2]>),
    /// The second where the first holds, and else the third.
    If(Box<[Sum; 3]>),
    /// What a belt gives for these.
    Belt(Part, VarId, Vec<Argument>),
}

/// What a belt is given.
#[derive(Clone)]
enum Argument {
    Value(Sum),
    /// The table of a variable.
    Table(VarId),
    /// A belt, and not anything it has.
    Belt(VarId),
}

fn two(op: Binary, a: Sum, b: Sum) -> Sum {
    Sum::Two(op, Box::new([a, b]))
}

macro_rules! operators {
    ($($operator:ident $method:ident $op:ident;)*) => {
        $(impl $operator for Sum {
            type Output = Sum;
            fn $method(self, other: Sum) -> Sum {
                two(Binary::$op, self, other)
            }
        })*
    };
}
operators! {
    Add add Add;
    Sub sub Sub;
    Mul mul Mul;
    Div div Div;
}

impl Sum {
    /// This, or 0 if it is less. One that is not a number is 0 too: to ask for no
    /// number is to ask for nothing.
    fn or_nothing(self) -> Sum {
        two(Binary::Max, self, Sum::Number(0.0))
    }

    /// This, or 0 if it is less. One that is not a number stays that, which
    /// [`Sum::at_most`] takes for no limit.
    fn or_none(self) -> Sum {
        two(Binary::Max, Sum::Number(0.0), self)
    }

    fn at_most(self, limit: Sum) -> Sum {
        two(Binary::Min, limit, self)
    }

    fn floor(self) -> Sum {
        Sum::Floor(Box::new(self))
    }

    /// The whole units that there are of this.
    fn units(self) -> Sum {
        (self + Sum::Number(ROUNDING)).floor()
    }

    /// This, or nothing while a conveyor stands still.
    fn unless(self, stands: Option<VarId>) -> Sum {
        match stands {
            Some(stands) => Sum::If(Box::new([Sum::Of(stands), Sum::Number(0.0), self])),
            None => self,
        }
    }
}

/// The time step.
const DT: Sum = Sum::Clock(Clock::Dt);

fn values(all: &[VarId]) -> impl Iterator<Item = Argument> + '_ {
    all.iter().map(|&v| Argument::Value(Sum::Of(v)))
}

/// A fault of a conveyor, or of a flow of one, that is in no text of it that has
/// a place.
fn of_conveyor(message: impl Into<String>) -> Failed {
    (None, Fault::of_all(FindingKind::Conveyor, message))
}

/// A fault in an option of a conveyor, which says which that is.
fn in_option(option: ConveyorOption, mut fault: Box<Fault>) -> Failed {
    fault.message = format!("in its {}, {}", option.name(), fault.message);
    (None, fault.nowhere())
}

impl Flat {
    /// The same where all that one conveyor leaks onto another comes there a step
    /// late; none where all of it does as it is.
    pub fn come_late(&self) -> Option<Flat> {
        if self.conveyors.iter().all(|c| c.late.is_empty()) {
            return None;
        }
        let mut flat = self.clone();
        for c in &mut flat.conveyors {
            let late = std::mem::take(&mut c.late);
            let Some(moved) = late.first().map(|e| e.var) else {
                continue;
            };
            for place in &mut c.shape.places {
                if let Place::Beside(leak) = *place {
                    *place = Place::Source(leak);
                }
            }
            let first = flat.equations.len() as u32;
            flat.equations.extend(late);
            let range = (first, flat.equations.len() as u32);
            flat.vars[moved.0 as usize].equations = range;
        }
        Some(flat)
    }

    /// The conveyor that a belt is of, or any other variable itself.
    pub fn of_belt(&self, v: VarId) -> VarId {
        match self.var(v) {
            var if var.class == Class::Belt => self.conveyors[var.tables.0 as usize].var,
            _ => v,
        }
    }
}

impl Lower<'_> {
    /// Reads the conveyors of a model whose variables are read.
    pub fn read_conveyors(&mut self, m: &project::Model, model: &mut Model) {
        let conveyors = m.variables.iter().enumerate();
        let conveyors = conveyors.filter_map(|(i, v)| match &v.kind {
            Kind::Conveyor(c) => Some((i as u32, &**c)),
            _ => None,
        });
        let conveyors: Vec<(u32, &project::Conveyor)> = conveyors.collect();
        // Where each flow leaves and enters, before any is asked about.
        for &(i, c) in &conveyors {
            let me = &m.variables[i as usize].name;
            // Of two that have one name, that is what is said.
            let own = self.names.sym(me);
            let ends = c.outflows.iter().filter(|o| o.leak.is_none());
            let leaks = c.outflows.iter().filter(|o| o.leak.is_some());
            let all = &mut model.conveyors;
            let mut wrong = Vec::new();
            for (port, o) in ends.take(1).map(|o| (0, o)).chain((1..).zip(leaks)) {
                let Some(&flow) = model.index.get(&self.names.sym(&o.flow)) else {
                    continue;
                };
                let leaves = Leaves {
                    conveyor: i,
                    port,
                    has_fraction: o.leak.as_ref().is_some_and(project::Leak::has_fraction),
                };
                match all.leaves.get(&flow) {
                    Some(l) if model.vars[l.conveyor as usize].name != own => {
                        wrong.push((flow, l.conveyor, "leaves"));
                    }
                    Some(_) => {}
                    None => _ = all.leaves.insert(flow, leaves),
                }
            }
            for inflow in &c.inflows {
                let Some(&flow) = model.index.get(&self.names.sym(&inflow.flow)) else {
                    continue;
                };
                match all.enters.insert(flow, i) {
                    Some(other) if model.vars[other as usize].name != own => {
                        wrong.push((flow, other, "enters"));
                    }
                    _ => {}
                }
            }
            for (flow, other, what) in wrong {
                let other = &m.variables[other as usize].name;
                let message = format!("it {what} two conveyors, '{other}' and '{me}'");
                let faults = &mut model.vars[flow as usize].faults;
                faults.push(of_conveyor(message));
            }
        }
        for (i, c) in conveyors {
            let mut wrong = Vec::new();
            if let Some(read) = self.read_conveyor(c, model, &mut wrong) {
                model.conveyors.all.insert(i, Rc::new(read));
            }
            for (whose, fault) in wrong {
                let whose = whose.unwrap_or(i) as usize;
                model.vars[whose].faults.push(fault);
            }
        }
    }

    /// Reads one conveyor, and says what is wrong with it or with one of its
    /// flows.
    fn read_conveyor(
        &mut self,
        c: &project::Conveyor,
        model: &Model,
        wrong: &mut Vec<(Option<u32>, Failed)>,
    ) -> Option<Conveyor> {
        let mut index = |l: &mut Self, name: &str| {
            let name = l.names.sym(name);
            let found = model.index.get(&name).copied();
            let is_flow = |v: &ModelVar| matches!(v.kind, VarKind::Value);
            match found {
                Some(i) if is_flow(&model.vars[i as usize]) => Some(i),
                Some(_) => {
                    let message = format!("'{}' is no flow", l.names.str(name));
                    wrong.push((None, of_conveyor(message)));
                    None
                }
                None => {
                    let fault = unknown_variable::<()>(&l.names, name, Span::default());
                    let fault = fault.err()?.nowhere();
                    wrong.push((None, (None, fault)));
                    None
                }
            }
        };
        let mut shape = Shape {
            is_exponential: c.is_exponential,
            is_discrete: c.is_discrete,
            ignores_earlier: c.ignores_earlier,
            ..Shape::default()
        };
        let mut inflows: Vec<(u32, Option<String>)> = Vec::new();
        let mut spreads = Vec::new();
        for inflow in &c.inflows {
            // A flow that is listed twice counts once.
            if let Some(i) = index(self, &inflow.flow)
                && inflows.iter().all(|f| f.0 != i)
            {
                inflows.push((i, None));
                spreads.push(&inflow.spread);
            }
        }
        let (mut ends, mut leaks) = (Vec::new(), Vec::new());
        for outflow in &c.outflows {
            let Some(i) = index(self, &outflow.flow) else {
                continue;
            };
            let seen = |f: &(u32, _)| f.0 == i;
            match &outflow.leak {
                None if !ends.contains(&i) => ends.push(i),
                Some(leak) if !leaks.iter().any(seen) => leaks.push((i, leak)),
                _ => {}
            }
        }
        for ((_, table), spread) in inflows.iter_mut().zip(&spreads) {
            if let Spread::Table(name) = spread {
                *table = Some(name.clone());
            }
        }
        for (&(i, _), spread) in inflows.iter().zip(spreads) {
            shape.places.push(match spread {
                Spread::Entry => Place::Entry,
                Spread::Even => Place::Even,
                Spread::Content => Place::Content,
                Spread::Table(_) => Place::Table,
                // "It is only available when a conveyor leakage is being used as
                // the inflow to another conveyor" (isee's help, "Spreading
                // Conveyor Inputs").
                Spread::Source => match model.conveyors.leaves.get(&i) {
                    Some(l) if l.port > 0 => Place::Source(l.port - 1),
                    _ => {
                        let message = "what it brings is to be put where the conveyor that it leaks from had it, and it is no leak of a conveyor";
                        wrong.push((Some(i), of_conveyor(message)));
                        Place::Entry
                    }
                },
            });
        }
        // XMILE has the others for leaks though they are not marked as such (1.0
        // section 3.7.2). Stella marks each leak, so one that is not is more
        // likely a slip, and material would leak in silence.
        if let &[end, other, ..] = &ends[..] {
            let name = |i: u32| self.names.str(model.vars[i as usize].name);
            let message = format!(
                "a conveyor has one outflow that is no leak, and '{}' and '{}' are two",
                name(end),
                name(other)
            );
            wrong.push((None, of_conveyor(message)));
        } else if ends.is_empty() && c.outflows.iter().all(|o| o.leak.is_some()) {
            let message = "a conveyor needs an outflow that is no leak";
            wrong.push((None, of_conveyor(message)));
        }
        let mut outflows: Vec<(u32, Option<NodeId>)> = ends.iter().map(|&i| (i, None)).collect();
        for (i, leak) in leaks {
            let mut wrongs = Vec::new();
            shape.leaks.push(self.read_leak(leak, &mut wrongs));
            let fraction = self.read_option(ConveyorOption::LeakFraction, leak.fraction.as_deref());
            outflows.push((
                i,
                fraction.unwrap_or_else(|w| {
                    wrongs.push(w);
                    None
                }),
            ));
            wrong.extend(wrongs.into_iter().map(|w| (Some(i), w)));
        }
        let mut wrongs = Vec::new();
        let options = c
            .options()
            .map(|(option, text)| match self.read_option(option, text) {
                Ok(None) if option == ConveyorOption::TransitTime => {
                    let message = format!("the conveyor has no {}", option.name());
                    wrongs.push((None, Fault::of_all(FindingKind::NoEquation, message)));
                    None
                }
                Ok(read) => {
                    let read = read.filter(|&n| !self.says_nothing(option, n));
                    read.map(|n| (option, n))
                }
                Err(fault) => {
                    wrongs.push(fault);
                    None
                }
            });
        // "The Arrest option is disabled when an inflow to the conveyor comes from
        // a conveyor" (isee's help, "Equation Tab"): that one goes on.
        let fed = inflows
            .iter()
            .find(|f| model.conveyors.leaves.contains_key(&f.0));
        if let (Some(&(i, _)), Some(_)) = (fed, options[4]) {
            let name = self.names.str(model.vars[i as usize].name);
            let message = format!(
                "a conveyor that another one feeds cannot be arrested, and '{name}' comes from one"
            );
            wrongs.push(of_conveyor(message));
        }
        wrong.extend(wrongs.into_iter().map(|w| (None, w)));
        let is_whole = wrong.iter().all(|w| w.0.is_some());
        is_whole.then_some(Conveyor {
            shape,
            inflows,
            outflows,
            options,
        })
    }

    fn read_option(
        &mut self,
        option: ConveyorOption,
        text: Option<&str>,
    ) -> Result<Option<NodeId>, Failed> {
        let text = text.unwrap_or_default();
        parse(text, &mut self.names, &mut self.ast).map_err(|e| {
            let kind = if e.is_unfinished {
                FindingKind::Unfinished
            } else {
                FindingKind::Syntax
            };
            in_option(option, Fault::of_all(kind, e.message))
        })
    }

    /// Whether an option is a number that is as good as none: a capacity or a
    /// limit without an end, a condition to sample by that always holds, or one
    /// to be arrested by that never does.
    fn says_nothing(&self, option: ConveyorOption, n: NodeId) -> bool {
        use ConveyorOption::{Arrest, Capacity, InflowLimit, Sample};
        match (option, self.ast.node(n)) {
            (Capacity | InflowLimit, Node::Call(f, _)) => {
                Function::from_sym(f) == Some(Function::Inf)
            }
            (Sample, Node::Number(v)) => v != 0.0,
            (Arrest, Node::Number(v)) => v == 0.0,
            _ => false,
        }
    }

    fn read_leak(&mut self, leak: &project::Leak, wrong: &mut Vec<Failed>) -> Leak {
        let mut zone = [0.0, 1.0];
        for ((at, text), what) in zone.iter_mut().zip(&leak.zone).zip(["starts", "ends"]) {
            let Some(text) = text.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            // XMILE 1.0 section 4.3 has these as numbers.
            match text.parse::<f64>() {
                Ok(n) if (0.0..=1.0).contains(&n) => *at = n,
                _ => wrong.push(of_conveyor(format!(
                    "where the leak {what} on the conveyor is a number from 0 to 1, and this is '{text}'"
                ))),
            }
        }
        let [from, to] = zone;
        if from > to {
            let message =
                format!("the leak starts at {from} of the conveyor, after it ends at {to}");
            wrong.push(of_conveyor(message));
        }
        Leak {
            from,
            to,
            is_whole: leak.is_whole,
        }
    }

    /// What there is to say of the leaks of a variable, by its index in a model
    /// that is written, if that is a conveyor and they are to take more than all of
    /// what enters it. "The last, or later, leakages may get less than their leak
    /// fraction suggests, and may get nothing at all" (isee's help, "Traditional
    /// Conveyor Computation"). A fraction that is no number counts for none.
    pub fn overdrawn(&self, model: &Model, i: usize) -> Option<String> {
        let c = model.conveyors.all.get(&(i as u32))?;
        let of_leak = |&(flow, text): &(u32, Option<NodeId>)| {
            let own = || self.only_equation(&model.vars[flow as usize]);
            let number = text.or_else(own).and_then(|n| self.number(model, n));
            number.unwrap_or(0.0).clamp(0.0, 1.0)
        };
        let fractions: Vec<f64> = c.outflows[1..].iter().map(of_leak).collect();
        c.shape.takes_more_than_all(&fractions).then(|| {
            let some = fractions.iter().filter(|f| **f > 0.0);
            let some: Vec<String> = some.map(f64::to_string).collect();
            format!(
                "its leaks, of {}, are to take more than all of what enters it: the later ones get less than their fraction, and there may be nothing left to flow out",
                super::listed(&some)
            )
        })
    }

    /// What there is to say of a variable that is a leak, by its index in a model
    /// that is written, if a number that its fraction is counts as another one
    /// ([`Shape::fractions`](crate::belt::Shape)).
    pub fn leak_fraction(&self, model: &Model, i: usize) -> Option<String> {
        let leaves = model.conveyors.leaves.get(&(i as u32))?;
        let c = model.conveyors.all.get(&leaves.conveyor)?;
        let &(flow, text) = c.outflows[1..].iter().find(|f| f.0 == i as u32)?;
        let own = model.vars[flow as usize].clauses.iter();
        let texts = own.filter_map(|c| c.equation).filter(|_| text.is_none());
        let numbers = text.into_iter().chain(texts);
        let mut numbers = numbers.filter_map(|n| self.number(model, n));
        let fraction = numbers.find(|f| !f.is_nan() && !(0.0..=1.0).contains(f))?;
        let counts = fraction.clamp(0.0, 1.0);
        let shorter = if c.shape.is_exponential && fraction > 1.0 {
            ". It is for a unit of time here, and in a shorter one it is less"
        } else {
            ""
        };
        Some(format!(
            "its leak fraction is {fraction}, which counts as {counts}: Stella has every one between 0 and 1{shorter}"
        ))
    }

    /// The equation of a variable that has one for all of it.
    fn only_equation(&self, var: &ModelVar) -> Option<NodeId> {
        match &var.clauses[..] {
            [one] if one.element.is_none() => one.equation,
            _ => None,
        }
    }

    /// The number that an equation is, or that the variable it names is.
    fn number(&self, model: &Model, n: NodeId) -> Option<f64> {
        match self.ast.node(n) {
            Node::Number(v) => Some(v),
            Node::Negate(n) => self.number(model, n).map(|v| -v),
            Node::Name(name) => {
                let var = &model.vars[*model.index.get(&name)? as usize];
                match self.ast.node(self.only_equation(var)?) {
                    Node::Number(v) if matches!(var.kind, VarKind::Value) => Some(v),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Writes the equations of a conveyor and of its flows, or says what is wrong
    /// with it. What is wrong with a flow is told of that ([`Lower::given`]).
    pub fn conveyor(&mut self, v: VarId, model: usize, i: usize) -> Result<(), Vec<Failed>> {
        let c = self.models[model].conveyors.all.get(&(i as u32)).cloned();
        let Some(c) = c else { return Ok(()) };
        let scope = self.flat.var(v).scope;
        let first = self.flat.scopes[scope as usize].first;
        let at = |i: u32| VarId(first + i);
        let one = |fault| vec![(None, fault)];
        self.text = None;
        let belt = self.belt(v).map_err(one)?;
        let mut wrong = Vec::new();
        let options = c.options.map(|read| {
            let (option, n) = read?;
            let made = self.option(scope, v, option, n);
            made.map_err(|fault| wrong.push(in_option(option, fault)))
                .ok()
        });
        let mut fractions = Vec::new();
        for &(flow, text) in &c.outflows[1..] {
            fractions.push(self.fraction(at(flow), text));
        }
        let mut tables = Vec::new();
        for (flow, name) in &c.inflows {
            tables.push(name.as_ref().map(|name| self.spread_by(at(*flow), name)));
        }
        let mut limits = options[1..3].iter().chain(&options[4..]);
        let holds_back = c.shape.is_discrete || limits.any(Option::is_some);
        self.same_shapes(v, &c, first, holds_back, &mut wrong);
        self.refuse_ports(scope, &c, holds_back, &mut wrong);
        self.refuse_starts(&c, model, i, &mut wrong);
        let start = self.clauses(v, model, i, false);
        let start = start.unwrap_or_else(|w| {
            wrong.extend(w);
            Vec::new()
        });
        let fractions: Option<Vec<VarId>> = fractions.into_iter().collect();
        let has_tables = tables.iter().all(|t| *t != Some(None));
        // What is missing is told of.
        let ([Some(transit_time), capacity, inflow_limit, sample, arrest], Some(fractions), true) =
            (options, fractions, wrong.is_empty() && has_tables)
        else {
            return Err(wrong);
        };
        let made = FlatConveyor {
            var: v,
            shape: Shape {
                places: self.places(&c, scope),
                ..c.shape.clone()
            },
            belt,
            transit_time,
            capacity,
            inflow_limit,
            sample,
            arrest,
            asked: Vec::new(),
            inflows: c.inflows.iter().map(|f| at(f.0)).collect(),
            outflows: c.outflows.iter().map(|f| at(f.0)).collect(),
            fractions,
            late: Vec::new(),
            for_loops: [(); 2].map(|()| self.equation(v, None, 0)),
        };
        self.flat.vars[belt.0 as usize].tables.0 = self.flat.conveyors.len() as u32;
        let number = self.flat.conveyors.len();
        self.flat.conveyors.push(made.clone());
        self.flat.conveyors[number].for_loops = self.for_loops(&made).map_err(one)?;
        let start = self.at_most_full(&made, model, i, start).map_err(one)?;

        // It is what is on its belt. As the run starts it is its own equation, and
        // does not wait for the belt to be loaded: how the leaks lay that out may
        // depend on how much there is.
        let loads = self.loads(&made, model, i, &start).map_err(one)?;
        let start = self.keep(start);
        self.write(v, Sum::Of(belt)).map_err(one)?;
        self.flat.vars[v.0 as usize].initial = start;
        self.flat.conveyors[number].late = self.outflows(&made, model).map_err(one)?;
        let asked = self.inflows(&made, model).map_err(one)?;
        self.flat.conveyors[number].asked = asked;
        let tables: Vec<Option<VarId>> = tables.into_iter().map(Option::flatten).collect();
        self.moves(&made, model, &tables).map_err(one)?;
        self.flat.vars[belt.0 as usize].initial = loads;
        Ok(())
    }

    /// The variable whose table says where what a flow brings is put, or none if
    /// there is none such, which is told of the flow.
    fn spread_by(&mut self, flow: VarId, name: &str) -> Option<VarId> {
        let scope = self.flat.var(flow).scope;
        let named = self.names.sym(name);
        let found = self.find(scope, named);
        let found = found.filter(|&v| self.flat.var(v).tables.1 > 0);
        if found.is_none() {
            // isee has an array's elements for this too ("Spreading Conveyor
            // Inputs"), and says of the first of them both that it is what leaves
            // first and that it is what leaves last.
            let message = format!(
                "what it brings is to be spread along the conveyor by '{name}', which is no variable with a lookup table"
            );
            self.report(flow, None, &Fault::of_all(FindingKind::Table, message));
        }
        found
    }

    /// Makes sure that a flow is over the dimensions of the conveyor where it
    /// matters which of its elements is which conveyor's: what leaves one, and
    /// what one may hold back.
    fn same_shapes(
        &self,
        v: VarId,
        c: &Conveyor,
        first: u32,
        holds_back: bool,
        wrong: &mut Vec<Failed>,
    ) {
        let shape = |v: VarId| {
            let mut dims: Vec<DimId> = self.flat.var(v).dims.iter().map(|d| d.dim).collect();
            dims.sort_unstable_by_key(|d| d.0);
            dims
        };
        let own = shape(v);
        let is_other = |&i: &u32| shape(VarId(first + i)) != own;
        let mut say = |i: u32, what: &str| {
            let name = self.names.str(self.flat.var(VarId(first + i)).name);
            let message = format!("'{name}' is not over the same dimensions as it is, and {what}");
            wrong.push((None, Fault::of_all(FindingKind::Dimensions, message)));
        };
        if let Some(i) = c.outflows.iter().map(|f| f.0).find(is_other) {
            say(i, "is where its contents leave");
        }
        if let Some(i) = c.inflows.iter().map(|f| f.0).find(is_other)
            && holds_back
        {
            say(i, "how much of it each may hold back is not clear");
        }
    }

    /// Refuses a flow that is an input of its model where the conveyor may make
    /// another number of it than it is given: outside, the flow it is given goes on
    /// as it was, and what the conveyor holds back of that would be lost.
    fn refuse_ports(&self, scope: u32, c: &Conveyor, holds_back: bool, wrong: &mut Vec<Failed>) {
        let super::Scope { bound, first, .. } = &self.flat.scopes[scope as usize];
        let inflows = c.inflows.iter().filter(|_| holds_back).map(|f| f.0);
        let ends = c.outflows.iter().take(1).map(|f| f.0);
        let why = [
            "the conveyor may hold back some of what flows there, which would be lost outside",
            "how much leaves a conveyor is its own to say",
        ];
        let all = inflows.zip(std::iter::repeat(why[0]));
        for (i, why) in all.chain(ends.zip([why[1]])) {
            if bound.contains(&i) {
                let name = self.names.str(self.flat.var(VarId(first + i)).name);
                let message = format!("'{name}' is an input of its model, and {why}");
                wrong.push(of_conveyor(message));
            }
        }
    }

    /// Whether a variable is a flow into a conveyor or out of one.
    pub fn is_of_conveyor(&self, v: VarId) -> bool {
        let var = self.flat.var(v);
        let s = &self.flat.scopes[var.scope as usize];
        !var.made && self.models[s.model].conveyors.drive(v.0 - s.first)
    }

    /// Refuses a start that says too much by numbers alone, which "you will get an
    /// error message" for (isee's help, "Initializing Discrete Stocks"): a list with
    /// "too many entries" for "a number for transit time", and more than the capacity
    /// where "both are numbers".
    fn refuse_starts(&self, c: &Conveyor, model: usize, i: usize, wrong: &mut Vec<Failed>) {
        let number = |n: NodeId| match self.ast.node(n) {
            Node::Number(v) => Some(v),
            _ => None,
        };
        let [time, capacity] = [0, 1].map(|k| c.options[k].and_then(|(_, n)| number(n)));
        for clause in &self.models[model].vars[i].clauses {
            let Some(n) = clause.equation else { continue };
            let message = match (self.ast.node(n), time, capacity) {
                (Node::List(items), Some(time), _) => {
                    let count = self.ast.list(items).len();
                    // One for a part of a unit of time is one too.
                    let most = (time - ROUNDING).ceil();
                    (count as f64 > most).then(|| {
                        format!("it starts with a list of {count} numbers, one for each unit of time, and its transit time is {time}")
                    })
                }
                (Node::Number(start), _, Some(capacity)) => (start > capacity)
                    .then(|| format!("it starts with {start}, and its capacity is {capacity}")),
                _ => None,
            };
            wrong.extend(message.map(of_conveyor));
        }
    }

    /// The list that an equation of a conveyor's start is, with where its text is.
    fn list_of(
        &self,
        model: usize,
        i: usize,
        e: &super::Equation,
    ) -> Option<(Option<super::Text>, Vec<NodeId>)> {
        let clause = &self.models[model].vars[i].clauses[e.text?.clause as usize];
        match self.ast.node(clause.equation?) {
            Node::List(items) => Some((e.text, self.ast.list(items).to_vec())),
            _ => None,
        }
    }

    /// What a conveyor starts with, no more than its capacity: "the initial value
    /// will be decreased to match the capacity" (isee's help, "Initializing Discrete
    /// Stocks", of "total values", so that a list stays as it is).
    fn at_most_full(
        &mut self,
        c: &FlatConveyor,
        model: usize,
        i: usize,
        start: Vec<super::Equation>,
    ) -> Lowered<Vec<super::Equation>> {
        let Some(capacity) = c.capacity else {
            return Ok(start);
        };
        let var = self.flat.var(c.var);
        let (scope, dims) = (var.scope, var.dims.clone());
        let one = |mut e: super::Equation| {
            // Nothing is no more than any capacity, whatever that waits for.
            let is_nothing = matches!(self.flat.exprs.op(e.x), Op::Const(v) if v == 0.0);
            if is_nothing || self.list_of(model, i, &e).is_some() {
                return Ok(e);
            }
            let element = match e.target {
                super::Target::One(element) => Some(element),
                _ => None,
            };
            let cx = self.start(scope, c.var, &dims, element);
            let most = self.sum(&cx, &Sum::Of(capacity).or_none())?;
            e.x = self.flat.exprs.binary(Binary::Min, most, e.x);
            e.written = false;
            Ok(e)
        };
        start.into_iter().map(one).collect()
    }

    /// Where each inflow of a conveyor puts what it brings.
    ///
    /// "If the two conveyors have the same (constant) transit time and the leakage is
    /// exponential, then no delay is introduced", and one of "approximately DT" is
    /// "if leakages are linear, not on a 0 to 100 leak zone, or if transit times are
    /// variable or differ" (isee's help, "Spreading Conveyor Inputs").
    fn places(&self, c: &Conveyor, scope: u32) -> Vec<Place> {
        let model = self.flat.scopes[scope as usize].model;
        let conveyors = &self.models[model].conveyors;
        let one = |(&(flow, _), place): (&(u32, _), &Place)| {
            let Place::Source(leak) = *place else {
                return *place;
            };
            let from = conveyors.leaves[&flow].conveyor;
            let Some(other) = conveyors.all.get(&from) else {
                return *place;
            };
            let rides = [c, other].map(|c| c.options[0].map(|(_, n)| n));
            let is_beside = other.shape.is_exponential
                && other.shape.leaks[leak as usize].is_everywhere()
                && matches!(rides, [Some(a), Some(b)] if self.is_one_number(scope, a, b));
            if is_beside {
                Place::Beside(leak)
            } else {
                *place
            }
        };
        c.inflows.iter().zip(&c.shape.places).map(one).collect()
    }

    /// Whether two equations of a model, where that is used, are one number that
    /// stays as it is: written in both, or the same variable, which is a number for
    /// each of its elements.
    fn is_one_number(&self, scope: u32, a: NodeId, b: NodeId) -> bool {
        let s = &self.flat.scopes[scope as usize];
        let index = &self.models[s.model].index;
        let is_constant = |name| {
            let var = index.get(&name).map(|&i| VarId(s.first + i));
            var.is_some_and(|v| self.is_constant(v))
        };
        match (self.ast.node(a), self.ast.node(b)) {
            (Node::Number(a), Node::Number(b)) => a == b,
            (Node::Name(a), Node::Name(b)) => a == b && is_constant(a),
            (Node::Index(a, x), Node::Index(b, y)) => {
                let name = |&n: &NodeId| match self.ast.node(n) {
                    Node::Name(name) => Some(name),
                    _ => None,
                };
                let [x, y] = [x, y].map(|l| self.ast.list(l).iter().map(name));
                let mut both = x.clone().zip(y.clone());
                let is_same = x.len() == y.len() && both.all(|(x, y)| x.is_some() && x == y);
                a == b && is_constant(a) && is_same
            }
            _ => false,
        }
    }

    /// Whether a variable is a number for each of its elements, by its own equations
    /// or by those of what a module or a function is given for it.
    fn is_constant(&self, mut v: VarId) -> bool {
        // As far as there are models in models: inputs may go round in a circle.
        for _ in &self.flat.scopes {
            let var = self.flat.var(v);
            let s = &self.flat.scopes[var.scope as usize];
            let Some(i) = v.0.checked_sub(s.first).filter(|_| !var.made) else {
                return false;
            };
            if !s.bound.contains(&i) {
                let var = &self.models[s.model].vars[i as usize];
                let is_number = |n: NodeId| matches!(self.ast.node(n), Node::Number(_));
                let mut all = var.clauses.iter();
                return matches!(var.kind, VarKind::Value)
                    && all.all(|c| c.table.is_none() && c.equation.is_some_and(is_number));
            }
            match self.flat.equations(var.equations) {
                [e] => match self.flat.exprs.op(e.x) {
                    Op::Const(_) => return true,
                    Op::Load(given, _) => v = given,
                    _ => return false,
                },
                _ => return false,
            }
        }
        false
    }

    /// How a belt is loaded: with what the conveyor starts with, or with a list
    /// where one says what leaves it in each unit of time.
    fn loads(
        &mut self,
        c: &FlatConveyor,
        model: usize,
        i: usize,
        start: &[super::Equation],
    ) -> Lowered<super::Range> {
        let mut given = vec![Argument::Value(Sum::Of(c.transit_time))];
        given.extend(values(&c.fractions));
        let var = self.flat.var(c.belt);
        let (scope, dims) = (var.scope, var.dims.clone());
        let lists: Vec<_> = start.iter().map(|e| self.list_of(model, i, e)).collect();
        let total = [Argument::Value(Sum::Of(c.var))];
        if lists.iter().all(Option::is_none) {
            given.extend(total);
            self.write(c.belt, Sum::Belt(Part::Load, c.belt, given))?;
            return Ok(self.flat.var(c.belt).equations);
        }
        let mut equations = Vec::with_capacity(start.len());
        for (e, list) in start.iter().zip(lists) {
            let element = match e.target {
                super::Target::One(element) => Some(element),
                _ => None,
            };
            let cx = self.start(scope, c.belt, &dims, element);
            let x = match list {
                None => {
                    self.text = None;
                    let given = given.iter().cloned().chain(total.clone()).collect();
                    self.sum(&cx, &Sum::Belt(Part::Load, c.belt, given))?
                }
                Some((text, items)) => {
                    self.text = text;
                    let mut args = vec![self.flat.exprs.number(items.len() as f64)];
                    args.extend(self.arguments(&cx, &given)?);
                    for &n in &items {
                        args.push(self.expression(&cx, n, Read::Each)?);
                    }
                    self.ask(&cx, Part::List, c.belt, &args)?
                }
            };
            equations.push(self.equation(c.belt, element, x));
        }
        self.text = None;
        Ok(self.keep(equations))
    }

    fn for_loops(&mut self, c: &FlatConveyor) -> Lowered<[super::Equation; 2]> {
        let inflows = c.inflows.iter().map(|&v| Sum::Of(v)).reduce(|a, b| a + b);
        let outflows = c.outflows.iter().map(|&v| Sum::Of(v));
        let net = outflows.fold(inflows.unwrap_or(Sum::Number(0.0)), |net, out| net - out);
        // A time is above 0, or there is no run: said here, it settles that more on it
        // is more that leaves.
        let mixed = Sum::Of(c.var) / Sum::Of(c.transit_time).or_none();
        let var = self.flat.var(c.var);
        let (scope, dims) = (var.scope, var.dims.clone());
        let mut one = |sum: Sum| -> Lowered<super::Equation> {
            self.text = None;
            let cx = self.start(scope, c.var, &dims, None);
            let x = self.sum(&cx, &sum)?;
            Ok(self.equation(c.var, None, x))
        };
        Ok([one(net)?, one(mixed)?])
    }

    /// What leaves by each outflow, which the belt says. What leaks from the last
    /// slat of another conveyor beside this one leaves here with the rest of it. Gives
    /// what leaves at the end without that, if there is any.
    fn outflows(&mut self, c: &FlatConveyor, model: usize) -> Lowered<Vec<super::Equation>> {
        let mut late = Vec::new();
        for (port, &flow) in c.outflows.iter().enumerate() {
            let moved = self.moved(flow)?;
            let given = Argument::Value(Sum::Number(port as f64));
            let given = std::iter::once(given).chain(values(&c.fractions));
            let mut out = Sum::Belt(Part::Out, c.belt, given.collect()).unless(c.arrest);
            for (&leak, place) in c.inflows.iter().zip(&c.shape.places) {
                let &Place::Beside(k) = place else { continue };
                if port > 0 {
                    continue;
                }
                if late.is_empty() {
                    let first = self.flat.equations.len();
                    self.write(moved, out.clone())?;
                    late = self.flat.equations.split_off(first);
                }
                let given = Argument::Value(Sum::Number(f64::from(k + 1)));
                let Some((belt, fractions)) = self.leaks_from(leak, model)? else {
                    continue;
                };
                let given = std::iter::once(given).chain(fractions).collect();
                let last = Sum::Belt(Part::Last, belt, given);
                // Nothing leaks from one that stands still.
                let leaks = Sum::Of(self.moved(leak)?);
                out = out + Sum::If(Box::new([leaks, last, Sum::Number(0.0)]));
            }
            self.write(moved, out)?;
            self.write(flow, Sum::Of(moved) / DT)?;
        }
        Ok(late)
    }

    /// The belt that a flow leaks from, and the fractions of all that leaks from it;
    /// none if something is wrong with that, which is told of it.
    fn leaks_from(&mut self, flow: VarId, model: usize) -> Lowered<Option<(VarId, Vec<Argument>)>> {
        let scope = self.flat.var(flow).scope;
        let first = self.flat.scopes[scope as usize].first;
        let of = &self.models[model].conveyors;
        let from = of.leaves[&(flow.0 - first)].conveyor;
        let Some(other) = of.all.get(&from).cloned() else {
            return Ok(None);
        };
        let belt = self.belt(VarId(first + from))?;
        let mut fractions = Vec::new();
        for &(flow, text) in &other.outflows[1..] {
            let fraction = self.fraction(VarId(first + flow), text);
            fractions.extend(fraction.map(|f| Argument::Value(Sum::Of(f))));
        }
        Ok(Some((belt, fractions)))
    }

    /// What each inflow brings: what it asks for, where nothing stands in its way,
    /// and never less than nothing ("queue and conveyor inflows MUST be
    /// non-negative", XMILE 1.0 section 4.3). Where something does they are served
    /// in order, while there is room and the limit is not reached. Gives what each
    /// asks for.
    fn inflows(&mut self, c: &FlatConveyor, model: usize) -> Lowered<Vec<(VarId, VarId)>> {
        let scope = self.flat.var(c.var).scope;
        let first = self.flat.scopes[scope as usize].first;
        // What another conveyor delivers is never turned away: "the conveyor
        // itself determines the value of the outflow" (isee's help, "Traditional
        // Conveyor Computation").
        let leaves = |l: &Self, v: &VarId| {
            l.models[model]
                .conveyors
                .leaves
                .contains_key(&(v.0 - first))
        };
        let (theirs, ours): (Vec<VarId>, Vec<VarId>) =
            c.inflows.iter().copied().partition(|v| leaves(self, v));
        let is_discrete = c.shape.is_discrete;
        // How much there is room for, and what the limit leaves open.
        let mut tops: Vec<VarId> = Vec::new();
        let mut room = None;
        if let Some(capacity) = c.capacity {
            // What leaves in this step makes room in it, leaks too: "inflow volume =
            // MIN((Capacity - Conveyor)/DT + total outflow volume, explicit inflow
            // volume)" (isee's help, "Flow prioritization").
            let mut held = Sum::Of(c.var);
            for &flow in &c.outflows {
                held = held - Sum::Of(flow) * DT;
            }
            let mut left = Sum::Of(capacity) - held;
            for &flow in &theirs {
                left = left - Sum::Of(flow) * DT;
            }
            // On one that is full there is none, and not what rounding leaves, or a
            // speck of material would hold a place on it.
            let least = Sum::Of(capacity) * Sum::Number(1e-12);
            let is_full = two(Binary::Lt, left.clone(), least);
            let left = Sum::If(Box::new([is_full, Sum::Number(0.0), left.or_none()]));
            let top = self.beside(c.var, "room", Class::Value)?;
            self.write(top, left)?;
            tops.push(top);
            room = Some(top);
        }
        let mut spent: Option<(VarId, Sum)> = None;
        if let Some(limit) = c.inflow_limit {
            let open = self.beside(c.var, "open", Class::Value)?;
            if is_discrete {
                // "For discrete conveyors, the full amount allowed each time unit
                // is allowed to enter in a single DT" (XMILE 1.0 section 4.2.1).
                let time = Sum::Clock(Clock::Time);
                let unit = (time + DT * Sum::Number(STEP_TOLERANCE)).floor();
                let last = self.state(c.var, "unit", unit.clone())?;
                self.write(last, unit.clone())?;
                let so_far = self.state(c.var, "spent", Sum::Number(0.0))?;
                let before = self.beside(c.var, "before", Class::Value)?;
                let is_new = two(Binary::Ne, unit, Sum::Of(last));
                let spent_before = Sum::If(Box::new([is_new, Sum::Number(0.0), Sum::Of(so_far)]));
                self.write(before, spent_before)?;
                self.write(open, (Sum::Of(limit) - Sum::Of(before)).or_none())?;
                spent = Some((so_far, Sum::Of(before)));
            } else {
                self.write(open, Sum::Of(limit).or_none() * DT)?;
            }
            tops.push(open);
        }
        // What is left of each once the inflows so far are served; and of the
        // room, for whole units.
        let mut tops: Vec<Sum> = tops.into_iter().map(Sum::Of).collect();
        let mut units_left = room.map(|room| Sum::Of(room).units());
        let mut all_asked = Vec::with_capacity(ours.len());
        for (k, &flow) in ours.iter().enumerate() {
            let Some(asked) = self.given(flow) else {
                continue;
            };
            all_asked.push((flow, asked));
            // One from outside its model has to be what it is there: the belt says so
            // if that is less than nothing.
            let is_ours = !self.flat.scopes[scope as usize]
                .bound
                .contains(&(flow.0 - first));
            let asked = Sum::Of(asked);
            let asked = if is_ours { asked.or_nothing() } else { asked };
            let moved = self.moved(flow)?;
            if tops.is_empty() && c.arrest.is_none() && !is_discrete {
                self.write(flow, asked)?;
                self.write(moved, Sum::Of(flow) * DT)?;
                continue;
            }
            let cleared = if is_discrete {
                self.beside(flow, "cleared", Class::Value)?
            } else {
                moved
            };
            let brings = tops
                .iter()
                .fold(asked * DT, |x, top| x.at_most(top.clone()));
            self.write(cleared, brings.unless(c.arrest))?;
            if is_discrete {
                // Whole units enter, and what is short of one waits for the rest.
                let part = self.state(flow, "part", Sum::Number(0.0))?;
                let sum = Sum::Of(part) + Sum::Of(cleared);
                let units = sum.clone().units();
                let units = match &units_left {
                    Some(left) => units.at_most(left.clone()),
                    None => units,
                };
                self.write(moved, units.or_nothing().unless(c.arrest))?;
                self.write(part, sum - Sum::Of(moved))?;
            }
            self.write(flow, Sum::Of(moved) / DT)?;
            if let Some((_, all)) = &mut spent {
                *all = all.clone() + Sum::Of(cleared);
            }
            if k + 1 < ours.len() {
                // In a variable of its own, so that no equation grows with the
                // number of the inflows.
                for top in &mut tops {
                    let left = self.beside(flow, "left", Class::Value)?;
                    self.write(left, top.clone() - Sum::Of(cleared))?;
                    *top = Sum::Of(left);
                }
                if let Some(units) = &mut units_left {
                    let left = self.beside(flow, "units_left", Class::Value)?;
                    self.write(left, units.clone() - Sum::Of(moved))?;
                    *units = Sum::Of(left);
                }
            }
        }
        if let Some((so_far, all)) = spent {
            self.write(so_far, all)?;
        }
        Ok(all_asked)
    }

    /// The belt a step on.
    fn moves(&mut self, c: &FlatConveyor, model: usize, tables: &[Option<VarId>]) -> Lowered<()> {
        let or = |v: Option<VarId>, n: f64| Argument::Value(v.map_or(Sum::Number(n), Sum::Of));
        let mut given = vec![
            Argument::Value(Sum::Of(c.transit_time)),
            or(c.sample, 1.0),
            or(c.arrest, 0.0),
        ];
        given.extend(values(&c.fractions));
        let places = c.shape.places.iter();
        for ((&flow, place), table) in c.inflows.iter().zip(places).zip(tables) {
            given.push(Argument::Value(Sum::Of(self.moved(flow)?)));
            given.extend(table.map(Argument::Table));
            if let Place::Source(_) | Place::Beside(_) = place
                && let Some((belt, fractions)) = self.leaks_from(flow, model)?
            {
                given.push(Argument::Belt(belt));
                given.extend(fractions);
            }
        }
        self.write(c.belt, Sum::Belt(Part::Move, c.belt, given))
    }

    /// The fraction of a leak: what the leak says, or else the flow's own
    /// equation. One that has neither yet "does not yet simulate" (XMILE 1.0
    /// section 4.3).
    fn fraction(&mut self, flow: VarId, text: Option<NodeId>) -> Option<VarId> {
        let Some(n) = text else {
            return self.given(flow);
        };
        if let Some(&known) = self.made.given.get(&flow) {
            return known;
        }
        let scope = self.flat.var(flow).scope;
        let option = ConveyorOption::LeakFraction;
        let made = self.option(scope, flow, option, n);
        let made = made.map_err(|fault| {
            let (text, fault) = in_option(option, fault);
            self.report(flow, text, &fault);
        });
        self.made.given.insert(flow, made.ok());
        made.ok()
    }

    /// The variable that has what a flow of a conveyor was given for its equation,
    /// the flow itself being what the conveyor makes of it; none if something is
    /// wrong with that, which is told of the flow.
    pub fn given(&mut self, flow: VarId) -> Option<VarId> {
        if let Some(&known) = self.made.given.get(&flow) {
            return known;
        }
        let var = self.flat.var(flow);
        let s = &self.flat.scopes[var.scope as usize];
        let (model, i) = (s.model, flow.0 - s.first);
        let own = var.equations;
        let is_bound = s.bound.contains(&i);
        let equations = if is_bound {
            Ok((own, (0, 0)))
        } else if !self.faults_of(flow).is_empty() {
            Err(Vec::new())
        } else {
            self.value_equations(flow, model, i as usize)
        };
        let made = equations.and_then(|(equations, initial)| {
            let given = self.beside(flow, "given", Class::Value);
            let given = given.map_err(|fault| vec![(None, fault)])?;
            for range in [equations, initial] {
                for e in &mut self.flat.equations[range.0 as usize..range.1 as usize] {
                    e.var = given;
                }
            }
            let var = &mut self.flat.vars[given.0 as usize];
            (var.equations, var.initial) = (equations, initial);
            Ok(given)
        });
        let is_leak = self.models[model].conveyors.leaves.contains_key(&i);
        let made = made.map_err(|wrong| {
            for (text, mut fault) in wrong {
                if is_leak && fault.kind == FindingKind::NoEquation {
                    let option = ConveyorOption::LeakFraction.name();
                    fault.message = format!("the leak has no {option} yet");
                }
                self.report(flow, text, &fault);
            }
        });
        self.made.given.insert(flow, made.ok());
        made.ok()
    }

    /// A variable that has what an option comes to.
    fn option(
        &mut self,
        scope: u32,
        of: VarId,
        option: ConveyorOption,
        n: NodeId,
    ) -> Lowered<VarId> {
        let v = self.beside(of, &option.name().replace(' ', "_"), Class::Value)?;
        let dims = self.flat.var(v).dims.clone();
        self.text = None;
        let cx = self.start(scope, v, &dims, None);
        let x = self.expression(&cx, n, Read::Each)?;
        self.settle(v, x);
        Ok(v)
    }

    /// A value that is kept from one step to the next, and starts as `first`.
    /// What it is taken from is still to be written.
    fn state(&mut self, of: VarId, what: &str, first: Sum) -> Lowered<VarId> {
        let v = self.beside(of, what, Class::Previous)?;
        self.write(v, first)?;
        let var = &mut self.flat.vars[v.0 as usize];
        var.initial = std::mem::take(&mut var.equations);
        Ok(v)
    }

    /// How much a flow of a conveyor moves in a step.
    fn moved(&mut self, flow: VarId) -> Lowered<VarId> {
        if let Some(&moved) = self.made.moved.get(&flow) {
            return Ok(moved);
        }
        let moved = self.beside(flow, "moved", Class::Value)?;
        self.made.moved.insert(flow, moved);
        Ok(moved)
    }

    fn belt(&mut self, v: VarId) -> Lowered<VarId> {
        if let Some(&belt) = self.made.belts.get(&v) {
            return Ok(belt);
        }
        let belt = self.beside(v, "belt", Class::Belt)?;
        self.made.belts.insert(v, belt);
        Ok(belt)
    }

    /// The belt of a variable, if that is a conveyor.
    fn belt_of(&mut self, v: VarId) -> Lowered<Option<VarId>> {
        let var = self.flat.var(v);
        let s = &self.flat.scopes[var.scope as usize];
        let is_one = !var.made && {
            let i = v.0 - s.first;
            self.models[s.model].conveyors.all.contains_key(&i)
        };
        is_one.then(|| self.belt(v)).transpose()
    }

    /// Makes a variable over the dimensions of `of` that nobody wrote. It is in
    /// the scope that `of` is in, where equations can read both.
    fn beside(&mut self, of: VarId, what: &str, class: Class) -> Lowered<VarId> {
        let dims = self.flat.var(of).dims.clone();
        self.room_for(&dims, 1)?;
        let name = self.hidden_name(of, what);
        let name = self.names.sym(&name);
        let var = self.flat.var(of);
        let none = (0, 0);
        let made = Var {
            scope: var.scope,
            name,
            class,
            dims,
            len: var.len,
            equations: none,
            initial: none,
            tables: none,
            written: false,
            made: true,
            owner: var.owner,
            declared: Vec::new(),
        };
        self.flat.vars.push(made);
        Ok(VarId(self.flat.vars.len() as u32 - 1))
    }

    /// Gives `v` one equation for all of its elements, the one that was begun.
    fn settle(&mut self, v: VarId, x: ExprId) {
        let equation = self.equation(v, None, x);
        let equations = self.keep(vec![equation]);
        let var = &mut self.flat.vars[v.0 as usize];
        var.equations = equations;
        // A flow may be nothing but a table by its own equation.
        if var.class == Class::Table {
            var.class = Class::Value;
        }
    }

    fn write(&mut self, v: VarId, sum: Sum) -> Lowered<()> {
        let var = self.flat.var(v);
        let (scope, dims) = (var.scope, var.dims.clone());
        self.text = None;
        let cx = self.start(scope, v, &dims, None);
        let x = self.sum(&cx, &sum)?;
        self.settle(v, x);
        Ok(())
    }

    fn sum(&mut self, cx: &Context, sum: &Sum) -> Lowered<ExprId> {
        let x = match sum {
            Sum::Of(v) => self.all_of(cx, *v)?,
            Sum::Number(n) => self.flat.exprs.number(*n),
            Sum::Clock(clock) => self.flat.exprs.push(Op::Clock(*clock)),
            Sum::Floor(of) => {
                let x = self.sum(cx, of)?;
                self.flat.exprs.unary(Unary::Int, x)
            }
            Sum::Two(op, both) => {
                let [a, b] = &**both;
                let (a, b) = (self.sum(cx, a)?, self.sum(cx, b)?);
                self.flat.exprs.binary(*op, a, b)
            }
            Sum::If(all) => {
                let [c, t, f] = &**all;
                let (c, t, f) = (self.sum(cx, c)?, self.sum(cx, t)?, self.sum(cx, f)?);
                self.flat.exprs.choose(c, t, f)
            }
            Sum::Belt(part, belt, given) => {
                let args = self.arguments(cx, given)?;
                self.ask(cx, *part, *belt, &args)?
            }
        };
        self.held(cx, x)
    }

    fn arguments(&mut self, cx: &Context, given: &[Argument]) -> Lowered<Vec<ExprId>> {
        let mut one = |given: &Argument| match given {
            Argument::Value(sum) => self.sum(cx, sum),
            Argument::Table(v) => {
                let access = self.table_access(cx, *v, None, Read::Each, Span::default())?;
                let zero = self.flat.exprs.number(0.0);
                Ok(self.flat.exprs.push(Op::Lookup(None, *v, access, zero)))
            }
            Argument::Belt(belt) => self.ask(cx, Part::Size, *belt, &[]),
        };
        given.iter().map(&mut one).collect()
    }

    /// Asks something of the belt that goes with each element of an equation.
    fn ask(&mut self, cx: &Context, part: Part, belt: VarId, args: &[ExprId]) -> Lowered<ExprId> {
        let x = self.reference(cx, belt, None, Read::Each, Pairing::Full, Span::default())?;
        let Op::Load(_, access) = self.flat.exprs.op(x) else {
            unreachable!("it is over the same dimensions")
        };
        let args = self.flat.exprs.list(args);
        Ok(self.flat.exprs.push(Op::Belt(part, belt, access, args)))
    }

    /// What a list of a conveyor's start comes to for the conveyor itself: all that
    /// the belt is loaded with.
    pub fn listed(&mut self, cx: &Context) -> Lowered<ExprId> {
        let belt = self.belt(cx.me)?;
        self.reference(cx, belt, None, Read::Each, Pairing::Full, Span::default())
    }

    /// `conveyor[n]`, at a subscript more than it has dimensions: what its nth
    /// slat from the exit holds (XMILE 1.0 section 3.7.1). None for what is no
    /// conveyor, or has no more subscripts than dimensions.
    pub fn slat(
        &mut self,
        cx: &Context,
        v: VarId,
        subscripts: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<Option<ExprId>> {
        let var = self.flat.var(v);
        let own = var.dims.len() - self.flat.scopes[var.scope as usize].outer.len();
        let Some((&n, rest)) = subscripts.split_last().filter(|s| s.1.len() == own) else {
            return Ok(None);
        };
        let Some(belt) = self.belt_of(v)? else {
            return Ok(None);
        };
        if matches!(
            self.ast.node(n),
            Node::Star | Node::StarOf(_) | Node::Range(..) | Node::Position(_)
        ) {
            return super::fault(
                FindingKind::Unsupported,
                self.ast.span(n),
                "of what is on a conveyor one slat can be read by its number, or all of them by the conveyor's name in SUM, MEAN, MIN, MAX, STDDEV or SIZE",
            );
        }
        let rest = Some(rest).filter(|rest| !rest.is_empty());
        let access = self.access(cx, belt, rest, read, Pairing::Direct, span)?;
        self.one_belt(access, span)?;
        let at = self.ast.span(n);
        let n = self.expression(cx, n, read)?;
        if let Op::Const(number) = self.flat.exprs.op(n)
            && (number < 1.0 || number.is_nan())
        {
            let message = "the slats of a conveyor are counted from 1, at the exit";
            return super::fault(FindingKind::Subscript, at, message);
        }
        let args = self.flat.exprs.list(&[n]);
        Ok(Some(self.flat.exprs.push(Op::Belt(
            Part::Slat,
            belt,
            access,
            args,
        ))))
    }

    /// What a function makes of the slats of a conveyor, for a read of one by
    /// itself where an array is wanted: "all of these functions MUST work on all
    /// container objects" (XMILE 1.0 section 3.7.1). Their sum is the conveyor's
    /// own value. None for another read.
    pub fn of_slats(&mut self, x: ExprId, part: Part, span: Span) -> Lowered<Option<ExprId>> {
        let Op::Load(v, access) = self.flat.exprs.op(x) else {
            return Ok(None);
        };
        let Some(belt) = self.belt_of(v)? else {
            return Ok(None);
        };
        self.one_belt(access, span)?;
        let args = self.flat.exprs.list(&[]);
        Ok(Some(
            self.flat.exprs.push(Op::Belt(part, belt, access, args)),
        ))
    }

    fn one_belt(&self, access: crate::ir::Access, span: Span) -> Lowered<()> {
        if !self.flat.exprs.is_computed(access) {
            return Ok(());
        }
        super::fault(
            FindingKind::Unsupported,
            span,
            "which conveyor the slats are of cannot change as the model runs",
        )
    }

    /// Refuses a function of an array of conveyors by its name alone, whose
    /// elements and whose slats it could as well be of.
    pub fn not_both(&mut self, scope: u32, arg: NodeId, span: Span) -> Lowered<()> {
        let Node::Name(name) = self.ast.node(arg) else {
            return Ok(());
        };
        let Some(v) = self.find(scope, name) else {
            return Ok(());
        };
        if self.belt_of(v)?.is_none() {
            return Ok(());
        }
        let name = self.names.str(name);
        let message = format!(
            "'{name}' is an array of conveyors, and this could be of its elements or of what is on each: write '{name}[*]' for the elements"
        );
        super::fault(FindingKind::Dimensions, span, message)
    }
}
