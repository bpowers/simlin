// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is wrong with a project, as a host shows it.

use simlin_base::parse::Span;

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
    /// The element of the variable it is about, by its names with commas
    /// between, where it is not about all of them.
    pub element: Option<String>,
    /// What is wrong, as a sentence without its period.
    pub message: String,
    /// The read that is wrong, for a host that says so in words of its own.
    pub misread: Option<Misread>,
}

impl Finding {
    /// One about a model of the project, or with no name for a model about the
    /// project or a run.
    pub(crate) fn of_model(kind: FindingKind, model: &str, message: String) -> Finding {
        Finding {
            kind,
            model: model.to_string(),
            variable: None,
            place: None,
            element: None,
            message,
            misread: None,
        }
    }
}

/// A read that cannot be made as it is written. Names are canonical.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Misread {
    /// Before the first element of a dimension, or past the last.
    PastEnd {
        dimension: String,
        before_first: bool,
    },
    /// Of a variable over dimensions that the equation has no element of, or,
    /// where there are none, at more subscripts than it has dimensions.
    Unpaired {
        variable: String,
        dimensions: Vec<String>,
    },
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
    /// A text that ends where an equation has to go on.
    Unfinished,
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
    /// A function that makes one value of an array and is given one value of it: `SUM(pop)`
    /// in an equation over what `pop` is over. The model runs, and it is that value.
    OneValue,
    /// A connection of a module that gives no port of it a value. The model
    /// runs without.
    NoPort,
    /// A flow that a stock has more than once among its inflows or its
    /// outflows. It counts once.
    RepeatedFlow,
    /// An equation for an element that there is none of, which is left out.
    NoElement,
    /// An element that no equation is for, and that is 0.
    NoElementEquation,
    /// An equation that is still to be written: only a number that is none
    /// stands for it.
    Unwritten,
    /// A clock no run can be made by.
    Clock,
    /// A declaration of a unit, or the text of a variable's units, that is not
    /// one. Its place is in that text, whatever clause it says. The model runs.
    UnitText,
    /// A unit, or another name for one, that is declared as two things. The model
    /// runs.
    DuplicateUnit,
    /// Units that disagree. The model runs.
    Units,
    /// A conveyor that is not put together as one.
    Conveyor,
    /// What a run cannot go on from, which is known only as it is made: how long
    /// what enters a conveyor rides, where that is no time.
    Stopped,
    /// Leaks of a conveyor that are to take more than all of what enters it.
    TooManyLeaks,
    /// A leak's fraction that is not from 0 to 1, and counts as the nearer of them.
    LeakFraction,
    /// Something that the host says it does not run (`Variable::not_run`).
    NotRun,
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
    /// and the most its fixed delays and its conveyors may hold together: 400 MB
    /// of each.
    pub numbers: u64,
    /// The most numbers a run may save: 800 MB of them.
    pub saved: u64,
    /// The most steps a run may take, which is minutes of a small model.
    pub steps: f64,
    /// The most steps that what is on a conveyor may ride.
    pub slats: f64,
    /// The most numbers of belts that a run may move, in all its steps: a quarter
    /// of a minute of them.
    pub moved: f64,
    /// The most points a reduction goes through all at once. A larger one goes
    /// along one of its axes a position at a time.
    pub at_once: u64,
    /// The fewest points there have to be at a position for that to take less
    /// time. An eighth of it will do where there are 128 times as many points
    /// and it is memory that matters.
    pub at_a_position: u64,
    /// How tall an expression may be before it gets a variable of its own. No
    /// model that a person writes has one.
    pub tallest: u32,
}

impl FindingKind {
    /// Whether it is something to know of a model that runs, and never what
    /// stops one.
    pub fn is_warning(self) -> bool {
        matches!(
            self,
            FindingKind::PastEnd
                | FindingKind::NoPoints
                | FindingKind::OneValue
                | FindingKind::NoPort
                | FindingKind::RepeatedFlow
                | FindingKind::NoElement
                | FindingKind::NoElementEquation
                | FindingKind::Unwritten
                | FindingKind::TooManyLeaks
                | FindingKind::LeakFraction
        )
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            numbers: 50_000_000,
            saved: 100_000_000,
            steps: 1e8,
            slats: 1e6,
            moved: 1e10,
            at_once: 1 << 15,
            at_a_position: 64,
            tallest: 100,
        }
    }
}
