// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What there is to say of a project: the one list every host shows.
//!
//! The warnings and everything about units are the bytecode compiler's, and so
//! are the words of an error that both compilers find. But whether an equation
//! is in error is for the compiler that runs the model to say:
//!
//! - An error of the bytecode compiler's is kept if [`simlin_compiler`] finds
//!   fault with the same variable, and dropped if it does not: then it is about
//!   something that only the bytecode compiler lacks.
//! - A fault that only `simlin_compiler` finds is added.
//!
//! A circle is the exception to the first: `simlin_compiler` looks for one when
//! every equation can be read, so while one cannot, the bytecode compiler's
//! word on circles stands.

use std::collections::HashMap;

use simlin_base::common::{CanonicalElementName, EquationError, Error, ErrorCode, ErrorKind};
use simlin_base::{canonicalize, datamodel};
use simlin_compiler::{At, Finding, FindingKind, Project};

use crate::db::{LtmOverlay, SimlinDb, SourceProject, collect_all_diagnostics};
use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};

/// Everything there is to say of `project`, which `db` holds as `source`, for a
/// host that runs its default model.
pub fn diagnostics(
    db: &SimlinDb,
    source: SourceProject,
    project: &datamodel::Project,
    overlay: LtmOverlay,
) -> Vec<Diagnostic> {
    let told = collect_all_diagnostics(db, source, overlay);
    if super::runs_on_bytecode(project, LtmOverlay::Off) {
        return told;
    }
    let main = project.default_model().map_or("main", |m| &m.name);
    let project = super::project::project(project, main);
    let found = simlin_compiler::compile(&project).err().unwrap_or_default();
    merge(told, &project, found)
}

/// What is said, by what the bytecode compiler `told` and what simlin-compiler
/// `found` wrong with `project` when it compiled its main model.
pub fn merge(told: Vec<Diagnostic>, project: &Project, found: Vec<Finding>) -> Vec<Diagnostic> {
    // A model is judged by itself: one that the main model does not use is not
    // compiled with it, and has errors all the same.
    let mut by_model: HashMap<String, Vec<Finding>> = HashMap::new();
    by_model.insert(canonical(&project.main), found.clone());
    let mut faults_of = |model: &str| -> Vec<Finding> {
        let compile = || {
            let alone = Project {
                main: model.to_string(),
                ..project.clone()
            };
            simlin_compiler::compile(&alone).err().unwrap_or_default()
        };
        by_model
            .entry(canonical(model))
            .or_insert_with(compile)
            .clone()
    };
    let mut out: Vec<Diagnostic> = told
        .into_iter()
        .filter(|d| {
            let is_equations = matches!(
                d.category(),
                DiagnosticCategory::Equation
                    | DiagnosticCategory::Model
                    | DiagnosticCategory::Assembly
            );
            if d.severity != DiagnosticSeverity::Error || !is_equations || d.model.is_empty() {
                return true;
            }
            let faults = faults_of(&d.model);
            let circles = faults.iter().any(|f| f.kind == FindingKind::Circle);
            match subject(d) {
                _ if faults.is_empty() => false,
                _ if d.code() == ErrorCode::CircularDependency && !circles => true,
                Some(variable) => faults.iter().any(|f| is_about(f, &d.model, variable)),
                None => true,
            }
        })
        .collect();
    let circle = |d: &Diagnostic| d.code() == ErrorCode::CircularDependency;
    for f in found {
        // One about the project is what its compile says of it.
        let Some(variable) = &f.variable else {
            continue;
        };
        let is_said = |d: &Diagnostic| {
            d.severity == DiagnosticSeverity::Error
                && (subject(d).is_some_and(|v| is_about(&f, &d.model, v))
                    || f.kind == FindingKind::Circle && circle(d))
        };
        if !out.iter().any(is_said) {
            let error = error(project, &f);
            out.push(Diagnostic {
                model: f.model.clone(),
                variable: Some(variable.clone()),
                owner: None,
                severity: DiagnosticSeverity::Error,
                error,
            });
        }
    }
    out
}

fn canonical(name: &str) -> String {
    canonicalize(name).into_owned()
}

/// The variable a person wrote that a diagnostic is about.
fn subject(d: &Diagnostic) -> Option<&str> {
    d.owner.as_deref().or(d.variable.as_deref())
}

fn is_about(finding: &Finding, model: &str, variable: &str) -> bool {
    let named = finding.variable.as_deref().map(canonical);
    named == Some(canonical(variable)) && canonical(&finding.model) == canonical(model)
}

/// A finding as an error of its variable, at its place in the equation if it
/// has one.
fn error(project: &Project, finding: &Finding) -> DiagnosticError {
    let (code, message) = (super::code(finding.kind), finding.message.clone());
    let model = project.models.iter().find(|m| m.name == finding.model);
    let variable = model.and_then(|m| {
        let named = |v: &&simlin_compiler::Variable| Some(&v.name) == finding.variable.as_ref();
        m.variables.iter().find(named)
    });
    let clause = finding
        .place
        .zip(variable)
        .and_then(|(place, v)| v.clauses.get(place.clause));
    let element = clause.and_then(|c| match &c.at {
        At::Element(names) => Some(CanonicalElementName::from_subscript(names).to_string()),
        At::Rest => None,
    });
    let at = |offset: u32| u16::try_from(offset).unwrap_or(u16::MAX);
    match finding.place {
        // The text of an initial equation is not the one a host shows.
        Some(place) if !place.initial => DiagnosticError::Equation(EquationError {
            start: at(place.span.start),
            end: at(place.span.end),
            code,
            details: Some(message),
            element,
            read_past: None,
            mismatched_read: None,
        }),
        Some(_) => DiagnosticError::Model(Error::new(
            ErrorKind::Variable,
            code,
            Some(format!("in its initial equation, {message}")),
        )),
        None => DiagnosticError::Model(Error::new(ErrorKind::Variable, code, Some(message))),
    }
}
