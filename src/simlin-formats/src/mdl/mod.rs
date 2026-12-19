// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Vensim MDL file parser.
//!
//! This module provides a pure Rust implementation for parsing Vensim MDL files
//! directly into `simlin_base::datamodel::Project` structures.
//!
//! See `CLAUDE.md` in this directory for implementation context and goals.

pub mod ast;
mod builtins;
mod convert;
mod implied_subscripts;
#[cfg(test)]
mod import_determinism_tests;
#[cfg(test)]
mod import_loss_tests;
mod lexer;
mod normalizer;
mod parser;
#[cfg(test)]
mod part_number_tests;
#[cfg(test)]
mod pulse_tests;
mod reader;
#[cfg(test)]
mod refused_save_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod save_compare;
#[cfg(test)]
mod save_roundtrip_tests;
mod settings;
#[cfg(any(test, feature = "test-support"))]
pub mod subscript_rule;
pub mod view;
pub mod writer;
mod xmile_compat;

// Public re-exports. Everything else in this module is reached through its
// own submodule path (`crate::mdl::reader::...`), so only the names with an
// out-of-module consumer are re-exported here.
#[cfg(any(test, feature = "test-support"))]
pub use builtins::BUILTINS;
pub use writer::{ExportWarning, sketch_segments};

use crate::import_losses::ImportWarning;
use simlin_base::common::{Error, ErrorCode, ErrorKind, Result};
use simlin_base::datamodel::{Project, Variable};

use convert::{ConvertError, convert_mdl_reporting, convert_mdl_with_data};
use writer::MdlWriter;

/// Convert a Project to Vensim MDL text.
///
/// Thin wrapper over [`project_to_mdl_with_warnings`] that discards the
/// lossiness warnings for the many callers that only need the text. Callers
/// that want to surface degraded exports to the user should use the
/// warnings-returning entry point instead.
pub fn project_to_mdl(project: &Project) -> Result<String> {
    project_to_mdl_with_warnings(project).map(|(text, _warnings)| text)
}

/// Convert a Project to Vensim MDL text, returning any [`ExportWarning`]s for
/// constructs the MDL surface could not represent losslessly (#856).
///
/// # Lossiness contract
///
/// - **Hard errors** (`Err`): structural impossibilities -- a project with more
///   than one non-macro model, an ordinary (non-macro) `Module` variable, or a
///   macro-invocation cluster whose wiring was edited into an unreconstructable
///   state. These would produce corrupt or meaningless `.mdl` and so fail
///   loudly rather than warn. So does a project whose text would not open
///   again, naming the equation the reader cannot read.
/// - **Warnings** (non-empty `Vec<ExportWarning>`): the export succeeded but a
///   construct was degraded to the closest representable form. The arms are
///   the `ExportWarning::new` sites in `writer.rs`; by construct:
///   - equations: one that could not be parsed (written as raw text, builtin
///     renames not applied), one using the transpose operator, one calling a
///     function Vensim does not have (ROUND, INT, MOD, ...) -- each written
///     through as-is with a warning that Vensim will not read it as meant --
///     and a floored modulus written as Vensim's truncating MODULO because the
///     model names a variable MOD;
///   - stocks/flows: a dropped `compat.non_negative` flag (changes Vensim sim
///     semantics); a conveyor or queue stock, a conveyor leakage flow, a
///     conveyor inflow placement (spreadflow), a queue overflow outflow (no
///     Vensim construct -- emitted as plain stock/flow);
///   - graphical functions: Discrete interpolation (emitted continuous); an
///     Extrapolate table on an inline `WITH LOOKUP`, one with no `LOOKUP` call
///     site to rewrite as `TABXL`, or one on a per-element arrayed GF (each
///     emitted clamped);
///   - arrays: a one-to-many dimension element mapping no declared dimension
///     names (emitted as a plain name mapping); a variable that defines only
///     some elements of its dimensions (read back over the dimensions of
///     exactly the elements it defines); an `:EXCEPT:` default that could not
///     be written (its dimensions' elements unknown, external data, an
///     equation that does not parse, or one that defines every element); an
///     equation that computes a subscript (`x[Age - 1]`), which Vensim does
///     not allow (written once per element, and read back so);
///   - groups: a multi-word group name (the reader truncates the banner at the
///     first whitespace) and a group's documentation (dropped on re-import);
///   - `loop_metadata`: every entry (named loop, described unnamed loop,
///     hidden-loop marker, unnamed LTM pin) -- MDL has no construct for any of
///     it (`warn_dropped_loop_metadata`).
///
///   Each names the affected variable, dimension, group, or loop.
/// - **Silently lossless**: everything else, including a *standalone*
///   Extrapolate lookup table (its call sites are rewritten to `TABXL`, so the
///   kind round-trips) and an EXCEPT default that IS reconstructed (its covered
///   elements are materialized explicitly).
///
/// Warnings are a side channel: they never change the emitted text, so they do
/// not affect the corpus round-trip ratchets.
pub fn project_to_mdl_with_warnings(project: &Project) -> Result<(String, Vec<ExportWarning>)> {
    // MDL has no general multi-model representation, but a macro-marked model
    // is emitted as a `:MACRO:` block (not a separate model), so only the
    // *non-macro* models are subject to the single-model rule. An ordinary
    // multi-model XMILE project is still rejected; a macro-bearing project
    // (one main model plus one or more macro-marked models) is accepted.
    if project
        .models
        .iter()
        .filter(|m| m.macro_spec.is_none())
        .count()
        != 1
    {
        return Err(Error::new(
            ErrorKind::Import,
            ErrorCode::Generic,
            Some("MDL format supports only a single model".to_owned()),
        ));
    }

    let model = main_model(project).expect(MAIN_MODEL_EXPECT);
    for var in &model.variables {
        if let Variable::Module(m) = var {
            // A macro-module instance (Phase 4's materialized multi-output
            // cluster) is reconstructed into the `:` call syntax by the
            // writer, so it passes this coarse gate. This is only a
            // pre-filter on `model_name`: it cannot see whether the
            // cluster's binding auxes / argument wiring are intact (a
            // post-import MCP patch can break them), so the writer itself
            // re-validates and hard-errors on an unreconstructable cluster
            // rather than silently dropping the invocation. An ordinary
            // submodule instance is rejected here outright (a general MDL
            // module-export overhaul is out of scope).
            let is_macro_module = project
                .models
                .iter()
                .any(|candidate| candidate.macro_spec.is_some() && candidate.name == m.model_name);
            if !is_macro_module {
                return Err(Error::new(
                    ErrorKind::Import,
                    ErrorCode::Generic,
                    Some("MDL format does not support Module variables".to_owned()),
                ));
            }
        }
    }

    let writer = MdlWriter::new();
    let written = writer.write_project(&crate::written_names::named_as_in_equations(project))?;
    refuse_what_does_not_open(&written.0)?;
    Ok(written)
}

