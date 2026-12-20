// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! `FormattedError`: the one presentation of a `Diagnostic`, shared by the
//! terminal (the CLI), libsimlin and the MCP servers.

use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};
use simlin_base::common::{Error, ErrorCode};
use simlin_base::datamodel::{Equation, Project as DatamodelProject, Variable};

/// Categorisation of the formatted error used for presentation purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormattedErrorKind {
    Project,
    Model,
    Variable,
    Units,
    Simulation,
}

/// The severity word the terminal-formatted summary line opens with, and the
/// word every other consumer should present the diagnostic under.
///
/// `message` embeds this word mid-string (it sits after the "units" category noun),
/// so it cannot be prepended at print time; deriving it here
/// from the diagnostic's own severity is what keeps an advisory from reading
/// as a hard failure (GH #919).
fn severity_word(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warning",
    }
}

/// A formatted error containing a human readable message and associated metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedError {
    pub code: ErrorCode,
    pub message: Option<String>,
    pub model_name: Option<String>,
    /// The variable that the diagnostic is filed under.
    pub variable_name: Option<String>,
    pub start_offset: u16,
    pub end_offset: u16,
    pub kind: FormattedErrorKind,
    /// The severity of the diagnostic this was formatted from. `message` is
    /// already worded to match, so a consumer that renders `message` verbatim
    /// needs this only to route (filter, choose a stream, colour); a consumer
    /// that builds its own text should word it from here.
    pub severity: DiagnosticSeverity,
    /// The surface the diagnostic was raised on, which is how the FFI tells
    /// the unit kinds apart. `None` for a simulation-build failure,
    /// which has no `Diagnostic` behind it.
    pub category: Option<DiagnosticCategory>,
    /// The bare human-readable reason, without the source snippet or the
    /// model/variable summary line that `message` carries (e.g. "the equation
    /// computes to units 'people', but the variable's specified units are
    /// 'person'"). `message` is formatted for terminal output; GUI consumers
    /// that already show the variable in context render this instead.
    ///
    /// Always `Some` on what this module formats: the reason the raising site
    /// wrote (`Diagnostic::reason`), else the code's
    /// [`ErrorCode::description`] -- a parse error's, whose own reason is the
    /// snippet. It never repeats the code's name, which `message` carries for
    /// terminals and language-model clients.
    pub details: Option<String>,
    /// The element of an arrayed variable the error is about, as its
    /// canonical key (`Diagnostic::element`); `None` for an error of the
    /// variable as a whole. When the element has an equation of its own,
    /// `start_offset..end_offset` index that equation, and `message`'s
    /// snippet shows it.
    pub element: Option<String>,
    /// For a read that runs off a dimension, the dimension and which end
    /// (`Diagnostic::read_past`); `None` otherwise.
    pub read_past: Option<simlin_base::common::ReadPast>,
    /// For a reference whose dimensions disagree with its reader's, the
    /// variable read and the dimensions that disagree
    /// (`Diagnostic::mismatched_read`); `None` otherwise.
    pub mismatched_read: Option<simlin_base::common::MismatchedRead>,
}

/// Collection of formatted errors plus bookkeeping flags that mirror previous CLI output
/// decisions.
///
/// The two flags count **`Error`-severity diagnostics only**: they gate
/// the CLI's suppression of a redundant simulation error (their sole
/// consumer), and an advisory `Warning` must never flip them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormattedErrors {
    pub errors: Vec<FormattedError>,
    pub has_model_errors: bool,
    pub has_variable_errors: bool,
}

impl FormattedErrors {
    /// Append `error`, raising `has_model_errors` / `has_variable_errors` only
    /// when it is `Error`-severity.
    ///
    /// The sole place the flags are set. Callers that build a `FormattedErrors`
    /// from something other than `collect_formatted_errors` (the CLI's
    /// snippet-free diagnostic pass) go through here rather than re-deriving
    /// the rule, so the two cannot disagree about whether a warning counts.
    pub fn push(&mut self, error: FormattedError) {
        if error.severity == DiagnosticSeverity::Error {
            match error.kind {
                FormattedErrorKind::Variable => self.has_variable_errors = true,
                FormattedErrorKind::Model => self.has_model_errors = true,
                _ => {}
            }
        }
        self.errors.push(error);
    }
}

