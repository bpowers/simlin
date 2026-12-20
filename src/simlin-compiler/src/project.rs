// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project as the compiler reads it: plain data that a host builds from
//! whatever it keeps a model in.
//!
//! Names and equations are as a person wrote them. When a project runs is not
//! part of it: a program does not depend on the clock, so that is given to a
//! run ([`crate::Specs`]).

use crate::table::Table;

/// A model to run, and the models and dimensions it is made with.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// The name of the model that runs.
    pub main: String,
    pub dimensions: Vec<Dimension>,
    /// The units it declares. They are the same in all its models, and no other
    /// unit has to be declared.
    pub units: Vec<UnitDefinition>,
    /// The units of time, `time` if it does not say.
    pub time_units: Option<String>,
    pub models: Vec<Model>,
}

/// A unit that a project declares.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitDefinition {
    pub name: String,
    /// The units it is another name for, for one that is not a base unit.
    pub equation: Option<String>,
    pub aliases: Vec<String>,
}

/// A dimension that arrays are over.
#[derive(Clone, Debug, PartialEq)]
pub struct Dimension {
    pub name: String,
    pub elements: Elements,
    pub maps: Vec<Mapping>,
    /// The dimension this one is a part of. One of numbered elements is its
    /// first ones. One of named elements is a part of any that has all its
    /// names, which needs no saying; saying it gives its elements the numbers
    /// that they have there, as Vensim does.
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Elements {
    /// So many elements, named by their numbers from 1 on.
    Count(u32),
    Names(Vec<String>),
}

/// That a dimension maps onto another: an equation over either can then read an
/// array over the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub target: String,
    /// An element of the dimension that maps and the one of the target it goes
    /// with. With none listed, elements go together in order.
    pub pairs: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    /// For a model that is called as a function, as a Vensim macro is.
    pub call: Option<Call>,
    pub variables: Vec<Variable>,
}

/// How a model is called: the variables that are its parameters, in order, and
/// the one that is its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub parameters: Vec<String>,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub kind: Kind,
    /// The dimensions it is an array over, by name; none for one value.
    pub dimensions: Vec<String>,
    /// The text of its units. `None`, or nothing but space, is not to say what
    /// they are.
    pub units: Option<String>,
    pub clauses: Vec<Clause>,
    /// What there is to it that no run does, as a sentence without its period:
    /// a model with such a variable is refused with that.
    pub not_run: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A value computed from others: an auxiliary or a flow.
    Value,
    /// A value integrated from its flows; its equation is where it starts.
    Stock {
        inflows: Vec<String>,
        outflows: Vec<String>,
    },
    /// A stock whose contents ride for a while.
    Conveyor(Box<Conveyor>),
    /// An instance of a model, with what its inputs are connected to.
    Module {
        model: String,
        inputs: Vec<Connection>,
    },
}

/// A stock whose contents ride for a time and then leave by its outflow, or leak
/// on the way (XMILE 1.0 section 3.7.2).
///
/// Its equation is how much is on it as the run starts, or a list with commas
/// between: what leaves in each unit of time from then on. What flows out is the
/// conveyor's to say. So the equation of its outflow is not read, and that of a
/// leak is the fraction that leaks, unless the leak has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conveyor {
    pub inflows: Vec<Inflow>,
    /// In the order they are served. One of them, and no more, is no leak.
    pub outflows: Vec<Outflow>,
    /// How long what enters rides.
    pub transit_time: String,
    /// The most there may be on it.
    pub capacity: Option<String>,
    /// The most that may enter in a unit of time.
    pub inflow_limit: Option<String>,
    /// While this is false, what enters rides as long as when it was last true.
    pub sample: Option<String>,
    /// While this is true, nothing enters, moves or leaves.
    pub arrest: Option<String>,
    /// Whether what enters does so in whole units.
    pub is_discrete: bool,
    /// Whether a leak takes its fraction of what is there in each unit of time,
    /// and not of what came in over the whole of its ride.
    pub is_exponential: bool,
    /// Whether a leak's fraction is of what came in, whatever leaks nearer the
    /// entry have taken by then.
    pub ignores_earlier: bool,
}

/// A text of a conveyor, or of a leak of one, that is not the equation of its
/// variable.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum ConveyorOption {
    TransitTime,
    Capacity,
    InflowLimit,
    Sample,
    Arrest,
    LeakFraction,
    LeakZoneStart,
    LeakZoneEnd,
}