/// Refuses a save that would not open again, naming the equation that stops it.
/// A host writes the text over the person's file, so what the reader makes of it
/// is asked here, before any host has it. The external data a file refers to is
/// the host's to find, and is no fault of the text.
fn refuse_what_does_not_open(text: &str) -> Result<()> {
    let why = match convert_mdl_with_data(text, None) {
        Ok(_) | Err(ConvertError::Import(_)) => return Ok(()),
        Err(why) => why,
    };
    let equation = unread_equation(text).map_or_else(
        || "it".to_owned(),
        |equation| format!("the equation '{equation}'"),
    );
    Err(Error::new(
        ErrorKind::Import,
        ErrorCode::Generic,
        Some(format!(
            "the model is not saved: Vensim's format has no form for {equation}, and the file \
             would not open again ({why})"
        )),
    ))
}

/// The first equation of `text` the reader cannot read, with its units if it
/// has any, on one line.
fn unread_equation(text: &str) -> Option<String> {
    let mut reader = reader::EquationReader::new(text);
    loop {
        let from = reader.remaining();
        if reader.next_item()?.is_err() {
            let from = from.strip_prefix("{UTF-8}").unwrap_or(from);
            let equation = from.split('|').next()?.splitn(3, '~').take(2);
            let one_line = |part: &str| {
                let words = part.split_whitespace().filter(|word| *word != "\\");
                words.collect::<Vec<_>>().join(" ")
            };
            let parts: Vec<String> = equation.map(one_line).filter(|p| !p.is_empty()).collect();
            return Some(parts.join(" ~ "));
        }
    }
}

/// The single non-macro ("main") model of a macro-bearing project, or
/// `None` if there is no non-macro model.
///
/// **Invariant:** every caller must run *after* [`project_to_mdl`]'s reject
/// gate, which rejects any project whose non-macro model count is not
/// exactly 1 (the empty-project `0 != 1` case included). Post-gate the
/// `.find(...)` always matches, so callers `.expect(...)` the result -- a
/// loud, non-indexing assertion of that invariant rather than a panicking
/// index. This is the shared lookup so the gate, `write_project`, and
/// `write_equations_section` all agree on which model is the body.
pub(crate) fn main_model(project: &Project) -> Option<&simlin_base::datamodel::Model> {
    project.models.iter().find(|m| m.macro_spec.is_none())
}

