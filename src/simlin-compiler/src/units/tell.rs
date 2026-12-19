// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Saying what is wrong: each thing once, of a variable that a person wrote and
//! where in its text it is, with the units on both sides.

use std::collections::HashSet;

use super::algebra::{DIMENSIONLESS, UnitId, Units};
use super::check::{At, Checker, Why};
use crate::finding::{Finding, FindingKind, Place};
use crate::ir::{Binary, ExprId, Op, Ternary, VarId};
use crate::lower::{Class, Target, Text};
use crate::names::PATH;

/// Whose a false claim is.
struct Whose {
    /// The variable that a person wrote to tell it of.
    told: VarId,
    /// Where it is: that variable, or one of a function that its equation calls.
    origin: VarId,
    /// The text it is in, if it is in one.
    text: Option<Text>,
}

impl Checker<'_> {
    /// Tells the claims found false, but for those of models that give no units,
    /// and gives back the units.
    pub fn tell(mut self) -> (Units, Vec<Finding>) {
        self.telling = true;
        let mut all = Vec::new();
        for (at, why, off) in std::mem::take(&mut self.untrue) {
            self.at = at;
            let whose = self.whose(at);
            let is_inside = whose.told != whose.origin;
            let mut message = self.describe(at, why, off);
            if is_inside {
                let origin = self.flat.var(whose.origin);
                let (function, name) = (
                    self.function(origin.scope),
                    self.flat.names.str(origin.name),
                );
                message = format!(
                    "inside {function}, as it is used here, '{name}' is inconsistent: {message}"
                );
            }
            // One thing wrong in a function's body, or of a variable that does
            // not say what its units are, soon puts everything around it in the
            // wrong. The first is where to look.
            let once = if is_inside {
                self.flat.var(whose.origin).scope.to_string()
            } else if self.is_said(whose.told) {
                message.clone()
            } else {
                String::new()
            };
            all.push((whose, is_inside, once, message, self.place_of(why)));
        }
        all.sort_by_key(|one| one.0.told);
        let mut findings = Vec::new();
        let (mut told, mut told_of_functions) = (HashSet::new(), HashSet::new());
        for (whose, is_inside, once, message, x) in all {
            let var = self.flat.var(whose.told);
            let model = self.flat.scopes[var.scope as usize].model;
            // A mistake in a function is one, however many calls of it have it.
            let is_new = self.project.gives_units(model)
                && told.insert((model, var.name, once))
                && (!is_inside || told_of_functions.insert((model, message.clone())));
            if is_new {
                let text = whose.text.filter(|_| !is_inside).zip(x);
                let place = text.map(|(text, x)| Place {
                    clause: text.clause as usize,
                    initial: text.initial,
                    span: self.flat.exprs.span(x),
                });
                let project = self.project.project;
                let kind = FindingKind::Units;
                findings.push(self.flat.finding(project, whose.told, kind, place, message));
            }
        }
        (self.units, findings)
    }

    fn whose(&self, at: At) -> Whose {
        let text = at
            .equation
            .and_then(|e| self.flat.equations[e as usize].text);
        let user = |v: VarId| self.flat.scopes[self.flat.var(v).scope as usize].by;
        // What a module's input is connected to is no text, and the module's.
        let origin = match text {
            Some(text) => text.var,
            None if at.equation.is_some() => user(at.var).unwrap_or(at.var),
            None => at.var,
        };
        let is_persons = |v: VarId| {
            let var = self.flat.var(v);
            let model = self.flat.scopes[var.scope as usize].model;
            var.written && !self.project.is_function(model)
        };
        let mut told = origin;
        while !is_persons(told)
            && let Some(by) = user(told)
        {
            told = by;
        }
        Whose { told, origin, text }
    }

    /// The part of an equation that a claim is about.
    fn place_of(&self, why: Why) -> Option<ExprId> {
        match why {
            Why::Equation(x) | Why::Parts(x, ..) | Why::Fallback(x, _) => Some(x),
            Why::DelayTime(x) | Why::Root(x, _) => Some(x),
            Why::Flow(_) => None,
        }
    }

    /// The name of the function or the module that a use of a model is of.
    fn function(&self, scope: u32) -> &str {
        let prefix = &self.flat.scopes[scope as usize].prefix;
        let path = prefix.trim_end_matches(PATH);
        path.rsplit(PATH).next().unwrap_or_default()
    }

    fn describe(&mut self, at: At, why: Why, off: UnitId) -> String {
        let flat = self.flat;
        let sides = self.sides(at.var, why);
        let show = |unit| self.units.show(unit, &self.project.definitions.names);
        let (sides, off) = (sides.map(|unit| unit.map(show)), show(off));
        // The two sides in a sentence, or where one of them is not known, the two
        // things they are the units of.
        let differ = |one: &str, other: &str, both: &str| match &sides {
            [Some(a), Some(b)] => format!("{one} '{a}', but {other} '{b}'"),
            _ => format!("the units of {both} differ by a factor of '{off}'"),
        };
        let var = flat.var(at.var);
        match why {
            Why::Equation(_) if self.is_port[at.var.0 as usize] => {
                let input = flat.names.str(var.name);
                let by = flat.scopes[var.scope as usize].by;
                if by.is_some_and(|by| flat.var(by).class == Class::Module) {
                    let what = format!("its input '{input}'");
                    let both = format!("{what} and what that is given");
                    return differ(&format!("{what} is given units"), "has", &both);
                }
                let function = self.function(var.scope);
                let what = format!("the argument '{input}' of {function}");
                let needs = format!("{function} needs");
                let both = format!("{what} and what {needs}");
                differ(&format!("{what} has units"), &needs, &both)
            }
            Why::Equation(_) if var.class == Class::Previous => match &sides {
                [Some(a), Some(b)] => {
                    format!("PREVIOUS fallback has units '{a}' but expected '{b}'")
                }
                _ => differ("", "", "PREVIOUS and what it falls back to"),
            },
            Why::Equation(_) if var.class == Class::Delayed => differ(
                "the first value given to DELAY has units",
                "what it delays has",
                "what DELAY delays and the first value given to it",
            ),
            Why::Equation(_) => {
                let target = at.equation.map(|e| flat.equations[e as usize].target);
                let (other, both) = if self.is_said(at.var) {
                    ("the variable's specified units are", "the variable")
                } else if target != Some(Target::All) {
                    ("the variable's other elements have", "its other elements")
                } else {
                    ("elsewhere in the model it has", "the rest of the model")
                };
                let both = format!("the equation and {both}");
                differ("the equation computes to units", other, &both)
            }
            Why::Parts(x, ..) | Why::Fallback(x, _) => {
                let what = self.parts(x);
                match (flat.exprs.op(x), &sides) {
                    (Op::Ternary(Ternary::SafeDiv, ..), [Some(a), Some(b)]) => {
                        format!("SAFEDIV fallback has units '{b}' but expected '{a}'")
                    }
                    (Op::Ternary(Ternary::Sshape, ..), [Some(a), Some(b)]) => {
                        format!("SSHAPE bottom has units '{a}' but top has units '{b}'")
                    }
                    (Op::Ternary(..), [Some(a), Some(b)]) => {
                        format!("IF branches have different units: then '{a}', else '{b}'")
                    }
                    (_, [Some(a), Some(b)]) => {
                        format!("{what} should have the same units, but have '{a}' and '{b}'")
                    }
                    _ => format!(
                        "{what} should have the same units, but differ by a factor of '{off}'"
                    ),
                }
            }
            Why::DelayTime(_) => differ(
                "the time given to DELAY has units",
                "should have",
                "the time given to DELAY and of the model's time",
            ),
            Why::Root(..) if matches!(sides, [Some(_), Some(_)]) => differ(
                "what a square root is taken of has units",
                "what is made of the root wants",
                "",
            ),
            Why::Root(x, _) => match (flat.exprs.op(x), &sides[0]) {
                (Op::Unary(..), Some(of)) => format!(
                    "the argument to SQRT has units '{of}', which is not a perfect square, so its square root has no valid units"
                ),
                (Op::Binary(_, _, power), Some(of)) => {
                    let Op::Const(n) = flat.exprs.op(power) else {
                        unreachable!("only a number is half of a whole one")
                    };
                    format!(
                        "raising units '{of}' to the power {n} requires them to be a perfect square"
                    )
                }
                _ => format!("the units '{off}' have no square root"),
            },
            Why::Flow(stock) => {
                let stock = flat.names.str(flat.var(stock).name);
                differ(
                    "this flow has units",
                    &format!("the stock '{stock}' it fills or drains needs"),
                    &format!("this flow and what the stock '{stock}' needs of it"),
                )
            }
        }
    }

    /// What each side of a claim comes to now, where that is known.
    fn sides(&mut self, var: VarId, why: Why) -> [Option<UnitId>; 2] {
        let flat = self.flat;
        match why {
            Why::Equation(x) => {
                let mut sides = [
                    self.found(|c| c.walk(x)),
                    self.found(|c| Some(c.variable(var))),
                ];
                // What is remembered comes second, whichever of the two is the
                // equation at fault.
                let v = flat.var(var);
                let is_first = flat.equations(v.initial).iter().any(|e| e.x == x);
                if matches!(v.class, Class::Previous | Class::Delayed) && !is_first {
                    sides.reverse();
                }
                sides
            }
            Why::Parts(_, a, b) => [self.found(|c| c.walk(a)), self.found(|c| c.walk(b))],
            Why::Fallback(x, b) => {
                let Op::Ternary(_, over, under, _) = flat.exprs.op(x) else {
                    unreachable!("it is a SAFEDIV")
                };
                [
                    self.found(|c| c.product(over, under, -1)),
                    self.found(|c| c.walk(b)),
                ]
            }
            Why::DelayTime(x) => {
                let time = self.project.definitions.time;
                [self.found(|c| c.walk(x)), Some(time)]
            }
            Why::Flow(stock) => [
                self.found(|c| Some(c.variable(var))),
                self.found(|c| Some(c.over_time(stock))),
            ],
            Why::Root(x, root) => {
                let (Op::Unary(_, of) | Op::Binary(_, of, _)) = flat.exprs.op(x) else {
                    unreachable!("it is a root or a power")
                };
                let root = self.of.get(root as usize).copied().flatten();
                let square = root.map(|r| self.units.power(r, 2));
                let square = square.filter(|&s| self.is_certain(s));
                [self.found(|c| c.walk(of)), square]
            }
        }
    }

    /// Units worked out from what has been found, or none if they still hang on
    /// something that has not.
    fn found(&mut self, unit: impl FnOnce(&mut Self) -> Option<UnitId>) -> Option<UnitId> {
        self.factors.clear();
        let unit = unit(self).unwrap_or(DIMENSIONLESS);
        let unit = self.settled(unit);
        (self.factors.is_empty() && self.is_certain(unit)).then_some(unit)
    }

    fn parts(&self, x: ExprId) -> &'static str {
        match self.flat.exprs.op(x) {
            Op::Binary(Binary::Add, ..) => "the terms of a sum",
            Op::Binary(Binary::Sub, ..) => "the terms of a difference",
            Op::Binary(Binary::Max, ..) => "the arguments of MAX",
            Op::Binary(Binary::Min, ..) => "the arguments of MIN",
            Op::Binary(..) => "a number and what it is divided by for a remainder",
            Op::Ternary(Ternary::Sshape, ..) => "the bottom and top of SSHAPE",
            Op::Ternary(Ternary::SafeDiv, ..) => "a quotient and the value it falls back to",
            _ => "the branches of IF",
        }
    }
}