impl ConveyorOption {
    /// As a sentence has it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ConveyorOption::TransitTime => "transit time",
            ConveyorOption::Capacity => "capacity",
            ConveyorOption::InflowLimit => "inflow limit",
            ConveyorOption::Sample => "sample condition",
            ConveyorOption::Arrest => "arrest condition",
            ConveyorOption::LeakFraction => "leak fraction",
            ConveyorOption::LeakZoneStart => "leak zone's start",
            ConveyorOption::LeakZoneEnd => "leak zone's end",
        }
    }
}

impl Conveyor {
    /// Its texts that are equations, none for one that it does not have.
    pub fn options(&self) -> [(ConveyorOption, Option<&str>); 5] {
        [
            (ConveyorOption::TransitTime, Some(&self.transit_time[..])),
            (ConveyorOption::Capacity, self.capacity.as_deref()),
            (ConveyorOption::InflowLimit, self.inflow_limit.as_deref()),
            (ConveyorOption::Sample, self.sample.as_deref()),
            (ConveyorOption::Arrest, self.arrest.as_deref()),
        ]
    }
}

/// A flow into a conveyor, and where on it what it brings is put.
#[derive(Clone, Debug, PartialEq)]
pub struct Inflow {
    pub flow: String,
    pub spread: Spread,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Spread {
    /// Where material enters.
    Entry,
    /// The same everywhere.
    Even,
    /// As what is on it already is.
    Content,
    /// By the table of a variable, over how long material has still to go as a
    /// part of the whole ride.
    Table(String),
    /// Where the conveyor that it leaks from had it.
    Source,
}

/// A flow out of a conveyor.
#[derive(Clone, Debug, PartialEq)]
pub struct Outflow {
    pub flow: String,
    pub leak: Option<Leak>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Leak {
    /// The fraction that leaks, if that is not the flow's own equation.
    pub fraction: Option<String>,
    /// The part of the conveyor that leaks, by where it starts and ends as
    /// fractions of the way from the entry: the numbers 0 and 1 if it is not
    /// said.
    pub zone: [Option<String>; 2],
    /// Whether it leaks in whole units.
    pub is_whole: bool,
}

impl Leak {
    /// Its texts, none for one that it does not have.
    pub fn options(&self) -> [(ConveyorOption, Option<&str>); 3] {
        [
            (ConveyorOption::LeakFraction, self.fraction.as_deref()),
            (ConveyorOption::LeakZoneStart, self.zone[0].as_deref()),
            (ConveyorOption::LeakZoneEnd, self.zone[1].as_deref()),
        ]
    }

    /// Whether it has its fraction, and that is not the flow's own equation.
    pub fn has_fraction(&self) -> bool {
        self.fraction
            .as_deref()
            .is_some_and(|f| !f.trim().is_empty())
    }
}

impl Kind {
    /// The names of its inflows and those of its outflows, for a stock or a
    /// conveyor.
    pub fn flows(&self) -> Option<[Vec<&str>; 2]> {
        fn all(names: &[String]) -> Vec<&str> {
            names.iter().map(String::as_str).collect()
        }
        match self {
            Kind::Stock { inflows, outflows } => Some([all(inflows), all(outflows)]),
            Kind::Conveyor(c) => Some([
                c.inflows.iter().map(|f| &f.flow[..]).collect(),
                c.outflows.iter().map(|f| &f.flow[..]).collect(),
            ]),
            Kind::Value | Kind::Module { .. } => None,
        }
    }
}

/// A variable of the model a module is in, and the variable of the module's own
/// model that takes its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub source: String,
    pub port: String,
}

/// An equation, and the elements of its variable it is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Clause {
    pub at: At,
    /// `None`, or nothing but space and comments, where the variable has no
    /// equation there.
    pub equation: Option<String>,
    /// The equation that holds as the run starts, where it is another one
    /// (Vensim's `ACTIVE INITIAL`).
    pub initial: Option<String>,
    /// A graphical function the equation's value is looked up in; with no
    /// equation, a table others look up in.
    pub table: Option<Table>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// Every element that no other clause is for.
    Rest,
    /// One element, by its names in the order of the variable's dimensions,
    /// with commas between. A clause for an element that there is none of is
    /// left out: it is what an edit of a dimension leaves behind, and changes
    /// nothing.
    Element(String),
}
