// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is wrong with a project's units.

use simlin_base::datamodel;

use crate::db::{LtmOverlay, SimlinDb, collect_all_diagnostics, sync_from_datamodel_incremental};
use crate::diagnostic::{Diagnostic, DiagnosticCategory};
use crate::units::Context;

/// Everything there is to say of the units of a project: its definitions of
/// units, the units its variables declare, and what the equations of each of
/// its models come to.
pub fn check(project: &datamodel::Project) -> Vec<Diagnostic> {
    let mut db = SimlinDb::default();
    let source = sync_from_datamodel_incremental(&mut db, project, None).project;
    let mut all = collect_all_diagnostics(&db, source, LtmOverlay::Off);
    all.retain(|d| is_of_units(d.category()));
    all
}

/// Whether a diagnostic is about units.
pub fn is_of_units(category: DiagnosticCategory) -> bool {
    use DiagnosticCategory::*;
    match category {
        UnitDefinition | UnitConsistency | UnitInference => true,
        Equation | Model | Assembly => false,
    }
}

/// The units that a project defines, with those every project has.
pub fn context(project: &datamodel::Project) -> Context {
    Context::new_with_builtins(&project.units, &project.sim_specs).0
}
