// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Evidence ids: the names a session gives what its tools report, so an agent
//! can cite them.
//!
//! A diagnostic's id (`D1`, `D2`, ...) is assigned the first time a session
//! reports it and belongs to that problem for the session's life: an agent
//! that said "D3" before an edit means the same problem after it, a new problem
//! gets a new number, and a problem that goes away and comes back gets its old
//! one. A diagnostic is identified by what a person would call
//! "the same problem" -- its variable, severity, code and reason -- and not by
//! where in the equation it points, since an edit that moves the span leaves
//! the problem the same. Two rows alike in all of that (one variable failing
//! the same way at two places) are told apart by their order in the report.
//!
//! A finding's id (`F1`, ...) is keyed by its kind and its claim.
//!
//! A battery check's id (`T1`, ...) is keyed by its test, the variable it
//! changes and how, so a check run again after an edit keeps its id.
//!
//! A loop's id (`L1`, `L2`, ...) is keyed by its cycle: its node sequence as
//! the engine has it -- each element of an arrayed variable a node, a builtin's
//! or a macro's instance a node -- rotated to start at its least node. So the
//! same loop read from any run, at any revision, from a run's scores or from
//! structure, has one id; the same nodes in the other direction are another
//! loop; and so are two loops between the same variables of which one passes
//! through a builtin (`level - SMTH1(level, 3)`). The loops that the elements of an
//! array have alike are one, by its variables without elements, and the one of an
//! element has that id with the element: `L1[north]`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[cfg(feature = "schema")]
use schemars::JsonSchema;

use simlin_base::common::ErrorCode;
use simlin_base::datamodel;
use simlin_engine::db::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};
use simlin_engine::errors::{format_diagnostic_with_datamodel, variable_equation_text};
use simlin_engine::simulation::Compilation;

use super::Workspace;

/// Whether a diagnostic stops the model from simulating or only warns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

impl From<DiagnosticSeverity> for Severity {
    fn from(severity: DiagnosticSeverity) -> Severity {
        match severity {
            DiagnosticSeverity::Error => Severity::Error,
            DiagnosticSeverity::Warning => Severity::Warning,
        }
    }
}

/// Where a diagnostic was raised, named for a reader: one per category of
/// the engine's (`DiagnosticCategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCategoryName {
    /// An equation that does not parse, names something that does not
    /// exist, or cannot be compiled.
    Equation,
    /// A problem with the model as a whole: a cycle, a duplicate name, a bad
    /// table.
    Model,
    /// A units string that does not parse.
    UnitDefinition,
    /// An equation whose computed units disagree with its declared units.
    UnitConsistency,
    /// A contradiction among the units the model's equations imply.
    UnitInference,
    /// A construct the compiler refuses.
    Assembly,
    /// A value a run produces that is not a number: what an edit's gate
    /// finds in the run, where the engine's diagnostics are silent.
    Value,
}

impl From<DiagnosticCategory> for DiagnosticCategoryName {
    fn from(category: DiagnosticCategory) -> DiagnosticCategoryName {
        match category {
            DiagnosticCategory::Equation => DiagnosticCategoryName::Equation,
            DiagnosticCategory::Model => DiagnosticCategoryName::Model,
            DiagnosticCategory::UnitDefinition => DiagnosticCategoryName::UnitDefinition,
            DiagnosticCategory::UnitConsistency => DiagnosticCategoryName::UnitConsistency,
            DiagnosticCategory::UnitInference => DiagnosticCategoryName::UnitInference,
            DiagnosticCategory::Assembly => DiagnosticCategoryName::Assembly,
        }
    }
}

/// A diagnostic as a tool reports it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticReport {
    /// The session's id for this diagnostic (`D1`, ...), stable while it exists.
    pub id: String,
    pub severity: Severity,
    pub category: DiagnosticCategoryName,
    /// The engine's code for the class of failure, in snake_case.
    pub code: String,
    /// The variable to fix, as the model names it; absent for a problem with
    /// the model or the project as a whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    /// Why, in words: the raising site's reason, and the text it points at
    /// whenever it has a span; what its code means only when neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What identifies a diagnostic across revisions: see the module docs.
