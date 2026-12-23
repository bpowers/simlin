// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Saying what is wrong: each thing once, of a variable that a person wrote and
//! where in its text it is, with the units on both sides.

use std::collections::{HashMap, HashSet};

use super::algebra::{ANY, DIMENSIONLESS, UnitId, Units};
use super::check::{At, Checker, Why};
use crate::finding::{Finding, FindingKind, Place};
use crate::ir::{Binary, ExprId, Op, Ternary, VarId};
use crate::lower::{Class, Target, Text, listed};
use crate::project;
use simlin_base::names::PATH;
use simlin_base::parse::Span;

/// Whose a false claim is.
struct Whose {
    /// The variable that a person wrote to tell it of.
    told: VarId,
    /// Where it is: that variable, or one of a function that its equation calls.
    origin: VarId,
    /// The text it is in, if it is in one.
    text: Option<Text>,
}

/// As many of some names as a person reads, and how many more there are.
fn some(mut names: Vec<String>) -> Vec<String> {
    const MOST: usize = 5;
    if names.len() > MOST + 1 {
        let more = names.len() - MOST;
        names.truncate(MOST);
        names.push(format!("{more} others"));
    }
    names
}

impl Checker<'_> {
    /// Tells the claims found false, but for those of models that give no units,
    /// and gives back the units.
    pub fn tell(mut self) -> (Units, Vec<Finding>) {
        self.telling = true;
        let untrue = std::mem::take(&mut self.untrue);
        self.told = untrue.iter().map(|one| one.1).collect();
        // What a function makes of an argument that is wrong is off by the same
        // units, which is no other mistake.
        let mut of_arguments = HashSet::new();
        for &(at, _, off) in &untrue {
            if self.is_argument(at.var) {
                let told = self.whose(at).told;
                of_arguments.extend([(told, off), (told, self.units.power(off, -1))]);
            }
        }
        let mut all = Vec::new();
        for (at, why, off) in untrue {
            self.at = at;
            let whose = self.whose(at);
            if of_arguments.contains(&(whose.told, off)) && !self.is_argument(at.var) {
                continue;
            }
            let is_inside = whose.told != whose.origin;
            let Some(mut message) = self.describe(at, why, off) else {
                continue;
            };
            let option = at.equation.and_then(|e| self.options.get(&e));
            if let (Some(what), false) = (option, matches!(why, Why::Option(..))) {
                message = format!("in its {what}, {message}");
            }
            let place = whose.text.filter(|_| !is_inside).zip(self.span_of(why));
            let place = place.map(|(text, span)| Place {
                clause: text.clause as usize,
                initial: text.initial,
                span,
            });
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
                (self.flat.var(whose.origin).scope.to_string(), None)
            } else if self.is_said(whose.told) {
                let at = place.map(|p| (p.clause, p.initial, p.span.start, p.span.end));
                (message.clone(), at)
            } else {
                Default::default()
            };
            all.push((whose.told, is_inside, once, message, place));
        }
        all.sort_by_key(|one| one.0);
        let mut findings: Vec<Finding> = Vec::new();
        let (mut told, mut told_of_functions) = (HashSet::new(), HashSet::new());
        // Which of them is of each text, and the elements that others with the same
        // text are for.
        let mut of_text: HashMap<_, usize> = HashMap::new();
        let mut alike: Vec<Vec<String>> = Vec::new();
        for (v, is_inside, once, message, place) in all {
            let var = self.flat.var(v);
            let model = self.flat.scopes[var.scope as usize].model;
            // A mistake in a function is one, however many calls of it have it.
            let is_new = self.project.gives_units(model)
                && told.insert((model, var.name, once))
                && (!is_inside || told_of_functions.insert((model, message.clone())));
            if !is_new {
                continue;
            }
            let project = self.project.project;
            // Elements that have one equation have made one mistake.
            if let Some(p) = place {
                let first = self.flat.scopes[var.scope as usize].first;
                let clause =
                    &project.models[model].variables[(v.0 - first) as usize].clauses[p.clause];
                let text = if p.initial {
                    &clause.initial
                } else {
                    &clause.equation
                };
                let key = (
                    v,
                    message.clone(),
                    p.initial,
                    p.span.start,
                    p.span.end,
                    text,
                );
                match (of_text.get(&key), &clause.at) {
                    (Some(&first), project::At::Element(element)) => {
                        alike[first].push(format!("'{element}'"));
                        continue;
                    }
                    _ => _ = of_text.insert(key, findings.len()),
                }
            }
            alike.push(Vec::new());
            findings.push(
                self.flat
                    .finding(project, v, FindingKind::Units, place, message),
            );
        }
        for (finding, others) in findings.iter_mut().zip(alike) {
            if !others.is_empty() {
                finding.message += &format!("; and so for {}", listed(&some(others)));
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
            None if at.equation.is_some() && self.is_port[at.var.0 as usize] => {
                user(at.var).unwrap_or(at.var)
            }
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

    /// Whether a variable is an input of a function where that is called.
    fn is_argument(&self, v: VarId) -> bool {
        let by = self.flat.scopes[self.flat.var(v).scope as usize].by;
        self.is_port[v.0 as usize] && by.is_some_and(|by| self.flat.var(by).class != Class::Module)
    }

    /// Where the part of an equation is that a claim is about.
    fn span_of(&self, why: Why) -> Option<Span> {
        let exprs = &self.flat.exprs;
        match why {
            Why::Equation(x) | Why::Parts(x, ..) | Why::Fallback(x, _) => Some(exprs.span(x)),
            Why::DelayTime(x) | Why::Root(x, _) | Why::Option(x, _) => Some(exprs.span(x)),
            Why::Arms(x, i) => Some(exprs.passed_over(x)[i as usize].span),
            Why::Flow(_) => None,
        }
    }

    /// The name of the function or the module that a use of a model is of.
    fn function(&self, scope: u32) -> &str {
        let prefix = &self.flat.scopes[scope as usize].prefix;
        let path = prefix.trim_end_matches(PATH);
        path.rsplit(PATH).next().unwrap_or_default()
    }

    /// What is wrong, if it is not what something else that is told has done.
    fn describe(&mut self, at: At, why: Why, off: UnitId) -> Option<String> {
        let flat = self.flat;
        let sides = self.sides(at.var, why);
        // Nor is it known to be wrong where the two have too many units between
        // them to compare, and one of the two is not known.
        if sides.contains(&Some(ANY)) || off == ANY && sides.contains(&None) {
            return None;
        }
        let show = |unit| self.units.show(unit, &self.project.definitions.names);
        let (sides, off) = (sides.map(|unit| unit.map(show)), show(off));
        // The two sides in a sentence, or where one of them is not known, the two
        // things they are the units of.
        let differ = |one: &str, other: &str, both: &str| match &sides {
            [Some(a), Some(b)] => format!("{one} '{a}', but {other} '{b}'"),
            _ => format!("the units of {both} differ by a factor of '{off}'"),
        };
        let var = flat.var(at.var);
        Some(match why {
            Why::Equation(_) if self.is_port[at.var.0 as usize] => {
                let input = flat.names.str(var.name);
                if !self.is_argument(at.var) {
                    let what = format!("its input '{input}'");
                    let both = format!("{what} and what that is given");
                    differ(&format!("{what} is given units"), "has", &both)
                } else {
                    let function = self.function(var.scope);
                    let what = format!("the argument '{input}' of {function}");
                    let needs = format!("{function} needs");
                    let both = format!("{what} and what {needs}");
                    differ(&format!("{what} has units"), &needs, &both)
                }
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
            Why::Arms(..) => match &sides {
                [Some(a), Some(b)] => {
                    format!("IF branches have different units: then '{a}', else '{b}'")
                }
                _ => differ("", "", "the branches of IF"),
            },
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
            Why::Option(..) => {
                let what = at.equation.and_then(|e| self.options.get(&e));
                let what = format!("its {}", what.unwrap_or(&"option"));
                differ(
                    &format!("{what} computes to units"),
                    "it should have",
                    &format!("{what} and those it should have"),
                )
            }
            Why::Flow(stock) => {
                let stock = flat.names.str(flat.var(stock).name);
                differ(
                    "this flow has units",
                    &format!("the stock '{stock}' it fills or drains needs"),
                    &format!("this flow and what the stock '{stock}' needs of it"),
                )
            }
        })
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
            Why::Arms(x, i) => {
                let over = flat.exprs.passed_over(x)[i as usize];
                let mut sides = [self.found(|c| c.taken(x)), self.found(|c| c.walk(over.arm))];
                if over.is_then {
                    sides.reverse();
                }
                sides
            }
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
            Why::Option(x, wants) => [
                self.found(|c| c.walk(x)),
                self.found(|c| Some(c.wanted(wants))),
            ],
            Why::Flow(stock) => [
                self.found(|c| Some(c.variable(var))),
                self.found(|c| Some(c.over_time(stock))),
            ],
            Why::Root(x, root) => {
                let (of, twice) = match flat.exprs.op(x) {
                    Op::Binary(_, of, power) => (of, self.twice(power).unwrap_or(1)),
                    Op::Unary(_, of) => (of, 1),
                    _ => unreachable!("it is a root or a power"),
                };
                let of = self.found(|c| c.walk(of));
                let root = self.of.get(root as usize).copied().flatten();
                let square = root.map(|r| self.units.power(r, 2));
                match square.filter(|&s| self.is_certain(s)) {
                    None => [of, None],
                    square => [of.map(|of| self.units.power(of, twice)), square],
                }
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
