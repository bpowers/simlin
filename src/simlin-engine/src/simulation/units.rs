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
use simlin_compiler::{Finding, FindingKind, Project};

use super::findings;
use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};

/// Everything there is to say of the units of a project: its definitions of
/// units, the units its variables declare, and what the equations of each of
/// its models come to. For a host that does not
/// want it compiled: a [`super::Compilation`] has the same among its diagnostics.
pub fn check(project: &datamodel::Project) -> Vec<Diagnostic> {
    let main = project.default_model_name();
    let given = super::project::project(project, main);
    let found = simlin_compiler::check_units(&given).into_iter();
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