#[derive(Clone, PartialEq, Eq, Hash)]
struct DiagnosticKey {
    variable: Option<String>,
    severity: Severity,
    code: ErrorCode,
    reason: Option<String>,
    /// Which of the rows alike in all of the above this is, in report order.
    occurrence: usize,
}

/// The key of the loop that an element of an array has, of those of `key`: `north`,
/// or `north > south` for one that goes through both, however it is spelled.
pub(crate) fn of_element(key: &[String], element: &str) -> Vec<String> {
    let each = element.split('>').map(super::series::element_key);
    let mark = format!("[{}]", each.collect::<Vec<_>>().join(" > "));
    key.iter().cloned().chain([mark]).collect()
}

/// The parts of a loop's key: what those of all elements have, and which element's
/// it is as its id has it, or nothing.
fn and_element(key: &[String]) -> (&[String], &str) {
    match key.split_last() {
        Some((mark, all)) if mark.starts_with('[') => (all, mark),
        _ => (key, ""),
    }
}

/// The ids a session has given out.
#[derive(Default, Clone)]
pub(crate) struct Evidence {
    diagnostics: HashMap<DiagnosticKey, u32>,
    next_diagnostic: u32,
    loops: HashMap<Vec<String>, u32>,
    next_loop: u32,
    tests: HashMap<super::battery::TestKey, u32>,
    next_test: u32,
    findings: HashMap<(super::verify::FindingKind, String), u32>,
    next_finding: u32,
}

impl Evidence {
    /// The id of the finding of `kind` that claims `claim`, however it is
    /// spaced.
    pub(crate) fn finding_id(&mut self, kind: super::verify::FindingKind, claim: &str) -> String {
        let claim = claim.split_whitespace().collect::<Vec<_>>().join(" ");
        let next = &mut self.next_finding;
        let number = *self.findings.entry((kind, claim)).or_insert_with(|| {
            *next += 1;
            *next
        });
        format!("F{number}")
    }

    /// The id of the battery check `key` names.
    pub(crate) fn test_id(&mut self, key: &super::battery::TestKey) -> String {
        let next = &mut self.next_test;
        let number = *self.tests.entry(key.clone()).or_insert_with(|| {
            *next += 1;
            *next
        });
        format!("T{number}")
    }

    /// The cycle, in canonical rotation, of the loop this session calls `id`: of
    /// that of an element of an array ([`of_element`]), whether or not it has one.
    pub(crate) fn loop_key(&self, id: &str) -> Option<Vec<String>> {
        let (id, element) = match id.split_once('[') {
            Some((id, rest)) => (id.trim_end(), Some(rest.strip_suffix(']')?)),
            None => (id, None),
        };
        let number: u32 = id.strip_prefix('L')?.parse().ok()?;
        let (key, _) = self.loops.iter().find(|&(_, &n)| n == number)?;
        Some(match element {
            Some(element) => of_element(key, element),
            None => key.clone(),
        })
    }

    /// The id of the loop whose cycle, in canonical rotation, is `key`.
    pub(crate) fn loop_id(&mut self, key: &[String]) -> String {
        let (key, element) = and_element(key);
        let next = &mut self.next_loop;
        let number = *self.loops.entry(key.to_vec()).or_insert_with(|| {
            *next += 1;
            *next
        });
        format!("L{number}{element}")
    }

