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
//! - A fault that only `simlin_compiler` finds is added, and so is a warning:
//!   the bytecode compiler gives none of a variable that it refuses.
//! - What is wrong with a table that nothing uses stops no model, and is an
//!   error all the same.
//!
//! The first is so of what `simlin_compiler` looked for. It looks for a circle
//! when every equation can be read, and at a variable when nothing is wrong with
//! the project itself, as two dimensions of one name are: until then the
//! bytecode compiler's word stands.

use std::cell::LazyCell;
use std::collections::HashMap;

use simlin_base::common::{CanonicalElementName, EquationError, Error, ErrorCode, ErrorKind};
use simlin_base::{canonicalize, datamodel};
use simlin_compiler::{At, Finding, FindingKind, Project};

use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};

/// What simlin-compiler says of a model: why it refuses it, or what there is to
/// say of it as it is.
#[derive(Clone, Default)]
pub struct Found {
    pub faults: Vec<Finding>,
    pub warnings: Vec<Finding>,
}

/// What is said of `project`, by what the bytecode compiler `told` and what
/// simlin-compiler `found` when it compiled the model `main`.
pub fn merge(
    told: Vec<Diagnostic>,
    project: &datamodel::Project,
    main: &str,
    found: &Found,
) -> Vec<Diagnostic> {
    // As simlin-compiler reads it, for the errors there are to judge or to place.
    let given = LazyCell::new(|| super::project::project(project, main));
    // A model is judged by itself: one that the main model does not use is not
    // compiled with it, and has errors all the same.
    let mut by_model: HashMap<String, Found> = HashMap::new();
    by_model.insert(
        datamodel::canonical_model_name(main).into_owned(),
        found.clone(),
    );
    let mut found_in = |model: &str| -> Found {
        let compile = || {
            let alone = Project {
                main: model.to_string(),
                ..given.clone()
            };
            match simlin_compiler::compile(&alone) {
                Ok(compiled) => Found {
                    warnings: compiled.warnings().to_vec(),
                    ..Found::default()
                },
                Err(faults) => Found {
                    faults,
                    ..Found::default()
                },
            }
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
            let Found { faults, warnings } = found_in(&d.model);
            let circles = faults.iter().any(|f| f.kind == FindingKind::Circle);
            let is_table = |variable: &str| {
                let is_it =
                    |f: &Finding| f.kind == FindingKind::Table && is_about(f, &d.model, variable);
                warnings.iter().any(is_it)
            };
            let looked_at_all = faults.iter().all(|f| f.variable.is_some());
            match subject(d) {
                _ if !looked_at_all => true,
                Some(variable) if is_table(variable) => true,
                _ if faults.is_empty() => false,
                _ if d.code() == ErrorCode::CircularDependency && !circles => true,
                Some(variable) => faults.iter().any(|f| is_about(f, &d.model, variable)),
                None => true,
            }
        })
        .collect();
    let circle = |d: &Diagnostic| d.code() == ErrorCode::CircularDependency;
    for f in &found.faults {
        let is_said = |d: &Diagnostic| {
            d.severity == DiagnosticSeverity::Error
                && match subject(d) {
                    _ if f.kind == FindingKind::Circle && circle(d) => true,
                    Some(v) => is_about(f, &d.model, v),
                    // One about the project, or a model of it.
                    None => f.variable.is_none() && d.code() == super::code(f.kind),
                }
        };
        if !out.iter().any(is_said) {
            out.push(Diagnostic {
                model: f.model.clone(),
                variable: f.variable.clone(),
                owner: None,
                severity: DiagnosticSeverity::Error,
                error: error(&given, f),
            });
        }
    }
    for f in &found.warnings {
        // The bytecode compiler has one for each element, and those about how
        // modules are connected are its model's.
        let is_said = |d: &Diagnostic| {
            let model = canonical(&d.model) == canonical(&f.model);
            let about = subject(d).is_none_or(|v| is_about(f, &d.model, v));
            d.code() == super::code(f.kind) && model && about
        };
        if !out.iter().any(is_said) {
            out.push(Diagnostic {
                model: f.model.clone(),
                variable: f.variable.clone(),
                owner: None,
                severity: DiagnosticSeverity::Warning,
                error: error(&given, f),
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
