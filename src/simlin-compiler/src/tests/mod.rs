// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What models mean, as rows: a model in a few lines of text ([`text`]) and
//! what it should give.

mod arrays;
mod conveyors;
mod elements;
mod findings;
mod issues;
mod json;
mod large;
mod lined_up;
mod loops;
mod loops_written_out;
pub mod many_conveyors;
mod meaning;
mod met;
mod models;
mod reader;
mod reads;
mod rides;
mod runs;
pub mod text;
pub mod values;
pub mod written_out;

use std::sync::Arc;

use crate::compiled::{self, Compiled, compile_within};
use crate::finding::{Finding, FindingKind, Limits};
use crate::run::{Run, Specs};

const NAN: f64 = f64::NAN;

/// Limits that send every reduction through a loop along one of its axes,
/// whatever its size.
pub fn in_loops() -> Limits {
    Limits {
        at_once: 0,
        at_a_position: 0,
        ..Limits::default()
    }
}

/// Limits that take every equation apart at each few operations.
pub fn in_parts() -> Limits {
    Limits {
        tallest: 3,
        ..Limits::default()
    }
}

pub fn compile(text: &str, limits: Limits) -> Result<(Arc<Compiled>, Specs), Vec<Finding>> {
    let (project, specs) = text::read(text);
    Ok((Arc::new(compile_within(&project, limits)?), specs))
}

/// The same with nothing shared between equations.
fn compile_alone(text: &str) -> Result<(Arc<Compiled>, Specs), Vec<Finding>> {
    let (project, specs) = text::read(text);
    let compiled = compiled::compile_alone(&project, Limits::default())?;
    Ok((Arc::new(compiled), specs))
}

/// A model that has nothing wrong with it, before a run of it starts.
#[track_caller]
pub fn ready(text: &str) -> Run {
    let (compiled, specs) =
        compile(text, Limits::default()).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
    Run::new(compiled, specs).unwrap()
}

#[track_caller]
fn place(run: &Run, name: &str) -> u32 {
    let values = run.compiled().values();
    values
        .iter()
        .find(|v| v.0 == name)
        .unwrap_or_else(|| panic!("no value named {name} in {values:?}"))
        .1
}

#[track_caller]
fn series(run: &Run, name: &str) -> Vec<f64> {
    run.series(place(run, name)).collect()
}

/// Each row: a model, a value's name, and what it is at each saved time, the
/// last holding to the end.
type Row<'a> = (&'a str, &'a str, &'a [f64]);

#[track_caller]
fn check(rows: &[Row]) {
    check_within(Limits::default(), rows);
    // However a reduction is gone through, taken apart and with nothing shared, it
    // gives the same.
    check_within(in_loops(), rows);
    check_within(in_parts(), rows);
    check_by(compile_alone, rows);
}

#[track_caller]
fn check_within(limits: Limits, rows: &[Row]) {
    check_by(|text| compile(text, limits), rows);
}

#[track_caller]
fn check_by(compile: impl Fn(&str) -> Result<(Arc<Compiled>, Specs), Vec<Finding>>, rows: &[Row]) {
    for (text, name, want) in rows {
        let (compiled, specs) = compile(text).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
        let mut run = Run::new(compiled, specs).unwrap();
        run.to_end().unwrap();
        let got = series(&run, name);
        for (i, g) in got.iter().enumerate() {
            let w = want[i.min(want.len() - 1)];
            let same = (g - w).abs() < 1e-12 || g.is_nan() && w.is_nan() || *g == w;
            assert!(same, "{text}\n{name}: got {got:?}, want {want:?}");
        }
    }
}

/// Each row: a model, what kind of fault it has, and a part of what is said of
/// it.
#[track_caller]
fn refuse(rows: &[(&str, FindingKind, &str)]) {
    refuse_within(Limits::default(), rows);
}

#[track_caller]
fn refuse_within(limits: Limits, rows: &[(&str, FindingKind, &str)]) {
    for (text, kind, says) in rows {
        let found = compile(text, limits).err().unwrap_or_default();
        assert!(
            found
                .iter()
                .any(|f| f.kind == *kind && f.message.contains(says)),
            "{text}\n{found:?} has no {kind:?} that says '{says}'"
        );
    }
}

/// Runs a test on the stack that Chrome's worker has. What a debug build's frames
/// take is many times what an optimized one's do.
pub fn on_a_browsers_stack(test: fn()) {
    let size = if cfg!(debug_assertions) {
        8 << 20
    } else {
        500 << 10
    };
    let thread = std::thread::Builder::new().stack_size(size).spawn(test);
    thread.expect("a thread").join().expect("it has the room");
}

/// `head` before each model of some rows.
fn with<'a>(head: &str, rows: &[Row<'a>]) -> Vec<(String, &'a str, &'a [f64])> {
    rows.iter()
        .map(|(text, name, want)| (format!("{head}\n{text}"), *name, *want))
        .collect()
}

#[track_caller]
fn check_with(head: &str, rows: &[Row]) {
    let rows = with(head, rows);
    check(
        &rows
            .iter()
            .map(|(text, name, want)| (&text[..], *name, *want))
            .collect::<Vec<_>>(),
    );
}

#[track_caller]
fn refuse_with(head: &str, rows: &[(&str, FindingKind, &str)]) {
    for (text, kind, says) in rows {
        refuse(&[(&format!("{head}\n{text}"), *kind, says)]);
    }
}