    /// The ids loops would be given, without giving any: for fitting an
    /// answer before naming what it lists, so a loop it leaves out has no id.
    pub(crate) fn preview_loop_ids(&self) -> LoopIdPreview<'_> {
        LoopIdPreview {
            evidence: self,
            unnamed: Vec::new(),
        }
    }

    fn diagnostic_id(&mut self, key: DiagnosticKey) -> String {
        let next = &mut self.next_diagnostic;
        let number = *self.diagnostics.entry(key).or_insert_with(|| {
            *next += 1;
            *next
        });
        format!("D{number}")
    }

    /// The ids of a model's diagnostics, from what identifies each, in the
    /// order the engine reports them: rows alike in all that identifies them
    /// are told apart by their place among their like.
    pub(crate) fn diagnostic_ids(
        &mut self,
        identities: impl IntoIterator<Item = DiagnosticIdentity>,
    ) -> Vec<String> {
        let mut seen: HashMap<DiagnosticIdentity, usize> = HashMap::new();
        identities
            .into_iter()
            .map(|identity| {
                let occurrence = *seen
                    .entry(identity.clone())
                    .and_modify(|n| *n += 1)
                    .or_insert(0);
                let (variable, severity, code, reason) = identity;
                self.diagnostic_id(DiagnosticKey {
                    variable,
                    severity,
                    code,
                    reason,
                    occurrence,
                })
            })
            .collect()
    }

    /// The model's diagnostics as the engine collects them (the model as
    /// written, without the LTM overlay: an analysis's advisories belong to
    /// the analysis), each under its id. Project-level diagnostics, which
    /// belong to no model, are the model's too, since they stop it compiling.
    /// Where none of these is an error and the model does not run all the same,
    /// for its clock or for a model that it uses, that is one.
    pub(crate) fn report_diagnostics(
        &mut self,
        ws: &Workspace<'_>,
        model: &datamodel::Model,
    ) -> Vec<DiagnosticReport> {
        let model_name = simlin_base::canonicalize(&model.name).into_owned();
        let compilation = Compilation::new(ws.project, &model_name);
        let mut own: Vec<Diagnostic> = compilation
            .diagnostics(ws.project)
            .iter()
            .filter(|d| d.model.is_empty() || simlin_base::canonicalize(&d.model) == model_name)
            .cloned()
            .collect();
        let is_error = |d: &Diagnostic| d.severity == DiagnosticSeverity::Error;
        if !own.iter().any(is_error)
            && let Some(why) = compilation.refusal()
        {
            let row = Diagnostic {
                model: String::new(),
                variable: None,
                owner: None,
                severity: DiagnosticSeverity::Error,
                error: DiagnosticError::Model(why),
            };
            own.insert(0, row);
        }
        let described: Vec<Described> = own
            .iter()
            .map(|diagnostic| describe(diagnostic, ws.project, model))
            .collect();
        let ids = self.diagnostic_ids(described.iter().map(Described::identity));
        described
            .into_iter()
            .zip(ids)
            .map(|(described, id)| described.report(id, model))
            .collect()
    }
}

/// The ids [`Evidence::loop_id`] would give a sequence of loops, asked in the
/// same order: a loop the session has named keeps its id, and the others
/// number on from the last id given out.
pub(crate) struct LoopIdPreview<'a> {
    evidence: &'a Evidence,
    /// The loops asked for that the session has not named, in the order asked.
    unnamed: Vec<Vec<String>>,
}

impl LoopIdPreview<'_> {
    pub(crate) fn loop_id(&mut self, key: &[String]) -> String {
        let (key, element) = and_element(key);
        if let Some(number) = self.evidence.loops.get(key) {
            return format!("L{number}{element}");
        }
        let position = match self.unnamed.iter().position(|k| k == key) {
            Some(position) => position,
            None => {
                self.unnamed.push(key.to_vec());
                self.unnamed.len() - 1
            }
        };
        let number = self.evidence.next_loop as usize + position + 1;
        format!("L{number}{element}")
    }
}

/// The reason a report gives, which an agent needs both halves of: what went
/// wrong, in the raising site's words, and where, as the span it points at
/// whenever it has one. What the code means ("the equation contains
/// unexpected input") only when there is neither.
fn reason_given(
    diagnostic: &Diagnostic,
    formatted: &simlin_engine::errors::FormattedError,
    model: &datamodel::Model,
) -> Option<String> {
    let description = diagnostic.code().description();
    let own = formatted
        .details
        .clone()
        .filter(|reason| reason != description);
    match (own, quoted_span(diagnostic, formatted, model)) {
        (Some(own), Some(quote)) => Some(format!("{own}, {quote}")),
        (Some(own), None) => Some(own),
        (None, Some(quote)) => Some(quote),
        (None, None) => formatted.details.clone(),
    }
}

