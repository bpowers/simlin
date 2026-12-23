// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What there is to know of a model as it is written, whatever uses it: a flow
//! that a stock has twice, an equation for an element there is none of, an
//! element that no equation is for, and an equation that is still to be written.

use super::models::{Model, ModelVar, VarKind};
use super::{Lower, listed, point, set_of};
use crate::finding::{Finding, FindingKind};
use crate::ir::{Axis, points};
use crate::project::{self, At, Kind};
use simlin_base::dimensions::NONE;
use simlin_base::parse::{Node, NodeId};

/// Which elements an equation that is not written yet is for.
enum Unwritten {
    All,
    /// These, and all that have no equation of their own if it is so said.
    Some(Vec<String>, bool),
}

impl Lower<'_> {
    /// Everything there is to know of the project's models as they are written.
    pub fn notes(&mut self) -> Vec<Finding> {
        let mut out = Vec::new();
        for (m, written) in self.project.models.iter().enumerate() {
            if self.hides.contains(&m) {
                continue;
            }
            for (i, variable) in written.variables.iter().enumerate() {
                let mut say = |kind, element: Option<String>, message| {
                    out.push(Finding {
                        variable: Some(variable.name.clone()),
                        element,
                        ..Finding::of_model(kind, &written.name, message)
                    });
                };
                if let Some(message) = self.repeated_flows(&variable.kind) {
                    say(FindingKind::RepeatedFlow, None, message);
                }
                let model = &self.models[m];
                if let Some(message) = self.overdrawn(model, i) {
                    say(FindingKind::TooManyLeaks, None, message);
                }
                if let Some(message) = self.leak_fraction(model, i) {
                    say(FindingKind::LeakFraction, None, message);
                }
                let var = &model.vars[i];
                // Which element an equation is for is known when the dimensions
                // are, and no array is larger than there is room for.
                let elements = points(&var.dims, set_of(var.dims.len()));
                if var.faults.iter().any(|(text, _)| text.is_none())
                    || elements > self.limits.numbers
                {
                    continue;
                }
                for (named, key) in self.elements_of_nothing(var, variable) {
                    let message = format!(
                        "it has an equation for '{named}', which is no element of it, so that is left out"
                    );
                    say(FindingKind::NoElement, Some(key), message);
                }
                if !var.faults.is_empty() {
                    continue;
                }
                for element in self.without_equation(var) {
                    let message = format!(
                        "it has no equation for '{element}', and none for the elements that are not listed, so that is 0"
                    );
                    say(FindingKind::NoElementEquation, Some(element), message);
                }
                let what = match self.unwritten(model, var) {
                    None => continue,
                    Some(Unwritten::All) => String::new(),
                    Some(Unwritten::Some(elements, rest)) => {
                        let mut of: Vec<String> =
                            elements.iter().map(|e| format!("'{e}'")).collect();
                        if rest {
                            of.push("every element with no equation of its own".to_string());
                        }
                        format!(" for {}", of.join(", "))
                    }
                };
                let missing = match var.kind {
                    VarKind::Stock(..) | VarKind::Conveyor => "no initial value",
                    _ => "no equation",
                };
                let message = format!(
                    "it has {missing}{what} yet, only a NaN where that belongs, as Vensim's 'A FUNCTION OF(...)' is read: so it is not a number, and what is worked out from it is not to be relied on"
                );
                say(FindingKind::Unwritten, None, message);
            }
        }
        out
    }

    fn repeated_flows(&mut self, kind: &Kind) -> Option<String> {
        let [inflows, outflows] = kind.flows()?;
        let mut lists = Vec::new();
        for (what, flows) in [("inflows", inflows), ("outflows", outflows)] {
            let mut seen = Vec::with_capacity(flows.len());
            let mut twice = Vec::new();
            for flow in flows {
                let flow = self.names.sym(flow);
                if !seen.contains(&flow) {
                    seen.push(flow);
                } else if !twice.contains(&flow) {
                    twice.push(flow);
                }
            }
            if !twice.is_empty() {
                let names = twice.iter().map(|&f| format!("'{}'", self.names.str(f)));
                let names: Vec<String> = names.collect();
                lists.push(format!("{} twice among its {what}", listed(&names)));
            }
        }
        (!lists.is_empty())
            .then(|| format!("it has {}: each flow counts once", lists.join(", and ")))
    }

    /// The elements that a variable's equations are for and that there are none
    /// of, as they are written and by their canonical names, each once.
    fn elements_of_nothing(
        &self,
        var: &ModelVar,
        written: &project::Variable,
    ) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (clause, written) in var.clauses.iter().zip(&written.clauses) {
            if let (Some(NONE), At::Element(named)) = (clause.element, &written.at) {
                let key = self.canonical_element(named);
                if out.iter().all(|o| o.1 != key) {
                    out.push((named.clone(), key));
                }
            }
        }
        out
    }

    /// The elements of a variable that has equations for some of them alone and
    /// that are none of those.
    fn without_equation(&self, var: &ModelVar) -> Vec<String> {
        let is_for_all = |c: &super::models::Clause| c.element.is_none() && c.equation.is_some();
        if var.clauses.iter().all(|c| c.element.is_none()) || var.clauses.iter().any(is_for_all) {
            return Vec::new();
        }
        let mut has = vec![false; elements(&var.dims)];
        for c in &var.clauses {
            // A table of its own is what an element is.
            if let Some(at) = c.element.filter(|&at| at != NONE)
                && (c.equation.is_some() || c.table.is_some())
            {
                has[at as usize] = true;
            }
        }
        let without = (0..has.len()).filter(|&at| !has[at]);
        without
            .map(|at| self.element(at as u32, &var.dims))
            .collect()
    }

    /// Whether a variable's equation, or one of its elements', is a number that
    /// is none and nothing else: what stands for an equation that is still to be
    /// written.
    ///
    /// Of a model with a variable by the name `nan` nothing is said: which of the
    /// two such a text means, whoever wrote it knows.
    fn unwritten(&self, model: &Model, var: &ModelVar) -> Option<Unwritten> {
        let is_none = |n: NodeId| matches!(self.ast.node(n), Node::Number(v) if v.is_nan());
        let is_unwritten = |n: Option<NodeId>| n.is_some_and(is_none);
        if !var.clauses.iter().any(|c| is_unwritten(c.equation)) {
            return None;
        }
        let names_a_variable = self.names.get("nan");
        if names_a_variable.is_some_and(|n| model.index.contains_key(&n)) {
            return None;
        }
        let rest = var.clauses.iter().rev().find(|c| c.element.is_none());
        let rest = rest.and_then(|c| c.equation);
        let mut own = vec![None; elements(&var.dims)];
        for c in &var.clauses {
            if let Some(at) = c.element.filter(|&at| at != NONE && c.equation.is_some()) {
                own[at as usize] = c.equation;
            }
        }
        let falls_back = own.contains(&None);
        let unwritten = own.iter().enumerate().filter(|(_, n)| is_unwritten(**n));
        let unwritten: Vec<String> = unwritten
            .map(|(at, _)| self.element(at as u32, &var.dims))
            .collect();
        let of_rest = falls_back && is_unwritten(rest);
        let every_one = own.iter().all(|n| is_unwritten(n.or(rest)));
        match (every_one, unwritten.is_empty() && !of_rest) {
            (true, _) => Some(Unwritten::All),
            (false, true) => None,
            (false, false) => Some(Unwritten::Some(unwritten, of_rest)),
        }
    }

    /// The names of an element of a variable, with commas between.
    fn element(&self, at: u32, dims: &[Axis]) -> String {
        element_name(&self.flat.dims, &self.names, at, dims)
    }
}

/// The names of an element of a variable over some dimensions, one for each.
pub fn element_names(
    all: &simlin_base::dimensions::Dims,
    names: &simlin_base::names::Names,
    at: u32,
    dims: &[Axis],
) -> Vec<String> {
    let on = point(at, dims).into_iter().zip(dims);
    on.map(|(p, d)| all.element_name(d.dim, p, names)).collect()
}

/// The same with commas between; nothing of a variable over no dimension.
pub fn element_name(
    all: &simlin_base::dimensions::Dims,
    names: &simlin_base::names::Names,
    at: u32,
    dims: &[Axis],
) -> String {
    element_names(all, names, at, dims).join(",")
}

/// How many elements an array over some dimensions has.
fn elements(dims: &[Axis]) -> usize {
    points(dims, set_of(dims.len())) as usize
}