/// Format why a model does not run.
///
/// That is always fatal, so this is unconditionally
/// `Error`-severity (there is no `Diagnostic` to read a severity from).
pub fn format_simulation_error(model_name: &str, error: &Error) -> FormattedError {
    // One that stopped was compiled, and ran for a while.
    let doing = if error.code == ErrorCode::RunStopped {
        "running"
    } else {
        "compiling"
    };
    let message = format!(
        "error {doing} model '{model_name}': {}",
        code_and_reason(error.code, error.details.as_deref())
    );
    FormattedError {
        code: error.code,
        message: Some(message),
        model_name: Some(model_name.to_string()),
        variable_name: None,
        start_offset: 0,
        end_offset: 0,
        kind: FormattedErrorKind::Simulation,
        severity: DiagnosticSeverity::Error,
        category: None,
        details: Some(error.reason().to_owned()),
        element: error.element().map(str::to_owned),
        read_past: None,
        mismatched_read: None,
    }
}

/// The trailing `": {code}"` / `": {code} -- {reason}"` of a summary line.
///
/// One helper, so the equation and unit arms cannot drift on how a reason is
/// joined to its code -- the joiner is the ` -- ` every summary in this module
/// uses.
pub fn code_and_reason(code: ErrorCode, details: Option<&str>) -> String {
    match details {
        Some(details) => format!("{code} -- {details}"),
        None => code.to_string(),
    }
}

/// Convert a diagnostic into a `FormattedError`.
///
/// No datamodel variable is available, so snippets are omitted;
/// [`format_diagnostic_with_datamodel`] renders them. The summary line's
/// severity word and `FormattedError::severity` are the diagnostic's own
/// (`severity_word`), so an advisory never reads as a compilation failure.
pub fn format_diagnostic(diag: &Diagnostic) -> FormattedError {
    format_diagnostic_inner(diag, None)
}

/// Format a diagnostic with snippet context from the datamodel.
///
/// Like `format_diagnostic`, but looks up the variable's equation (or unit
/// string) from `datamodel` to produce source-annotated snippet output for
/// equation and unit errors.
pub fn format_diagnostic_with_datamodel(
    diag: &Diagnostic,
    datamodel: &DatamodelProject,
) -> FormattedError {
    let dm_var = datamodel
        .get_model(&diag.model)
        .and_then(|m| m.get_variable(diag.variable.as_deref()?));
    format_diagnostic_inner(diag, dm_var)
}

