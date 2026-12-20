// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A conveyor as a step on the way around a loop.
//!
//! What leaves a conveyor now is what came on a transit time ago, so its equation
//! says nothing of what more on it does. The reference has the response "as if it
//! were the eventual response -- analogous to the perfect mixing assumption"
//! (docs/reference/ltm--loops-that-matter.md, section 7.2): what leaves would be
//! what is on it over its transit time. So a conveyor is a stock like any other,
//! whose content changes by its net flow, and what is on it moves what leaves at
//! its end by that quotient. The effect is shown with its sign and its size when
//! the outflow does change, and not when it first could have.
//!
//! The paper has no rule for the rest: for a leak, for how much one slat holds,
//! and for what changes the way that material rides -- a transit time, a condition
//! to sample or to be arrested by, a leak's fraction. A link through one of those
//! has no score, and a loop with such a link is known and has none
//! ([`How::Unscored`](super::links::How)).

use super::split::Role;
use crate::belt::{Part, Place};
use crate::ir::{ExprId, Op, Reducer, VarId};
use crate::lower::{Equation, Flat};
use crate::names::Map;
use crate::project::ConveyorOption;

/// What a link that has no score goes by.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Unscored {
    /// What leaks from a conveyor.
    Leak,
    /// What single slats of a conveyor hold.
    Slats,
    /// What says how a conveyor carries.
    Option(ConveyorOption),
}

impl Unscored {
    /// As a sentence has it: a loop "passes a leak".
    pub fn name(self) -> &'static str {
        match self {
            Unscored::Leak => "a leak",
            Unscored::Slats => "the slats of a conveyor",
            Unscored::Option(option) => match option {
                ConveyorOption::TransitTime => "a transit time",
                ConveyorOption::Sample => "a sample condition",
                ConveyorOption::Arrest => "an arrest condition",
                ConveyorOption::LeakFraction => "a leak fraction",
                other => other.name(),
            },
        }
    }
}

/// What is added to a flat project for the loops of its conveyors.
#[derive(Default)]
pub struct Conveyors {
    /// For each conveyor, that its content changes by its net flow, as an equation
    /// that reads that. No run works it out: what is on a conveyor is what its belt
    /// says.
    pub contents: Vec<Equation>,
    /// For each, what would leave at its end if what is on it were mixed.
    mixed: Vec<VarId>,
    /// The leaks that come onto a conveyor beside what they leaked from, each with what
    /// leaves that at its end, which some of it does at once.
    beside: Vec<(VarId, VarId)>,
    /// The variables that are steps of their own though nobody wrote them.
    pub roles: Map<VarId, Role>,
    /// Those of them that no score is known of what they move, each with what it is and
    /// the sign that what it moves has by it if there is one, and else no number.
    unscored: Map<VarId, (Unscored, f64)>,
}

impl Conveyors {
    /// Adds the net flow of each conveyor, and what would leave it if it were mixed.
    pub fn open(flat: &mut Flat) -> Conveyors {
        let mut out = Conveyors::default();
        for c in 0..flat.conveyors.len() {
            let conveyor = flat.conveyors[c].clone();
            let places = conveyor.inflows.iter().zip(&conveyor.shape.places);
            let beside = places.filter(|(_, place)| matches!(place, Place::Beside(_)));
            let end = conveyor.outflows[0];
            out.beside.extend(beside.map(|(&leak, _)| (leak, end)));
            let (of, [net, mixed]) = (conveyor.var, conveyor.for_loops);
            let mut add = |mut equation: Equation, role| {
                let v = VarId(flat.vars.len() as u32);
                let at = flat.equations.len() as u32;
                equation.var = v;
                flat.equations.push(equation);
                let mut var = flat.var(conveyor.belt).clone();
                var.class = crate::lower::Class::Value;
                (var.equations, var.initial, var.tables) = ((at, at + 1), (0, 0), (0, 0));
                flat.vars.push(var);
                out.roles.insert(v, role);
                v
            };
            let mut contents = net.clone();
            let net = add(net, Role::Net);
            out.mixed.push(add(mixed, Role::Taken));
            // Over the conveyor's own dimensions, as what its belt says is.
            let own = flat.equations(flat.var(of).equations)[0].x;
            contents.x = flat.exprs.push(flat.exprs.op(own));
            flat.exprs.read_from(contents.x, net);
            contents.var = of;
            out.contents.push(contents);
            let fractions = conveyor.fractions.iter().map(|&v| Some(v));
            let options = [
                (ConveyorOption::TransitTime, Some(conveyor.transit_time)),
                (ConveyorOption::Sample, conveyor.sample),
                (ConveyorOption::Arrest, conveyor.arrest),
            ];
            let options = options.into_iter();
            for (option, v) in options.chain(fractions.map(|v| (ConveyorOption::LeakFraction, v))) {
                let Some(v) = v else { continue };
                out.roles.insert(v, Role::Option(option));
                // The longer the ride, the less would leave.
                let is_time = option == ConveyorOption::TransitTime;
                let sign = if is_time { -1.0 } else { f64::NAN };
                out.unscored.insert(v, (Unscored::Option(option), sign));
            }
        }
        out
    }

    /// Whether what a variable comes to is what a belt says, and not its equation.
    pub fn is_content(&self, v: VarId) -> bool {
        self.contents.iter().any(|e| e.var == v)
    }

    /// What a variable is if no score is known of what it moves, and the sign of that.
    pub fn unscored(&self, v: VarId) -> Option<(Unscored, f64)> {
        self.unscored.get(&v).copied()
    }

    /// Whether what a leak brings beside what it leaked from leaves at once by a flow.
    pub fn is_beside(&self, leak: VarId, end: VarId) -> bool {
        self.beside.contains(&(leak, end))
    }

    /// Calls `f` for each variable that an expression reads, a conveyor for its belt,
    /// and with that what would leave it for what does.
    pub fn reads(&self, flat: &Flat, x: ExprId, f: &mut dyn FnMut(VarId)) {
        flat.exprs.reads(x, &mut |v, _| f(flat.of_belt(v)));
        flat.exprs.each(x, &mut |x| {
            if let Op::Belt(Part::Out, belt, ..) = flat.exprs.op(x) {
                let c = flat.var(belt).tables.0 as usize;
                f(self.mixed[c]);
                flat.conveyors[c].sample.into_iter().for_each(&mut *f);
            }
        });
    }

    /// Calls `f` for each link between variables that no equation shows.
    pub fn links(&self, flat: &Flat, f: &mut dyn FnMut(VarId, VarId)) {
        for e in &self.contents {
            flat.exprs.reads(e.x, &mut |net, _| f(net, e.var));
        }
    }

    /// What would leave a conveyor if it were mixed, for what does leave at its end.
    pub fn mixed(&self, flat: &Flat, belt: VarId) -> VarId {
        self.mixed[flat.var(belt).tables.0 as usize]
    }
}

/// The sign of what a belt gives as there is more on it, if there is one.
pub fn sign_of(part: Part) -> f64 {
    match part {
        Part::Out | Part::Slat => 1.0,
        Part::Each(Reducer::Mean | Reducer::Max | Reducer::Min) => 1.0,
        _ => f64::NAN,
    }
}
