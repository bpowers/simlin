// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project's units for a host: what [`simlin_compiler`] finds wrong with them,
//! as diagnostics, and texts of units read by what the project declares.

use std::cell::RefCell;

use simlin_base::builtins::Loc;
use simlin_base::canonicalize;
use simlin_base::common::{EquationError, UnitError};
use simlin_base::datamodel::{self, UnitMap};
use simlin_compiler::{At, Clause, Finding, FindingKind, Kind, Project, Variable};

use super::findings;
use crate::conveyor_compile::{LeakFractionSource, leak_fraction_source};
use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};

/// Everything there is to say of the units of a project: its definitions of
/// units, the units its variables declare, and what the equations of each of
/// its models come to, those of a conveyor's parts too. For a host that does not
/// want it compiled: a [`super::Compilation`] has the same among its diagnostics.
pub fn check(project: &datamodel::Project) -> Vec<Diagnostic> {
    let main = project.default_model().map_or("main", |m| &m.name);
    let mut given = super::project::project(project, main);
    let parts = add_parts(project, &mut given);
    let found = simlin_compiler::check_units(&given).into_iter();
    let found = found.filter_map(|f| of_part(f, &parts));
    found.map(|f| diagnostic(&given, &f)).collect()
}

/// Whether a diagnostic is about units.
pub fn is_of_units(category: DiagnosticCategory) -> bool {
    use DiagnosticCategory::*;
    match category {
        UnitDefinition | UnitConsistency | UnitInference => true,
        Equation | Model | Assembly => false,
    }
}

/// A finding about the units of `given` as a diagnostic. A text that is no units,
/// or a unit declared as two things, is an error, and units that disagree are a
/// warning; none of them stops a model.
pub(super) fn diagnostic(given: &Project, f: &Finding) -> Diagnostic {
    let code = super::code(f.kind);
    let shown = findings::shown(given, f);
    let (start, end, message) = (shown.start, shown.end, shown.message);
    let (severity, error) = if f.kind == FindingKind::Units {
        let loc = Loc::new(start.into(), end.into());
        let error = UnitError::ConsistencyError(code, loc, Some(message), shown.element);
        (DiagnosticSeverity::Warning, error)
    } else {
        let error = EquationError::detailed(code, start, end, message);
        (DiagnosticSeverity::Error, UnitError::DefinitionError(error))
    };
    Diagnostic {
        model: f.model.clone(),
        variable: f.variable.as_deref().map(|v| canonicalize(v).into_owned()),
        owner: None,
        severity,
        error: DiagnosticError::Unit(error),
    }
}

/// Texts of units, read by what a project declares of them.
pub struct UnitReader(RefCell<simlin_compiler::UnitReader>);

impl UnitReader {
    pub fn new(project: &datamodel::Project) -> UnitReader {
        let declared: Vec<_> = project.units.iter().map(super::project::unit).collect();
        let time = project.sim_specs.time_units.as_deref();
        UnitReader(RefCell::new(simlin_compiler::UnitReader::new(
            &declared, time,
        )))
    }

    /// The units of a text; none for one that is blank, or is no units.
    pub fn read(&self, text: &str) -> Option<UnitMap> {
        let unit = self.0.borrow_mut().read(text).ok()??;
        Some(unit.into_iter().collect())
    }

    /// The unit of a name.
    pub fn named(&self, name: &str) -> UnitMap {
        self.0.borrow_mut().named(name).into_iter().collect()
    }

    /// The units of time.
    pub fn time(&self) -> UnitMap {
        self.0.borrow().time().into_iter().collect()
    }
}

/// A part of a conveyor that has an equation of its own.
struct Part {
    /// The variable to tell of it.
    of: String,
    what: &'static str,
    /// Whether its text is what a host shows as that variable's equation.
    is_shown: bool,
}

/// What the name of a variable that holds a part starts with. No name that a
/// person can write does.
const PART: &str = "$part ";