/// `.expect` message for [`main_model`]'s post-reject-gate invariant.
pub(crate) const MAIN_MODEL_EXPECT: &str = "main_model: callers must run after the project_to_mdl reject gate, \
     which guarantees exactly one non-macro model";

/// Parse a Vensim MDL file into a Project.
///
/// This is the main entry point for MDL parsing. It takes the MDL source as a
/// string and converts it to the internal datamodel representation.
/// [`parse_mdl`] with each variable the reader writes out once per element
/// left so: what the compaction pass is compared against.
#[cfg(test)]
pub(crate) fn parse_mdl_per_element(source: &str) -> Result<Project> {
    convert::convert_mdl_per_element(source).map_err(|e| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::Generic,
            Some(format!("Failed to parse MDL: {}", e)),
        )
    })
}

pub fn parse_mdl(source: &str) -> Result<Project> {
    parse_mdl_with_data(source, None)
}

/// Parse a Vensim MDL file into a Project, also returning what the file holds
/// that the project does not keep, so a caller can say what an MDL save of the
/// project would lose. From each sketch view: its comments, graphs, sliders
/// and other input/output objects, its images, the drawings of variables the
/// diagram does not place (Time, the control variables), and the arrows drawn
/// to any of those. From the file: its custom graphs, custom tables and
/// reports. The project is the one [`parse_mdl`] returns.
pub fn parse_mdl_with_warnings(source: &str) -> Result<(Project, Vec<ImportWarning>)> {
    parse_mdl_with_data_and_warnings(source, None)
}

/// [`parse_mdl_with_warnings`] with an optional DataProvider for resolving
/// GET DIRECT external data references: the report of a file that
/// [`parse_mdl_with_data`] reads. The report is made as the file is
/// converted, and the conversion fails on a data reference it cannot
/// resolve, so a file with such references is reported on only with its data.
pub fn parse_mdl_with_data_and_warnings(
    source: &str,
    data_provider: Option<&dyn crate::data_provider::DataProvider>,
) -> Result<(Project, Vec<ImportWarning>)> {
    convert_mdl_reporting(source, data_provider).map_err(|e| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::Generic,
            Some(format!("Failed to parse MDL: {}", e)),
        )
    })
}

