// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A system dynamics compiler that does its work in one batch, and the machine
//! that runs what it makes.
//!
//! A [`Project`] is parsed ([`simlin_base::parse`]), flattened to one list of arrayed
//! variables whose equations are expressions (`lower`, `ir`), put in order
//! (`order`), and turned into a [`Compiled`] program for a register machine
//! whose instructions work on whole arrays (`emit`, `program`, `machine`). A
//! [`Run`] of it can stop at any step, be read and given other numbers, and go
//! on.
//!
//! Nothing is kept from one compile to the next: the whole of it is meant to
//! take less time than deciding what to reuse. What cannot be compiled is
//! refused with a [`Finding`] for each thing that is wrong, and there is no
//! other way to compile. What a project that runs has wrong all the same is in
//! [`Compiled::warnings`], and what is wrong with its units, whether it runs or
//! not, is what [`check`] and [`check_units`] say (`units`).
//!
//! ```
//! use simlin_compiler::*;
//! use std::sync::Arc;
//!
//! let variable = |name: &str, kind, equation: &str| Variable {
//!     name: name.into(),
//!     kind,
//!     dimensions: vec![],
//!     units: None,
//!     clauses: vec![Clause {
//!         at: At::Rest,
//!         equation: Some(equation.into()),
//!         initial: None,
//!         table: None,
//!     }],
//!     not_run: None,
//! };
//! let births = Kind::Stock { inflows: vec!["births".into()], outflows: vec![] };
//! let project = Project {
//!     main: "main".into(),
//!     dimensions: vec![],
//!     units: vec![],
//!     time_units: None,
//!     models: vec![Model {
//!         name: "main".into(),
//!         call: None,
//!         variables: vec![
//!             variable("fish", births, "100"),
//!             variable("births", Kind::Value, "fish * rate"),
//!             variable("rate", Kind::Value, "0.5"),
//!         ],
//!     }],
//! };
//! let compiled = Arc::new(compile(&project).unwrap());
//! let place = |name| compiled.values().iter().find(|v| v.0 == name).unwrap().1;
//!
//! let specs = Specs { start: 0.0, stop: 3.0, dt: 1.0, save: 1.0, method: Method::Euler };
//! let mut run = Run::new(compiled.clone(), specs).unwrap();
//! run.to_step(2.0).unwrap();
//! run.set(place("rate"), 0.0);
//! run.to_end().unwrap();
//! let fish: Vec<f64> = run.series(place("fish")).collect();
//! assert_eq!(fish, [100.0, 150.0, 225.0, 225.0]);
//! ```

mod arithmetic;
mod arrange;
mod belt;
mod compiled;
mod emit;
mod finding;
mod ir;
pub mod loops;
mod lower;
mod machine;
mod meaning;
mod names;
mod order;
mod program;
mod project;
mod run;
#[cfg(feature = "shaken")]
pub mod shaken;
mod share;
mod table;
#[cfg(test)]
mod tests;
mod units;
pub mod wasm;

pub use compiled::{Checked, Compiled, check, check_units, compile};
pub use finding::{Finding, FindingKind, Misread, Place};
pub use lower::{Read, Reads, reads};
pub use meaning::Meanings;
pub use project::{
    At, Call, Clause, Connection, Conveyor, ConveyorOption, Inflow, Kind, Leak, Model, Outflow,
    Project, Spread, UnitDefinition, Variable,
};
pub use run::{History, Method, Run, Specs};
pub use simlin_base::datamodel::{Dimension, DimensionElements, DimensionMapping};
pub use simlin_base::parse::Span;
pub use table::{Mode, Table};
pub use units::{Unit, UnitReader};