/// The presentation kind, the category noun the summary line opens with and
/// the text a snippet is rendered from follow `Diagnostic::category`; the
/// line's shape follows the arm.
fn format_diagnostic_inner(diag: &Diagnostic, var: Option<&Variable>) -> FormattedError {
    let word = severity_word(diag.severity);
    let model = &diag.model;
    // One with no model is about the project.
    let of_model = (!model.is_empty()).then(|| model.clone());
    let place = of_model.as_ref().map_or_else(
        || "the project".to_string(),
        |model| format!("model '{model}'"),
    );
    let presented = diag.variable.as_deref();
    let var_name = presented.unwrap_or("<unknown>");
    let code = diag.code();
    let element = diag.element();
    let details = diag.reason().map(str::to_owned);
    let equation_text = |v: &Variable| variable_equation_text(v, element);
    let (kind, noun, snippet_text) = match diag.category() {
        DiagnosticCategory::Equation => (
            FormattedErrorKind::Variable,
            "",
            var.and_then(equation_text),
        ),
        DiagnosticCategory::Model => (FormattedErrorKind::Model, "", None),
        DiagnosticCategory::UnitDefinition => (
            FormattedErrorKind::Units,
            "units ",
            var.and_then(|v| v.get_units())
                .map(|units| units.to_string()),
        ),
        DiagnosticCategory::UnitConsistency => (
            FormattedErrorKind::Units,
            "units ",
            var.and_then(equation_text),
        ),
    };
    let summary = match &diag.error {
        // A model-level error's summary names no variable. One filed under no
        // model is a fact about the project (its sim specs, its macros).
        DiagnosticError::Model(_) if model.is_empty() => format!(
            "{word} in the project: {}",
            code_and_reason(code, diag.reason())
        ),
        DiagnosticError::Model(_) => format!(
            "{word} in {place}: {}",
            code_and_reason(code, diag.reason())
        ),
        // The declaration of a unit, whose name is where a variable's would be,
        // and is in the reason.
        DiagnosticError::Equation(_) | DiagnosticError::Unit(_) if of_model.is_none() => {
            format!(
                "{noun}{word} in {place}: {}",
                code_and_reason(code, diag.reason())
            )
        }
        DiagnosticError::Equation(_) | DiagnosticError::Unit(_) => match element {
            Some(element) => format!(
                "{noun}{word} in {place} variable '{var_name}' element '{element}': {}",
                code_and_reason(code, diag.reason())
            ),
            None => format!(
                "{noun}{word} in {place} variable '{var_name}': {}",
                code_and_reason(code, diag.reason())
            ),
        },
    };
    // A span is an offset into the presented variable's text; a diagnostic
    // filed under no variable has nothing for it to index.
    let (start_offset, end_offset) = match (presented, diag.location()) {
        (Some(_), Some(loc)) => (loc.start, loc.end),
        _ => (0, 0),
    };
    let snippet = snippet_text.map(|text| format_snippet(&text, start_offset, end_offset));
    FormattedError {
        code,
        message: combine_snippet_and_summary(snippet, summary),
        model_name: of_model,
        variable_name: presented.map(str::to_owned),
        start_offset,
        end_offset,
        kind,
        severity: diag.severity,
        category: Some(diag.category()),
        details: Some(details.unwrap_or_else(|| code.description().to_owned())),
        element: element.map(str::to_owned),
        read_past: diag.read_past().cloned(),
        mismatched_read: diag.mismatched_read().cloned(),
    }
}

/// Format diagnostics,
/// enriching equation/unit errors with snippet context from the datamodel.
///
/// Accepts any iterator yielding references to `Diagnostic`, so callers
/// with `Vec<&Diagnostic>` (from filtering) can pass directly without
/// cloning into a new `Vec<Diagnostic>`.
///
/// Every diagnostic handed in is formatted and returned, but only
/// `Error`-severity ones raise `has_model_errors` / `has_variable_errors`:
/// those flags drive failure decisions, and a `Warning` is advisory.
pub fn collect_formatted_errors<'a>(
    diagnostics: impl IntoIterator<Item = &'a Diagnostic>,
    datamodel: &DatamodelProject,
) -> FormattedErrors {
    let mut formatted = FormattedErrors::default();
    for diag in diagnostics {
        formatted.push(format_diagnostic_with_datamodel(diag, datamodel));
    }
    formatted
}

/// The equation text a span of an error at `element` indexes: that
/// element's own equation when it has one, else the equation every element
/// follows (an apply-to-all equation, or an arrayed equation's default).
pub fn variable_equation_text(var: &Variable, element: Option<&str>) -> Option<String> {
    match var.get_equation() {
        Some(Equation::Scalar(eqn)) => Some(eqn.clone()),
        Some(Equation::ApplyToAll(_, eqn)) => Some(eqn.clone()),
        Some(Equation::Arrayed(_, arms, default, _)) => {
            let own = element.and_then(|element| {
                arms.iter().find(|(subscript, ..)| {
                    simlin_base::common::CanonicalElementName::from_subscript(subscript).as_str()
                        == element
                })
            });
            match own {
                Some((_, eqn, ..)) => Some(eqn.clone()),
                None => default.clone(),
            }
        }
        None => None,
    }
}