/// Parse a Vensim MDL file into a Project with an optional DataProvider
/// for resolving GET DIRECT external data references.
pub fn parse_mdl_with_data(
    source: &str,
    data_provider: Option<&dyn crate::data_provider::DataProvider>,
) -> Result<Project> {
    convert_mdl_with_data(source, data_provider).map_err(|e| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::Generic,
            Some(format!("Failed to parse MDL: {}", e)),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_mdl_simple() {
        let mdl = "x = 5
~ Units
~ A constant |
\\\\\\---///
";
        let result = parse_mdl(mdl);
        assert!(result.is_ok(), "parse_mdl should succeed: {:?}", result);
        let project = result.unwrap();
        assert_eq!(project.models.len(), 1);
    }

    #[test]
    fn test_parse_mdl_stock() {
        let mdl = "Stock = INTEG(inflow - outflow, 100)
~ Units
~ A stock |
inflow = 10
~ Units/Time
~ Inflow rate |
outflow = 5
~ Units/Time
~ Outflow rate |
\\\\\\---///
";
        let result = parse_mdl(mdl);
        assert!(result.is_ok(), "parse_mdl should succeed: {:?}", result);
        let project = result.unwrap();
        assert_eq!(project.models.len(), 1);
        assert!(!project.models[0].variables.is_empty());

        // Verify stock has inflows/outflows
        use simlin_base::datamodel::Variable;
        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| matches!(v, Variable::Stock(_)));
        assert!(stock.is_some(), "Should have a stock variable");
        if let Some(Variable::Stock(s)) = stock {
            assert_eq!(s.inflows, vec!["inflow"]);
            assert_eq!(s.outflows, vec!["outflow"]);
        }
    }

    /// Vensim accepts a space-separated stacked unary minus (`x = - -3`), and
    /// the importer's `xmile_compat` formatter renders a nested negation
    /// unparenthesized -- so the stored datamodel equation is `--3`. The
    /// engine's own equation parser must accept what its importer produces,
    /// otherwise the variable never compiles AND the MDL writer's
    /// unparseable-equation fallback leaks raw XMILE back into the `.mdl`
    /// (#912). Confirms the whole chain: import -> re-parse -> compile ->
    /// simulate to 3.
    #[test]
    fn stacked_unary_minus_imports_reparses_compiles_and_simulates() {
        use simlin_base::datamodel::{Equation, Variable};
        use simlin_base::lexer::LexerType;
        use simlin_engine::Vm;
        use simlin_engine::db::{compile_project_incremental, sync_from_datamodel_incremental};

        let mdl = "x = - -3
~ Dmnl
~ A stacked unary minus |
\\\\\\---///
";
        let project = parse_mdl(mdl).expect("MDL with `- -3` must import");
        let x = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "x")
            .expect("x should be imported");
        let Variable::Aux(aux) = x else {
            panic!("x should be an aux, got {x:?}")
        };
        let Equation::Scalar(eqn) = &aux.equation else {
            panic!("x should have a scalar equation")
        };
        assert_eq!(eqn, "--3", "the importer stores the collapsed form");

        // The invariant every stored datamodel equation must satisfy.
        assert!(
            matches!(
                simlin_base::ast::Expr0::new(eqn, LexerType::Equation),
                Ok(Some(_))
            ),
            "the importer's own output must re-parse: {eqn:?}"
        );

        let mut db = simlin_engine::db::SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut db, &project, None);
        let model_name = project.models[0].name.clone();
        let compiled = compile_project_incremental(
            &db,
            sync.project,
            &model_name,
            simlin_engine::db::LtmOverlay::Off,
        )
        .expect("the imported project must compile");
        let mut vm = Vm::new(compiled).expect("VM creation");
        vm.run_to_end().expect("VM run");
        let series = simlin_engine::test_common::collect_results(&vm.into_results());
        let x_series = series.get("x").expect("x should have a saved series");
        assert!(
            x_series.iter().all(|v| (*v - 3.0).abs() < 1e-12),
            "`- -3` must evaluate to 3, got {:?}",
            &x_series[..x_series.len().min(4)]
        );
    }

    /// `mdl::xmile_compat` re-emits an MDL AST *without* parentheses and leans on
    /// the XMILE grammar to re-establish Vensim's grouping (see the long note on
    /// `format_binary_ctx` and GH #914). That laundering is only sound where the
    /// two grammars agree.
    ///
    /// `:AND:` binds tighter than `:OR:` in Vensim and in `mdl::parser`, so
    /// `1 :OR: 0 :AND: 0` is `Or(1, And(0, 0))` = 1. When the XMILE parser gave
    /// `and`/`or` a single shared left-associative level, the flat re-emission
    /// `1 or 0 and 0` re-parsed as `And(Or(1, 0), 0)` = 0 -- the laundering
    /// silently DESTROYED a correct MDL AST. Pins the whole chain end to end.
    #[test]
    fn logical_precedence_survives_the_mdl_to_xmile_laundering() {
        use simlin_engine::Vm;
        use simlin_engine::db::{compile_project_incremental, sync_from_datamodel_incremental};

        let mdl = "x = 1 :OR: 0 :AND: 0
~ Dmnl
~ |
y = 1 :OR: 1 :AND: 0
~ Dmnl
~ |
z = 0 :OR: 1 :AND: 0
~ Dmnl
~ |
\\\\\\---///
";
        let project = parse_mdl(mdl).expect("MDL with :OR:/:AND: must import");

        let mut db = simlin_engine::db::SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut db, &project, None);
        let model_name = project.models[0].name.clone();
        let compiled = compile_project_incremental(
            &db,
            sync.project,
            &model_name,
            simlin_engine::db::LtmOverlay::Off,
        )
        .expect("the imported project must compile");
        let mut vm = Vm::new(compiled).expect("VM creation");
        vm.run_to_end().expect("VM run");
        let series = simlin_engine::test_common::collect_results(&vm.into_results());

        // Vensim's answers. `x`/`y` discriminate (a shared left-associative level
        // yields 0 for both); `z` guards against a grammar that just always says 1.
        for (name, want) in [("x", 1.0), ("y", 1.0), ("z", 0.0)] {
            let got = series.get(name).expect("saved series");
            assert!(
                got.iter().all(|v| (*v - want).abs() < 1e-12),
                "{name} must be {want}, got {:?}",
                &got[..got.len().min(4)]
            );
        }
    }
}
