// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What there is to say of a project, as every host is told it.
//!
//! A [`Diagnostic`] is a typed error ([`DiagnosticError`]) and what it is filed
//! under: the model, the variable and the severity. Consumers read it through its
//! projections ([`Diagnostic::code`], [`Diagnostic::category`],
//! [`Diagnostic::location`], [`Diagnostic::reason`], [`Diagnostic::is`]) rather than
//! by matching the sum, and `errors::FormattedError` is its one presentation adapter.

use simlin_base::builtins::Loc;
use simlin_base::common::{EquationError, Error, ErrorCode, UnitError};

/// Whether a diagnostic stops compilation or describes a degraded result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// The pipeline surface a diagnostic was raised on: [`DiagnosticError`]'s
/// arms, with `Unit` split by `UnitError`'s.
///
/// The formatter's presentation kind, libsimlin's `SimlinUnitErrorKind` and a
/// test's arm predicate all select on this one enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticCategory {
    /// An `EquationError`: a parse, lowering or fragment-compile failure of
    /// one equation, with a span into its text.
    Equation,
    /// An `Error` raised against the model as a whole (a cycle, a duplicate
    /// name, a bad table) or as an advisory about it.
    Model,
    /// A `<units>` declaration or string that does not parse.
    UnitDefinition,
    /// An equation whose computed units disagree with its declared ones.
    UnitConsistency,
}

/// The typed error a raising site produced, exactly as it produced it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticError {
    Equation(EquationError),
    Model(Error),
    Unit(UnitError),
}

impl DiagnosticError {
    /// The class of failure, whichever arm carries it.
    pub fn code(&self) -> ErrorCode {
        match self {
            DiagnosticError::Equation(err) => err.code,
            DiagnosticError::Model(err) => err.code,
            DiagnosticError::Unit(UnitError::DefinitionError(err)) => err.code,
            DiagnosticError::Unit(UnitError::ConsistencyError(code, _, _, _)) => *code,
        }
    }

    pub fn category(&self) -> DiagnosticCategory {
        match self {
            DiagnosticError::Equation(_) => DiagnosticCategory::Equation,
            DiagnosticError::Model(_) => DiagnosticCategory::Model,
            DiagnosticError::Unit(UnitError::DefinitionError(_)) => {
                DiagnosticCategory::UnitDefinition
            }
            DiagnosticError::Unit(UnitError::ConsistencyError(..)) => {
                DiagnosticCategory::UnitConsistency
            }
        }
    }

    /// The span the raising site pointed at, into the equation (or the unit
    /// string) of the variable the diagnostic names.
    pub fn location(&self) -> Option<Loc> {
        match self {
            DiagnosticError::Equation(err)
            | DiagnosticError::Unit(UnitError::DefinitionError(err)) => Some(Loc {
                start: err.start,
                end: err.end,
            }),
            DiagnosticError::Unit(UnitError::ConsistencyError(_, loc, _, _)) => Some(*loc),
            DiagnosticError::Model(_) => None,
        }
    }

    /// The element of an arrayed variable the error is about, as its
    /// canonical key: the raising site's, on [`EquationError::element`],
    /// [`Error::element`] or a unit consistency error. A units string's error is
    /// the variable's.
    pub fn element(&self) -> Option<&str> {
        match self {
            DiagnosticError::Equation(err) => err.element.as_deref(),
            DiagnosticError::Model(err) => err.element(),
            DiagnosticError::Unit(UnitError::ConsistencyError(_, _, _, element)) => {
                element.as_deref()
            }
            DiagnosticError::Unit(UnitError::DefinitionError(_)) => None,
        }
    }

    /// The dimension a subscript runs off, and which end, for a
    /// `SubscriptOutOfRange` error ([`EquationError::read_past`]).
    pub fn read_past(&self) -> Option<&simlin_base::common::ReadPast> {
        match self {
            DiagnosticError::Equation(err) => err.read_past.as_ref(),
            _ => None,
        }
    }

    /// The variable a reference reads and the dimensions that disagree, for
    /// a `MismatchedDimensions` refusal of one reference
    /// ([`EquationError::mismatched_read`]).
    pub fn mismatched_read(&self) -> Option<&simlin_base::common::MismatchedRead> {
        match self {
            DiagnosticError::Equation(err) => err.mismatched_read.as_deref(),
            _ => None,
        }
    }

    /// The reason the raising site wrote, when the code and the span do not
    /// already carry it (a parse error's reason is its snippet).
    pub fn reason(&self) -> Option<&str> {
        match self {
            DiagnosticError::Equation(err)
            | DiagnosticError::Unit(UnitError::DefinitionError(err)) => err.details.as_deref(),
            DiagnosticError::Model(err) => err.details.as_deref(),
            DiagnosticError::Unit(UnitError::ConsistencyError(_, _, details, _)) => {
                details.as_deref()
            }
        }
    }
}

/// One thing there is to say of a project: the typed error and what it is filed
/// under.
///
/// `model` is empty for what is of the project (a unit declaration, the macro set),
/// and `variable` is `None` for what is of a model.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub model: String,
    pub variable: Option<String>,
    pub severity: DiagnosticSeverity,
    pub error: DiagnosticError,
}

impl Diagnostic {
    /// Whether it is an error, and no warning.
    pub fn is_error(&self) -> bool {
        self.severity == DiagnosticSeverity::Error
    }

    pub fn code(&self) -> ErrorCode {
        self.error.code()
    }

    pub fn category(&self) -> DiagnosticCategory {
        self.error.category()
    }

    pub fn location(&self) -> Option<Loc> {
        self.error.location()
    }

    pub fn reason(&self) -> Option<&str> {
        self.error.reason()
    }

    /// The element of an arrayed variable the diagnostic is about
    /// ([`DiagnosticError::element`]).
    pub fn element(&self) -> Option<&str> {
        self.error.element()
    }

    /// The dimension a subscript runs off, and which end
    /// ([`DiagnosticError::read_past`]).
    pub fn read_past(&self) -> Option<&simlin_base::common::ReadPast> {
        self.error.read_past()
    }

    /// The variable a refused reference reads and the dimensions that
    /// disagree ([`DiagnosticError::mismatched_read`]).
    pub fn mismatched_read(&self) -> Option<&simlin_base::common::MismatchedRead> {
        self.error.mismatched_read()
    }

    /// Whether this diagnostic is `code` raised on `category`'s surface.
    pub fn is(&self, category: DiagnosticCategory, code: ErrorCode) -> bool {
        self.category() == category && self.code() == code
    }
}