/// A diagnostic as a tool describes it, before any id: what a report of it
/// says, and what identifies the problem.
pub(crate) struct Described {
    pub severity: Severity,
    pub category: DiagnosticCategoryName,
    pub code: ErrorCode,
    /// The variable to fix, canonically.
    pub variable: Option<String>,
    /// The engine's reason, which identifies the problem.
    pub engine_reason: Option<String>,
    /// The reason a report gives ([`reason_given`]).
    pub reason: Option<String>,
}

/// What identifies a problem, whatever its place in a report: its variable
/// (canonical), severity, code and the engine's reason.
pub(crate) type DiagnosticIdentity = (Option<String>, Severity, ErrorCode, Option<String>);

impl Described {
    /// What identifies this problem (the fields a diagnostic's id is keyed
    /// by): two rows alike in all of it are one problem met twice.
    pub(crate) fn identity(&self) -> DiagnosticIdentity {
        (
            self.variable.clone(),
            self.severity,
            self.code,
            self.engine_reason.clone(),
        )
    }

    /// The report of this diagnostic under `id`, its variable named as
    /// `model` spells it.
    pub(crate) fn report(self, id: String, model: &datamodel::Model) -> DiagnosticReport {
        DiagnosticReport {
            id,
            severity: self.severity,
            category: self.category,
            code: self.code.to_string(),
            variable: self.variable.map(|name| display_name(model, &name)),
            reason: self.reason,
        }
    }
}

/// Describe `diagnostic` of `model` in `project`, which may be a staged copy
/// of the project a session reads (the model as an edit would leave it).
pub(crate) fn describe(
    diagnostic: &Diagnostic,
    project: &datamodel::Project,
    model: &datamodel::Model,
) -> Described {
    let formatted = format_diagnostic_with_datamodel(diagnostic, project);
    // The key reads the engine's reason, never the quote a parse error is
    // shown with: the quote holds the equation's text, so keying on it would
    // give the same problem a new id at every edit of its equation.
    let engine_reason = formatted.details.clone();
    let reason = reason_given(diagnostic, &formatted, model);
    Described {
        severity: Severity::from(diagnostic.severity),
        category: diagnostic.category().into(),
        code: diagnostic.code(),
        // A project-level problem (a unit's declaration) names no variable
        // of any model: the engine puts the unit's name where a variable's
        // goes, which no tool takes back, and the reason names the unit.
        variable: formatted
            .variable_name
            .filter(|_| !diagnostic.model.is_empty()),
        engine_reason,
        reason,
    }
}

/// `text`, an engine message, with each name of a hidden variable the
/// compiler made said as what it stands for: one the special-stock build
/// added (`$conv$belt$len`, "the transit time of the conveyor 'belt'",
/// `conveyor_compile::describe_helper`), and one a parse made for a call or
/// an argument (`$⁚x⁚0⁚smth1`, "the SMTH1 in 'x'", `capture::synthetic_parent`),
/// with whatever of the instance it reads (`·output`). An agent can pass no
/// such name back to a tool, and wrote none of them.
pub(crate) fn explain_helpers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        // A helper's name runs to the first character no name of one holds;
        // it starts with the `$` itself, so it is never empty.
        let end = tail
            .char_indices()
            .find(|&(_, c)| {
                !(c.is_alphanumeric() || matches!(c, '_' | '$' | '⁚' | '\u{00B7}' | ','))
            })
            .map_or(tail.len(), |(i, _)| i);
        let name = tail[..end].trim_end_matches(',');
        let end = name.len();
        let helper = name.split('\u{00B7}').next().unwrap_or(name);
        let described = simlin_engine::conveyor_compile::describe_helper(name).or_else(|| {
            simlin_engine::capture::synthetic_parent(helper).map(|(parent, part)| {
                if part.starts_with("arg") {
                    format!("a part of the equation of '{parent}'")
                } else {
                    format!("the {} in '{parent}'", part.to_uppercase())
                }
            })
        });
        out.push_str(described.as_deref().unwrap_or(name));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// A variable's name as the model spells it, for a name the engine reports