/// Adds a variable for each part of a conveyor, whose units are those that the
/// part has to have (`docs/design/conveyors.md`, section 9.8). What a conveyor
/// samples and is stopped by are conditions, and have none.
///
/// The equation of a leak is a part too, and not the flow's, which the conveyor
/// works out: XMILE has the leak say "the leakage fraction for this conveyor
/// outflow" (section 4.3, `docs/reference/xmile-v1.0.html`), and Stella writes it
/// as the flow's own equation (`docs/design/conveyors.md`, section 3.3).
///
/// A conveyor that does not say what its units are has none to hold them to.
fn add_parts(project: &datamodel::Project, given: &mut Project) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let time = given.time_units.as_deref().map_or("", str::trim);
    let time = if time.is_empty() { "time" } else { time }.to_string();
    for (model, into) in project.models.iter().zip(&mut given.models) {
        for v in &model.variables {
            let datamodel::Variable::Stock(stock) = v else {
                continue;
            };
            let Some(conveyor) = &stock.compat.conveyor else {
                continue;
            };
            let dimensions = match &stock.equation {
                datamodel::Equation::Scalar(_) => Vec::new(),
                datamodel::Equation::ApplyToAll(dims, _)
                | datamodel::Equation::Arrayed(dims, ..) => dims.clone(),
            };
            let part = |equation: &str| Variable {
                name: String::new(),
                kind: Kind::Value,
                dimensions: dimensions.clone(),
                units: None,
                clauses: vec![Clause {
                    at: At::Rest,
                    equation: Some(equation.to_string()),
                    initial: None,
                    table: None,
                }],
            };
            let mut fractions = Vec::new();
            for flow in &stock.outflows {
                let Some(datamodel::Variable::Flow(flow)) = model.get_variable(flow) else {
                    continue;
                };
                let own = into.variables.iter_mut().find(|v| v.name == flow.ident);
                let Some((leak, own)) = flow.compat.leakage.as_ref().zip(own) else {
                    continue;
                };
                let driven = own.clauses.iter().map(|c| Clause {
                    at: c.at.clone(),
                    equation: None,
                    initial: None,
                    table: None,
                });
                let driven = Variable {
                    clauses: driven.collect(),
                    ..own.clone()
                };
                let own = std::mem::replace(own, driven);
                match leak_fraction_source(Some(leak), &flow.equation) {
                    LeakFractionSource::Explicit(text) => {
                        fractions.push((&flow.ident, part(text), false));
                    }
                    LeakFractionSource::FlowEquation(_) => fractions.push((&flow.ident, own, true)),
                    LeakFractionSource::Absent => {}
                }
            }
            let units = stock.units.as_deref().unwrap_or_default().trim();
            if units.is_empty() {
                continue;
            }
            let mut add = |of: &str, what, is_shown, equation, units: String| {
                into.variables.push(Variable {
                    name: format!("{PART}{}", parts.len()),
                    kind: Kind::Value,
                    units: Some(units),
                    ..equation
                });
                let of = of.to_string();
                parts.push(Part { of, what, is_shown });
            };
            let me = &stock.ident;
            let transit = part(&conveyor.transit_time);
            add(me, "transit time", false, transit, time.clone());
            if let Some(capacity) = &conveyor.capacity {
                add(me, "capacity", false, part(capacity), units.to_string());
            }
            if let Some(limit) = &conveyor.inflow_limit {
                let units = format!("({units})/({time})");
                add(me, "inflow limit", false, part(limit), units);
            }
            for (flow, fraction, is_shown) in fractions {
                let (what, units) = if conveyor.exponential_leak {
                    ("leak rate", format!("1/({time})"))
                } else {
                    ("leak fraction", "dmnl".to_string())
                };
                add(flow, what, is_shown, fraction, units);
            }
        }
    }
    parts
}

/// A finding of a variable that holds a part, as one of what it is a part of,
/// with its place if a host shows the text it is in. What the units are that it
/// has to have is not for it to say wrong.
fn of_part(f: Finding, parts: &[Part]) -> Option<Finding> {
    let number = f.variable.as_deref().and_then(|v| v.strip_prefix(PART));
    let Some(part) = number.and_then(|n| parts.get(n.parse::<usize>().ok()?)) else {
        return Some(f);
    };
    let what = part.what;
    let message = f
        .message
        .replace("the equation computes", &format!("its {what} computes"))
        .replace("the variable's specified units are", "it should have");
    let message = if message == f.message {
        format!("in its {what}, {message}")
    } else {
        message
    };
    (f.kind == FindingKind::Units).then(|| Finding {
        variable: Some(part.of.clone()),
        place: f.place.filter(|_| part.is_shown),
        message,
        ..f
    })
}