fn format_snippet(text: &str, start: u16, end: u16) -> String {
    let len = text.len() as u16;
    let start = start.min(len) as usize;
    let end = end.min(len) as usize;
    let highlight_len = end.saturating_sub(start);
    let mut snippet = String::new();
    snippet.push_str("    ");
    snippet.push_str(text);
    snippet.push('\n');
    snippet.push_str("    ");
    snippet.push_str(&" ".repeat(start));
    snippet.push_str(&"~".repeat(highlight_len));
    snippet
}

fn combine_snippet_and_summary(snippet: Option<String>, summary: String) -> Option<String> {
    match snippet {
        Some(snippet) if !snippet.is_empty() => Some(format!("{snippet}\n{summary}")),
        _ => Some(summary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::diagnostics;
    use crate::test_common::TestProject;
    use simlin_base::builtins::Loc;
    use simlin_base::common::{EquationError, ErrorCode};

    #[test]
    fn equation_error_formats_snippet() {
        let datamodel = TestProject::new("equation-error")
            .aux("bad", "1 + bogus", None)
            .build_datamodel();
        let diagnostics = diagnostics(&datamodel);
        let formatted = collect_formatted_errors(&diagnostics, &datamodel);

        assert!(formatted.has_variable_errors);
        let error = formatted
            .errors
            .iter()
            .find(|err| err.variable_name.as_deref() == Some("bad"))
            .expect("equation error missing");

        assert_eq!(error.code, ErrorCode::UnknownDependency);
        assert_eq!(error.kind, FormattedErrorKind::Variable);
        assert_eq!(error.category, Some(DiagnosticCategory::Equation));
        assert_eq!(error.severity, DiagnosticSeverity::Error);
        let message = error.message.as_ref().expect("message missing");
        let mut lines = message.lines();
        assert_eq!(lines.next().unwrap(), "    1 + bogus");
        assert_eq!(lines.next().unwrap(), "        ~~~~~");
        assert_eq!(
            lines.next().unwrap(),
            "error in model 'main' variable 'bad': unknown_dependency -- \
             there is no variable named 'bogus'"
        );
        assert!(lines.next().is_none());
        // The reason is also available on its own, for a consumer that renders
        // the variable itself and wants only the sentence.
        assert_eq!(
            error.details.as_deref(),
            Some("there is no variable named 'bogus'")
        );
    }

    #[test]
    fn unit_error_formats_snippet() {
        let datamodel = TestProject::new("unit-error")
            .unit("Person", None)
            .unit("Month", None)
            .aux("source", "1", Some("Month"))
            .aux("bad_units", "source", Some("Person"))
            .build_datamodel();
        let diagnostics = diagnostics(&datamodel);
        let formatted = collect_formatted_errors(&diagnostics, &datamodel);

        let error = formatted
            .errors
            .iter()
            .find(|err| err.variable_name.as_deref() == Some("bad_units"))
            .expect("unit error missing");
        assert_eq!(error.code, ErrorCode::UnitMismatch);
        assert_eq!(error.kind, FormattedErrorKind::Units);
        assert_eq!(error.category, Some(DiagnosticCategory::UnitConsistency));
        // A unit *consistency* mismatch does not block simulation: `db/units.rs`
        // accumulates it as a Warning, so it must not claim to be an error.
        assert_eq!(error.severity, DiagnosticSeverity::Warning);
        let message = error.message.as_ref().expect("message missing");
        let mut lines = message.lines();
        assert_eq!(lines.next().unwrap(), "    source");
        assert_eq!(lines.next().unwrap(), "    ~~~~~~");
        assert!(
            lines
                .next()
                .unwrap()
                .contains("units warning in model 'main' variable 'bad_units': unit_mismatch")
        );
        assert!(lines.next().is_none());
        assert!(
            !message.contains("units error in model"),
            "a Warning-severity unit mismatch must not render as an error: {message}"
        );

        // The bare reason rides separately from the terminal-formatted
        // message, so GUI consumers can show it without the snippet/summary.
        let details = error.details.as_ref().expect("details missing");
        assert!(
            details.starts_with("the equation computes to units"),
            "bare details should be the reason string alone: {details}"
        );
        assert!(!details.contains('~'), "details must not carry the snippet");
        // Match on the severity-independent phrase so the guard cannot pass
        // vacuously if the summary line's severity word changes.
        assert!(
            !details.contains("in model"),
            "details must not carry the summary line"
        );
    }

    /// A syntax error in a `<units>` string genuinely blocks nothing at
    /// simulation time but IS accumulated as `Error` severity
    /// (`db/var_fragment.rs`), so it keeps the "units error" wording. The two
    /// unit arms therefore prove the word tracks severity, not the arm.
    #[test]
    fn unit_definition_error_keeps_error_word() {
        let datamodel = TestProject::new("unit-def-error")
            .unit("BadUnit", Some("1///invalid"))
            .aux("x", "1", Some("BadUnit"))
            .build_datamodel();
        let diagnostics = diagnostics(&datamodel);
        let formatted = collect_formatted_errors(&diagnostics, &datamodel);

        let error = formatted
            .errors
            .iter()
            .find(|err| err.category == Some(DiagnosticCategory::UnitDefinition))
            .expect("unit definition error missing");
        assert_eq!(error.severity, DiagnosticSeverity::Error);
        let message = error.message.as_ref().expect("message missing");
        assert!(
            message.contains("units error in the project: "),
            "an Error-severity unit definition error keeps the error word: {message}"
        );
    }

    #[test]
    fn collect_formatted_errors_accepts_filtered_iterator() {
        let datamodel = TestProject::new("filter-iter")
            .aux("ok_var", "42", None)
            .aux("bad_var", "1 + bogus", None)
            .build_datamodel();
        let diagnostics = diagnostics(&datamodel);

        // Pass a filtered iterator directly (the use case for issue #426).
        let formatted = collect_formatted_errors(
            diagnostics
                .iter()
                .filter(|d| matches!(d.severity, DiagnosticSeverity::Error)),
            &datamodel,
        );

        assert!(!formatted.errors.is_empty());
        assert!(
            formatted
                .errors
                .iter()
                .any(|e| e.variable_name.as_deref() == Some("bad_var"))
        );
    }

    /// Build a `Diagnostic` for the four `DiagnosticError` arms at a chosen
    /// severity, so each arm's severity word can be checked in both states.
    fn diagnostic_arms(severity: DiagnosticSeverity) -> Vec<Diagnostic> {
        use simlin_base::common::{Error as CommonError, ErrorKind, UnitError};

        let arm = |error| Diagnostic {
            model: "main".to_string(),
            variable: Some("v".to_string()),
            severity,
            error,
        };
        vec![
            arm(DiagnosticError::Equation(EquationError::new(
                ErrorCode::UnknownDependency,
                0,
                1,
            ))),
            arm(DiagnosticError::Model(CommonError {
                kind: ErrorKind::Model,
                code: ErrorCode::ConveyorLtmDegraded,
                details: Some("belt scores are advisory".to_string()),
                place: None,
            })),
            arm(DiagnosticError::Unit(UnitError::ConsistencyError(
                ErrorCode::UnitMismatch,
                Loc::new(0, 1),
                None,
                None,
            ))),
        ]
    }

    /// GH #919: every `format_diagnostic` arm words its summary line from the
    /// diagnostic's severity and carries that severity out on the struct. A
    /// `Warning` (the LTM-degraded conveyor advisory, a unit mismatch) must
    /// never render the word "error", which reads as a compilation failure.
    #[test]
    fn diagnostic_severity_drives_the_summary_word() {
        for diag in diagnostic_arms(DiagnosticSeverity::Warning) {
            let fe = format_diagnostic(&diag);
            let message = fe.message.as_ref().expect("message missing");
            assert_eq!(fe.severity, DiagnosticSeverity::Warning);
            assert!(
                message.contains("warning in model 'main'"),
                "a Warning must render as a warning: {message}"
            );
            assert!(
                !message.contains("error in model"),
                "a Warning must not render as an error: {message}"
            );
        }

        for diag in diagnostic_arms(DiagnosticSeverity::Error) {
            let fe = format_diagnostic(&diag);
            let message = fe.message.as_ref().expect("message missing");
            assert_eq!(fe.severity, DiagnosticSeverity::Error);
            assert!(
                message.contains("error in model 'main'"),
                "an Error must render as an error: {message}"
            );
            assert!(
                !message.contains("warning in model"),
                "an Error must not render as a warning: {message}"
            );
        }
    }

    /// The snippet-bearing twin of the check above: `format_diagnostic_with_datamodel`
    /// renders through the same arms with a datamodel variable in hand.
    #[test]
    fn diagnostic_with_datamodel_severity_drives_the_summary_word() {
        let datamodel = TestProject::new("severity-snippet")
            .aux("v", "1 + bogus", None)
            .build_datamodel();
        for diag in diagnostic_arms(DiagnosticSeverity::Warning) {
            let fe = format_diagnostic_with_datamodel(&diag, &datamodel);
            let message = fe.message.as_ref().expect("message missing");
            assert_eq!(fe.severity, DiagnosticSeverity::Warning);
            assert!(
                !message.contains("error in model"),
                "a Warning must not render as an error: {message}"
            );
        }
    }

    /// A simulation-build failure has no `Diagnostic` behind it, so it is
    /// unconditionally an error.
    #[test]
    fn simulation_error_is_always_error_severity() {
        use simlin_base::common::{Error as CommonError, ErrorKind};
        let fe = format_simulation_error(
            "main",
            &CommonError::new(ErrorKind::Simulation, ErrorCode::NotSimulatable, None),
        );
        assert_eq!(fe.severity, DiagnosticSeverity::Error);
        assert_eq!(fe.category, None);
        assert!(
            fe.message
                .as_deref()
                .expect("message missing")
                .starts_with("error compiling model 'main'")
        );
    }

    /// Beyond the severity word, `format_diagnostic` makes three per-arm
    /// decisions -- the presentation `kind`, the `category`, and where the
    /// source offsets come from. The rows are the arms of that decision:
    /// `DiagnosticError`'s three variants, with `Unit` split into `UnitError`'s
    /// two, which is exactly `DiagnosticCategory`'s enumeration.
    /// `diagnostic_arms` above ranges over the same space but asserts only the
    /// severity wording, so this is what holds the mapping itself.
    #[test]
    fn format_diagnostic_maps_every_arm() {
        use simlin_base::common::{Error as CommonError, ErrorKind, UnitError};

        // (label, error, expected code/kind/category/offsets)
        type ArmRow = (
            &'static str,
            DiagnosticError,
            ErrorCode,
            FormattedErrorKind,
            DiagnosticCategory,
            (u16, u16),
        );
        let rows: Vec<ArmRow> = vec![
            (
                "equation",
                DiagnosticError::Equation(EquationError::new(ErrorCode::UnknownDependency, 4, 9)),
                ErrorCode::UnknownDependency,
                FormattedErrorKind::Variable,
                DiagnosticCategory::Equation,
                (4, 9),
            ),
            (
                "model",
                DiagnosticError::Model(CommonError {
                    kind: ErrorKind::Model,
                    code: ErrorCode::CircularDependency,
                    details: Some("a -> b -> a".to_string()),
                    place: None,
                }),
                ErrorCode::CircularDependency,
                FormattedErrorKind::Model,
                DiagnosticCategory::Model,
                (0, 0),
            ),
            (
                "unit definition",
                DiagnosticError::Unit(UnitError::DefinitionError(EquationError::detailed(
                    ErrorCode::UnitDefinitionErrors,
                    0,
                    3,
                    "parse error",
                ))),
                ErrorCode::UnitDefinitionErrors,
                FormattedErrorKind::Units,
                DiagnosticCategory::UnitDefinition,
                (0, 3),
            ),
            (
                "unit consistency",
                DiagnosticError::Unit(UnitError::ConsistencyError(
                    ErrorCode::UnitMismatch,
                    Loc::new(2, 8),
                    Some("kg vs m".to_string()),
                    None,
                )),
                ErrorCode::UnitMismatch,
                FormattedErrorKind::Units,
                DiagnosticCategory::UnitConsistency,
                (2, 8),
            ),
        ];

        for (label, error, code, kind, category, (start, end)) in rows {
            let diag = Diagnostic {
                model: "main".to_string(),
                variable: Some("v".to_string()),
                severity: DiagnosticSeverity::Error,
                error,
            };
            let fe = format_diagnostic(&diag);
            assert_eq!(fe.code, code, "{label}: code");
            assert_eq!(fe.kind, kind, "{label}: kind");
            assert_eq!(fe.category, Some(category), "{label}: category");
            assert_eq!(fe.start_offset, start, "{label}: start_offset");
            assert_eq!(fe.end_offset, end, "{label}: end_offset");
            assert_eq!(
                fe.model_name.as_deref(),
                Some("main"),
                "{label}: model_name"
            );
            assert_eq!(fe.variable_name.as_deref(), Some("v"), "{label}: variable");
        }
    }

    /// `details` is the bare reason on every arm, and never the code's name:
    /// the raising site's reason where it wrote one, the code's description
    /// where it did not (a parse error, whose reason is otherwise only the
    /// snippet). The code's name stays in `message`'s summary, joined to the
    /// raising site's reason, for terminals and language-model clients.
    #[test]
    fn details_is_always_the_bare_reason() {
        use simlin_base::common::{Error as CommonError, ErrorKind, UnitError};

        let model_error = |code, details: Option<&str>| {
            DiagnosticError::Model(CommonError {
                kind: ErrorKind::Model,
                code,
                details: details.map(str::to_owned),
                place: None,
            })
        };
        // (label, error, expected details, expected summary tail)
        let rows: Vec<(&str, DiagnosticError, String, String)> = vec![
            (
                "a parse error",
                DiagnosticError::Equation(EquationError::new(ErrorCode::UnrecognizedEof, 3, 3)),
                ErrorCode::UnrecognizedEof.description().to_string(),
                "unrecognized_eof".to_string(),
            ),
            (
                "an equation error with a reason",
                DiagnosticError::Equation(EquationError::detailed(
                    ErrorCode::UnknownDependency,
                    0,
                    1,
                    "'x' is not a variable of model 'main'",
                )),
                "'x' is not a variable of model 'main'".to_string(),
                "unknown_dependency -- 'x' is not a variable of model 'main'".to_string(),
            ),
            (
                "a model error without a reason",
                model_error(ErrorCode::CircularDependency, None),
                ErrorCode::CircularDependency.description().to_string(),
                "circular_dependency".to_string(),
            ),
            (
                "a model error with a reason",
                model_error(
                    ErrorCode::CircularDependency,
                    Some("'v' depends on itself: v → v"),
                ),
                "'v' depends on itself: v → v".to_string(),
                "circular_dependency -- 'v' depends on itself: v → v".to_string(),
            ),
            (
                "a unit mismatch without a reason",
                DiagnosticError::Unit(UnitError::ConsistencyError(
                    ErrorCode::UnitMismatch,
                    Loc::new(0, 1),
                    None,
                    None,
                )),
                ErrorCode::UnitMismatch.description().to_string(),
                "unit_mismatch".to_string(),
            ),
        ];
        for (label, error, details, tail) in rows {
            let code = error.code();
            let fe = format_diagnostic(&Diagnostic {
                model: "main".to_string(),
                variable: Some("v".to_string()),
                severity: DiagnosticSeverity::Error,
                error,
            });
            assert_eq!(
                fe.details.as_deref(),
                Some(details.as_str()),
                "{label}: details"
            );
            let message = fe.message.expect("message");
            assert!(message.ends_with(&tail), "{label}: summary {message:?}");
            if !matches!(code, ErrorCode::NotSimulatable) {
                assert!(
                    !details.contains(&code.to_string()),
                    "{label}: details names the code"
                );
            }
        }

        for (details, reason, tail) in [
            (
                None,
                ErrorCode::BadSimSpecs.description(),
                "bad_sim_specs".to_string(),
            ),
            (
                Some("dt must be greater than 0"),
                "dt must be greater than 0",
                "bad_sim_specs -- dt must be greater than 0".to_string(),
            ),
        ] {
            let fe = format_simulation_error(
                "main",
                &CommonError::new(
                    ErrorKind::Simulation,
                    ErrorCode::BadSimSpecs,
                    details.map(str::to_owned),
                ),
            );
            assert_eq!(fe.details.as_deref(), Some(reason));
            assert_eq!(
                fe.message.as_deref(),
                Some(format!("error compiling model 'main': {tail}").as_str())
            );
        }
    }

    /// A diagnostic can carry no variable, and the arms whose summary line
    /// names one substitute the placeholder `<unknown>` rather than dropping
    /// the clause and producing `variable ''`.
    ///
    /// The placeholder belongs in the human MESSAGE only: the structured
    /// `variable_name` field carries `diag.variable` through unchanged, so a
    /// variable-less diagnostic reports `None` rather than a variable literally
    /// named `<unknown>`.
    #[test]
    fn format_diagnostic_falls_back_to_unknown_variable() {
        use simlin_base::common::UnitError;

        let arms = [
            DiagnosticError::Equation(EquationError::new(ErrorCode::EmptyEquation, 0, 5)),
            DiagnosticError::Unit(UnitError::ConsistencyError(
                ErrorCode::UnitMismatch,
                Loc::new(0, 1),
                None,
                None,
            )),
        ];

        for error in arms {
            let diag = Diagnostic {
                model: "m".to_string(),
                variable: None,
                severity: DiagnosticSeverity::Error,
                error,
            };
            let fe = format_diagnostic(&diag);
            assert_eq!(fe.variable_name, None);
            let message = fe.message.as_ref().expect("message missing");
            assert!(
                message.contains("variable '<unknown>'"),
                "a variable-less diagnostic must name the variable '<unknown>': {message}"
            );
        }
    }

    /// GH #919: `has_model_errors` / `has_variable_errors` gate failure-shaped
    /// decisions (the CLI's simulation-error suppression, libsimlin's patch
    /// rejection). A Warning-only diagnostic set must leave both false, even
    /// though the warnings themselves are still formatted and returned.
    #[test]
    fn warning_severity_does_not_set_the_error_flags() {
        let datamodel = TestProject::new("warn-flags")
            .aux("v", "1", None)
            .build_datamodel();

        let warnings = diagnostic_arms(DiagnosticSeverity::Warning);
        let formatted = collect_formatted_errors(&warnings, &datamodel);
        assert_eq!(formatted.errors.len(), warnings.len());
        assert!(
            !formatted.has_model_errors && !formatted.has_variable_errors,
            "advisory warnings must not raise the error flags"
        );

        let errors = diagnostic_arms(DiagnosticSeverity::Error);
        let formatted = collect_formatted_errors(&errors, &datamodel);
        assert!(
            formatted.has_model_errors && formatted.has_variable_errors,
            "Error-severity diagnostics still raise the flags"
        );
    }
}
