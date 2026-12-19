// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A system dynamics compiler that does its work in one batch, and the machine
//! that runs what it makes.
#![allow(
    dead_code,
    reason = "the compiler is added a part at a time, each used by the next"
)]

mod arithmetic;
mod arrange;
mod dims;
mod emit;
mod finding;
mod function;
mod ir;
mod lower;
mod machine;
mod names;
mod order;
mod parse;
mod program;
mod project;
mod share;
mod table;

pub use finding::{Finding, FindingKind, Place};
pub use parse::Span;
pub use project::{
    At, Call, Clause, Connection, Dimension, Elements, Kind, Mapping, Model, Project, Variable,
};
pub use table::{Mode, Table};
