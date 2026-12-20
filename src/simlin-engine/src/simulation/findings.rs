// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What there is to say of a project: the one list every host shows.
//!
//! What [`simlin_compiler`] finds is said of the variable it finds it in. The
//! rest is here: what is of the project as a document and not of what a model
//! means, and what is wrong with its units ([`units`]).

use simlin_base::common::{
    CanonicalElementName, EquationError, Error, ErrorCode, ErrorKind, MismatchedRead, ReadPast,
};
use simlin_base::datamodel;
use simlin_base::results::save_step_is_on_the_step_grid;
use simlin_compiler::{At, Clause, Finding, FindingKind, Misread, Project};

use crate::diagnostic::{Diagnostic, DiagnosticError, DiagnosticSeverity};

/// What is said of `project` for what simlin-compiler `found` in it, which
/// read it as `given`.
pub fn of_findings(
    project: &datamodel::Project,
    given: &Project,
    found: &[Finding],
) -> Vec<Diagnostic> {
    found
        .iter()
        .filter(|f| !(f.kind == FindingKind::Unwritten && is_input(project, f)))
        .map(|f| of_finding(given, f))
        .collect()
}

/// Whether a finding is about a variable that a module is to give its value:
/// what its own equation is, nobody forgot to write.
fn is_input(project: &datamodel::Project, f: &Finding) -> bool {
    let model = project.get_model(&f.model);
    let variable = f.variable.as_ref().zip(model);
    f.model.starts_with(datamodel::STDLIB_PREFIX)
        || variable
            .and_then(|(name, model)| model.get_variable(name))
            .is_some_and(|v| v.can_be_module_input())
}

fn of_finding(given: &Project, f: &Finding) -> Diagnostic {
    Diagnostic {
        model: f.model.clone(),
        variable: f
            .variable
            .as_deref()
            .map(|v| simlin_base::canonicalize(v).into_owned()),
        owner: None,
        severity: if f.kind.is_warning() {
            DiagnosticSeverity::Warning
        } else {
            DiagnosticSeverity::Error
        },
        error: error(given, f),
    }
}

/// The clause of a variable whose text a finding is in, if it is in one.
fn clause<'a>(given: &'a Project, f: &Finding) -> Option<&'a Clause> {
    let model = given.models.iter().find(|m| m.name == f.model)?;
    let named = |v: &&simlin_compiler::Variable| Some(&v.name) == f.variable.as_ref();
    let variable = model.variables.iter().find(named)?;
    variable.clauses.get(f.place?.clause)
}

/// A finding about a variable as a host shows it.
pub(super) struct Shown {
    pub message: String,
    /// Its place in the text that a host shows, 0 to 0 if it is not there.
    pub start: u16,
    pub end: u16,
    /// The element it is about, or whose own text it is in.
    pub element: Option<String>,
}

/// What is shown of a finding in `given`.
pub(super) fn shown(given: &Project, f: &Finding) -> Shown {
    let own = clause(given, f).and_then(|c| match &c.at {
        At::Element(names) => Some(CanonicalElementName::from_subscript(names).to_string()),
        At::Rest => None,
    });
    // The text of an initial equation is not the one a host shows.
    let is_initial = f.place.is_some_and(|p| p.initial);
    let place = f.place.filter(|_| !is_initial);
    let span = place.map(|p| p.span).unwrap_or_default();
    let at = |offset: u32| u16::try_from(offset).unwrap_or(u16::MAX);
    Shown {
        message: if is_initial {
            format!("in its initial equation, {}", f.message)
        } else {
            f.message.clone()
        },
        start: at(span.start),
        end: at(span.end),
        element: f.element.clone().or(own),
    }
}

/// A finding as an error of its variable, at its place in the equation if it
/// has one.
fn error(given: &Project, f: &Finding) -> DiagnosticError {
    let code = super::code(f.kind);
    if f.variable.is_none() {
        let message = f.message.clone();
        return DiagnosticError::Model(Error::new(ErrorKind::Model, code, Some(message)));
    }
    let shown = shown(given, f);
    let (mut read_past, mut mismatched_read) = (None, None);
    match f.misread.clone() {
        None => {}
        Some(Misread::PastEnd {
            dimension,
            before_first,
        }) => {
            read_past = Some(ReadPast {
                dimension,
                before_first,
            });
        }
        Some(Misread::Unpaired {
            variable,
            dimensions: unpaired,
        }) => mismatched_read = Some(Box::new(MismatchedRead { variable, unpaired })),
    }
    DiagnosticError::Equation(EquationError {
        start: shown.start,
        end: shown.end,
        code,
        details: Some(shown.message),
        element: shown.element,
        read_past,
        mismatched_read,
    })
}

/// What there is to say of when a project runs, and of when each of its models
/// does that has specs of its own.
pub fn of_specs(project: &datamodel::Project) -> Vec<Diagnostic> {
    let own = project
        .models
        .iter()
        .filter_map(|m| Some((m.name.as_str(), m.sim_specs.as_ref()?)));
    let all = std::iter::once(("", &project.sim_specs)).chain(own);
    let said = all.filter_map(|(model, specs)| {
        Some(Diagnostic {
            model: model.to_string(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: save_step_between_steps(specs)?,
        })
    });
    said.collect()
}

/// That a save step is not a whole number of time steps, and what the saved rows
/// are then (`results::Specs` has the rule). Of a time step that no run can be
/// made with, the run says so.
fn save_step_between_steps(specs: &datamodel::SimSpecs) -> Option<DiagnosticError> {
    let value = |dt: &datamodel::Dt| match dt {
        datamodel::Dt::Dt(v) => *v,
        datamodel::Dt::Reciprocal(v) => 1.0 / *v,
    };
    let (dt, save) = (value(&specs.dt), value(specs.save_step.as_ref()?));
    let can_run = dt > 0.0 && dt.is_finite() && save.is_finite();
    if !can_run || save_step_is_on_the_step_grid(dt, save) {
        return None;
    }
    let rows = if save < dt {
        "every step is saved"
    } else {
        "each saved row is the first step at or after its save time, up to one time step late"
    };
    let message =
        format!("the save step {save} is not a whole number of time steps of {dt}: {rows}");
    let code = ErrorCode::SaveStepOffTheStepGrid;
    Some(DiagnosticError::Model(Error::new(
        ErrorKind::Model,
        code,
        Some(message),
    )))
}
