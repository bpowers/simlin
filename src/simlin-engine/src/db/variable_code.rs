// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Whether a variable of one project computes what one of another does, by what
//! the two compile to. Two spellings of an equation the compiler makes one
//! program of (`x` and `x[Dim]` in an equation over `Dim`) are one equation,
//! whatever rule it reads them by; two it does not are two.

use simlin_base::datamodel::Project;

use crate::compiler::symbolic::{CompiledVarFragment, PerVarBytecodes};

use super::{
    LtmOverlay, ModuleInputSet, SimlinDb, SyncResult, SyncedModel, VarFragmentResult,
    compile_implicit_var_fragment, compile_var_fragment, model_implicit_var_info,
    sync_from_datamodel,
};

/// A project's variables, compiled each on its own as they are asked for: one
/// that does not compile says nothing of the others.
pub struct VariableCode {
    db: SimlinDb,
    synced: SyncResult,
}

impl VariableCode {
    pub fn of(project: &Project) -> VariableCode {
        let db = SimlinDb::default();
        let synced = sync_from_datamodel(&db, project);
        VariableCode { db, synced }
    }

    /// Whether the variable `ident` (canonical) of the model `model` compiles to
    /// the code that it does in `other`'s model `others`, with every helper its
    /// equation asks for (the arguments of a `SMTH1`, what a `PREVIOUS` lags),
    /// whose code the variable's own does not show. False where either does not
    /// compile.
    pub fn is_the_same(
        &self,
        model: &str,
        other: &VariableCode,
        others: &str,
        ident: &str,
    ) -> bool {
        match (self.code(model, ident), other.code(others, ident)) {
            (Some(own), Some(theirs)) => own == theirs,
            _ => false,
        }
    }

    /// The programs of `ident` and its helpers', these by name; None where any of
    /// it does not compile.
    fn code(&self, model: &str, ident: &str) -> Option<Vec<(String, Programs<'_>)>> {
        let (db, project) = (&self.db, self.synced.project);
        let SyncedModel {
            source, variables, ..
        } = self.synced.models.get(model)?;
        let var = variables.get(ident)?.source;
        let inputs = ModuleInputSet::empty(db);
        let own = compile_var_fragment(db, var, *source, project, inputs, LtmOverlay::Off);
        let mut code = vec![(String::new(), programs(own.as_ref()?))];
        let mut helpers: Vec<&String> = model_implicit_var_info(db, *source, project)
            .iter()
            .filter(|(_, helper)| helper.parent_source_var == var)
            .map(|(name, _)| name)
            .collect();
        helpers.sort_unstable();
        for name in helpers {
            let helper = compile_implicit_var_fragment(
                db,
                *source,
                project,
                name.clone(),
                inputs,
                LtmOverlay::Off,
            );
            code.push((name.clone(), programs(helper.as_ref()?)));
        }
        Some(code)
    }
}

/// What a variable runs to start, at each step, and to move its stock.
type Programs<'a> = [&'a Option<PerVarBytecodes>; 3];

/// The programs of `result`, without the variable's name, which a fragment
/// spells as its project does.
fn programs(result: &VarFragmentResult) -> Programs<'_> {
    let CompiledVarFragment {
        ident: _,
        initial_bytecodes,
        flow_bytecodes,
        stock_bytecodes,
    } = &result.fragment;
    [initial_bytecodes, flow_bytecodes, stock_bytecodes]
}

#[cfg(test)]
#[path = "variable_code_tests.rs"]
mod variable_code_tests;
