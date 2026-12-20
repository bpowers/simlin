// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is known of memory before a run.

use crate::program::{Code, NAN_AT, Program};
use crate::table::Table;

/// Which places of a program's memory nothing works out.
pub struct Known<'a> {
    program: &'a Program,
    /// Whether an instruction writes each place.
    written: Vec<bool>,
    /// The numbers of the model that generated code was made for: it does not do
    /// for a run that is given another.
    pub assumed: Vec<(u32, f64)>,
}

impl<'a> Known<'a> {
    pub fn new(program: &'a Program) -> Known<'a> {
        let mut written = vec![false; program.image.len()];
        let p = program;
        for i in [&p.start, &p.once, &p.step, &p.advance, &p.lag]
            .into_iter()
            .flatten()
        {
            let (d, n) = match i.code {
                Code::Skip | Code::SkipZero | Code::Jump => continue,
                Code::Scatter => {
                    let to = &p.places[i.b as usize..][..i.n as usize];
                    to.iter().for_each(|&p| written[p as usize] = true);
                    continue;
                }
                Code::Array(_) => (i.d, i.n * i.c),
                _ => (i.d, i.n),
            };
            written[d as usize..(d + n) as usize].fill(true);
        }
        Known {
            program,
            written,
            assumed: Vec::new(),
        }
    }

    /// The number at a place that has it in every run.
    pub fn constant(&self, place: u32) -> Option<f64> {
        (place == NAN_AT || place >= self.program.constants)
            .then(|| self.program.image[place as usize])
    }

    /// The number at a place that no equation works out, for code that is made for
    /// what the model says there.
    pub fn assumed(&mut self, place: u32) -> Option<f64> {
        if self.written[place as usize] {
            return None;
        }
        let number = self.program.image[place as usize];
        let is_new = || self.assumed.iter().all(|a| a.0 != place);
        if self.constant(place).is_none() && is_new() {
            self.assumed.push((place, number));
        }
        Some(number)
    }
}

/// What two programs have to have alike for the code of one to be the other's.
/// Their models may differ in the numbers that are written in them, but for those
/// that the code was made for.
pub fn is_alike(a: &Program, b: &Program, assumed: &[(u32, f64)]) -> bool {
    // 0 and -0 are equal, and give another number to what divides by them.
    let same = |a: &[f64], b: &[f64]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
    };
    let is_same =
        |(a, b): (&Table, &Table)| a.mode == b.mode && same(&a.x, &b.x) && same(&a.y, &b.y);
    a.step == b.step
        && a.advance == b.advance
        && a.lag == b.lag
        && a.places == b.places
        && a.tables.len() == b.tables.len()
        && a.tables.iter().zip(&b.tables).all(is_same)
        && a.constants == b.constants
        && same(
            &a.image[a.constants as usize..],
            &b.image[b.constants as usize..],
        )
        && assumed
            .iter()
            .all(|&(place, n)| b.image[place as usize].to_bits() == n.to_bits())
}
