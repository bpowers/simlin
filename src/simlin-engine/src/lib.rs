// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project as its hosts simulate it.
//!
//! [`simlin_compiler`] compiles and runs a model, and knows nothing of files or of
//! Simlin's data model. This package is what is between the two: it puts a
//! [`simlin_base::datamodel::Project`] into the compiler's form ([`project`]), and
//! what the compiler makes of it into what a host shows: the values of a run by name
//! ([`Simulation`], [`Run`]), what is wrong with a model ([`Diagnostic`],
//! [`errors`]), its units ([`units`]) and its feedback loops ([`loops`]).

#![forbid(unsafe_code)]

#[cfg(feature = "ai_info")]
pub mod ai_info;
#[cfg(test)]
mod canonical_value_tests;
mod diagnostic;
pub mod errors;
mod findings;
mod key;
#[cfg(test)]
mod keyword_ident_tests;
pub mod loops;
mod project;
mod simulation;
#[cfg(any(test, feature = "test-support"))]
pub mod test_common;
#[cfg(any(test, feature = "test-support"))]
pub mod testutils;
pub mod units;
#[cfg(test)]
mod units_tests;

pub use diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticError, DiagnosticSeverity};
pub use key::key;
pub use simlin_compiler::{ConveyorOption, Meanings, Read, Reads, wasm};
pub use simulation::{
    Compilation, Run, Simulation, build_sim, diagnostics, loop_advice, meanings, reads,
};