/// canonically; the name itself when the model has no such variable.
pub(crate) fn display_name(model: &datamodel::Model, name: &str) -> String {
    model
        .get_variable(name)
        .map(|v| v.get_ident().to_string())
        .unwrap_or_else(|| name.to_string())
}

/// Where a diagnostic points, as the text its span covers, quoted with the
/// equation or units string it is part of.
///
/// Only an equation or units-string diagnostic with a location has a span to
/// quote. A model-level diagnostic gets none rather than a quote of some
/// equation, which would read as the problem's location.
fn quoted_span(
    diagnostic: &Diagnostic,
    formatted: &simlin_engine::errors::FormattedError,
    model: &datamodel::Model,
) -> Option<String> {
    diagnostic.location()?;
    let var = model.get_variable(formatted.variable_name.as_deref()?)?;
    let text = match diagnostic.category() {
        DiagnosticCategory::UnitDefinition => var.get_units()?.clone(),
        DiagnosticCategory::Equation => variable_equation_text(var, diagnostic.element())?,
        DiagnosticCategory::Model
        | DiagnosticCategory::UnitConsistency
        | DiagnosticCategory::UnitInference
        | DiagnosticCategory::Assembly => return None,
    };
    let (start, end) = (
        formatted.start_offset as usize,
        formatted.end_offset as usize,
    );
    let span = if end > start {
        text.get(start..end)
    } else {
        None
    };
    let quote = match span {
        Some(span) if !span.trim().is_empty() => format!(
            "at `{}` in `{}`",
            window(span, 0, span.len(), QUOTE_CHARS / 2),
            window(&text, start, end, QUOTE_CHARS)
        ),
        _ => format!("in `{}`", window(&text, 0, 0, QUOTE_CHARS)),
    };
    // Which of an array's equations it is.
    let is_one_of_many = matches!(var.get_equation(), Some(datamodel::Equation::Arrayed(..)));
    Some(match diagnostic.element() {
        Some(element) if is_one_of_many => format!("{quote} of [{element}]"),
        _ => quote,
    })
}

/// The most characters a quote of an equation or units string carries: an
/// equation can run to thousands, and a quote says where, not what.
pub(crate) const QUOTE_CHARS: usize = 240;

/// The most characters an answer repeats of text a caller sent (a name, a
/// summary, a value a refusal is about): enough to say which, never the
/// whole of a long one.
pub(crate) const ECHO_CHARS: usize = 120;

/// `text`, which the caller sent, as an answer repeats it: whole when it has
/// at most [`ECHO_CHARS`] characters, else its start ([`window`]) with its
/// length, so an answer says what it is about without echoing what an agent
/// wrote at whatever length it wrote it. The one owner of quoting a caller.
pub(crate) fn echo(text: &str) -> String {
    let length = text.chars().count();
    if length <= ECHO_CHARS {
        text.to_string()
    } else {
        format!("{} ({length} characters)", window(text, 0, 0, ECHO_CHARS))
    }
}

/// `text` when it has at most `limit` characters, else the `limit` characters
/// around the byte range `start..end` (the start when it is empty), with `…`
/// where it was cut.
pub(crate) fn window(text: &str, start: usize, end: usize, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let char_at = |byte: usize| text.get(..byte).map_or(0, |prefix| prefix.chars().count());
    let (first, last) = (char_at(start), char_at(end).max(char_at(start)));
    let middle = (first + last) / 2;
    let from = middle.saturating_sub(limit / 2).min(chars.len() - limit);
    let to = from + limit;
    let mut quoted = String::new();
    if from > 0 {
        quoted.push('…');
    }
    quoted.extend(&chars[from..to]);
    if to < chars.len() {
        quoted.push('…');
    }
    quoted
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
