// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is wrong with a project, as a host shows it.

use crate::parse::Span;

/// Why a project cannot be compiled, or a run of it made.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    /// The model it is in, by the name the project has for it; empty for what
    /// is of the project or of a run.
    pub model: String,
    /// The variable it is about, as it is named in that model. A fault in a
    /// model with many instances is found once.
    pub variable: Option<String>,
    /// Where in the variable's text it is, if it is somewhere there.
    pub place: Option<Place>,
    /// What is wrong, as a sentence without its period.
    pub message: String,
}

/// A part of the text of a variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Which of the variable's clauses.
    pub clause: usize,
    /// Whether it is in the clause's initial equation, and not in its equation.
    pub initial: bool,
    pub span: Span,
}

/// What kind of fault a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingKind {
    /// A text that is not an equation, or is too deep for one.
    Syntax,
    UnknownVariable,
    UnknownFunction,
    UnknownDimension,
    UnknownModel,
    /// Two of one name.
    Duplicate,
    /// A variable with no equation.
    NoEquation,
    /// A call with arguments the function does not take.
    Arguments,
    /// An array where one value belongs, or arrays over dimensions that have
    /// nothing to do with each other.
    Dimensions,
    /// A subscript that is not on the dimension it is for.
    Subscript,
    /// Variables that wait for each other at one time.
    Circle,
    /// A graphical function that is not one, or one read as if it were a value.
    Table,
    /// A subscript that is past an end of its dimension at every time. The
    /// model runs, and the read is not a number.
    PastEnd,
    /// A lookup in an element's own table that has no points. The model runs, and
    /// it is not a number.
    NoPoints,
    /// A connection of a module that gives no port of it a value. The model
    /// runs without.
    NoPort,
    /// A clock no run can be made by.
    Clock,
    /// More than there is room for.
    TooLarge,
    /// Something this compiler does not do.
    Unsupported,
}

/// How large a project and its run may be.
///
/// These bound every size there is, so that a size is a `u32` everywhere: a few
/// of them added up still are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// The most numbers a model may hold, the most it may work with in a step,
    /// and the most its fixed delays may hold: 400 MB of each.
    pub numbers: u64,
    /// The most numbers a run may save: 800 MB of them.
    pub saved: u64,
    /// The most steps a run may take, which is minutes of a small model.
    pub steps: f64,
    /// The most points a reduction goes through all at once. A larger one goes
    /// along one of its axes a position at a time.
    pub at_once: u64,
    /// The fewest points there have to be at a position for that to take less
    /// time. An eighth of it will do where there are 128 times as many points
    /// and it is memory that matters.
    pub at_a_position: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            numbers: 50_000_000,
            saved: 100_000_000,
            steps: 1e8,
            at_once: 1 << 15,
            at_a_position: 64,
        }
    }
}
