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
    /// An instance of a model, with what its inputs are connected to.
    Module {
        model: String,
        inputs: Vec<Connection>,
    },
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
