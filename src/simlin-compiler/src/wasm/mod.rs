// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! WebAssembly of what a step works out, for where the interpreter is itself
//! WebAssembly: a browser and Node.
//!
//! Only the equations are generated. The code works in the memory of a run, and
//! the one run loop has it do what the interpreter would otherwise: the values
//! of a step, the stocks' next ones, and the lagged ones'. The start of a run,
//! its clock, saving rows, stopping and going on, and giving a run other numbers
//! have nothing to do with it, and what is rare it gives back to the interpreter
//! as it goes. It gives the same numbers to the last bit, since it does what each
//! instruction does, and for all that is not one instruction of WebAssembly calls
//! the function that the interpreter calls.
//!
//! The equations are a number of modules, each a function that does what some tens
//! of them do. A module is bytes, which this crate can write and not run
//! ([`Unmade`]). A host that can makes each and gives this a way to call it
//! ([`Call`]), and then there is code for the project's runs ([`Generated`]). A
//! module calls back what a [`Lent`] has.

mod asm;
mod known;
mod tables;
#[cfg(test)]
mod tests;
mod values;
mod write;

use std::cell::Cell;
use std::fmt::Debug;
use std::sync::{Arc, Weak};

use crate::arithmetic::{approx_eq, binary, pulse, ramp, sshape, unary};
use crate::compiled::Compiled;
use crate::ir::{Binary, Ternary, Unary};
use crate::machine::{self, Kept, Memory, Shared};
use crate::program::{Instruction, Program};
use crate::run::{Phase, Run, instructions};
use crate::table::{Mode, between};

use asm::{F64, I32, Import};
use known::Known;
use tables::Curves;
use values::{Reader, elements};

/// What a module takes from its host, which is what [`Lent`] and the functions
/// beside it do. `lent` is the last argument that the module was called with.
const FUNCTIONS: &[Import] = &[
    // lent, from, to: some instructions of the part.
    Import {
        name: "simlin_generated_interpret",
        takes: &[I32, I32, I32],
        gives: &[],
    },
    // lent, grid, count, x, hint
    Import {
        name: "simlin_generated_find",
        takes: &[I32, I32, I32, F64, I32],
        gives: &[I32],
    },
    // lent, table, mode, x, hint
    Import {
        name: "simlin_generated_lookup",
        takes: &[I32, I32, I32, F64, I32],
        gives: &[F64],
    },
    // lent, which of `TERNARY`, and its arguments
    Import {
        name: "simlin_generated_ternary",
        takes: &[I32, I32, F64, F64, F64],
        gives: &[F64],
    },
    // which of `BINARY`
    Import {
        name: "simlin_generated_binary",
        takes: &[I32, F64, F64],
        gives: &[F64],
    },
    // which of `UNARY`
    Import {
        name: "simlin_generated_unary",
        takes: &[I32, F64],
        gives: &[F64],
    },
    Import {
        name: "simlin_generated_equal",
        takes: &[F64, F64],
        gives: &[I32],
    },
];

/// The operations that WebAssembly has no instruction for, by the number that a
/// module has for each.
const UNARY: &[Unary] = &[
    Unary::Exp,
    Unary::Ln,
    Unary::Log10,
    Unary::Sin,
    Unary::Cos,
    Unary::Tan,
    Unary::Arcsin,
    Unary::Arccos,
    Unary::Arctan,
    Unary::Sinh,
    Unary::Cosh,
    Unary::Tanh,
];
const BINARY: &[Binary] = &[Binary::Pow, Binary::Mod, Binary::Quantum, Binary::Rem];
const TERNARY: &[Ternary] = &[Ternary::Sshape, Ternary::Pulse, Ternary::Ramp];
const MODES: &[Mode] = &[
    Mode::Interpolate,
    Mode::Extrapolate,
    Mode::Forward,
    Mode::Backward,
];

/// Roughly how many operations a module has, or up to three times that. V8 compiles a
/// function when it is first called and again when it has been for a while, and
/// smaller ones are ready sooner.
const SIZE: usize = 500;

/// Whether generated code pays for a run that works its values out so many times, with
/// `size` instructions and elements that they work on each time.
///
/// What interpreting takes is on one side, and what it is to have code on the other, in
/// the same measure: a million of it is about a millisecond. There is something
/// to do for any model, and something for each instruction, which has to be compiled.
/// And the more there are the longer each takes at first: V8 starts with code that is
/// made quickly and is large, which runs some four times slower than the interpreter
/// once it does not fit in the processor's cache, and makes better code of a module only
/// after some 1,600 times. `src/engine/bench/pays.mjs` measures it.
///
/// The least run that this has code made for takes up to twice as long the first time,
/// and three of them take less than by the interpreter. Where V8 has no processor but
/// the one that runs the model it is five times as long, and some ten.
fn pays(size: f64, times: f64) -> bool {
    size * times >= 2e6 + size * (300.0 + size / 60.0)
}

/// The phases that are generated. The others are run once, and to compile them would
/// take longer.
const PHASES: [Phase; 3] = [Phase::Step, Phase::Advance, Phase::Lag];

/// How a host calls a module that it has made: the module's function `run`, with
/// [`Lent::memory`], [`Lent::numbers`] and the `Lent` itself, whose address the
/// module gives back to the functions that it calls.
pub trait Call: Debug + Send + Sync {
    fn call(&self, lent: &mut Lent);
}

/// A module that a host has made.
#[derive(Debug)]
struct Made {
    bytes: Bytes,
    host: Box<dyn Call>,
}

/// A stretch of a phase's instructions, and the module that does what they do.
#[derive(Debug)]
struct Part<Module> {
    phase: Phase,
    /// Its first instruction.
    from: u32,
    module: Module,
}

/// The equations of a project as code that a host can call, for the runs of it.
#[derive(Debug)]
pub struct Generated {
    parts: Vec<Part<Arc<Made>>>,
    /// The lookup tables as its code reads them.
    numbers: Vec<f64>,
    /// The places whose numbers it was made for, and those.
    assumed: Vec<(u32, f64)>,
    of: Weak<Compiled>,
    program: Program,
}

/// Whether the rest of a run is long enough for generated code to pay.
pub fn is_worth_it(run: &Run) -> bool {
    let program = run.compiled().program();
    let code = PHASES.map(|phase| instructions(program, phase));
    let all = code.into_iter().flatten().filter_map(elements);
    let size: f64 = all.map(|n| 1.0 + f64::from(n)).sum();
    pays(size, run.evaluations_left())
}

impl Generated {
    /// Whether this is of a project too that differs from the one it was generated
    /// for in numbers alone, and in none that it was made for.
    pub fn is_of(&self, compiled: &Arc<Compiled>) -> bool {
        self.of.as_ptr() == Arc::as_ptr(compiled)
            || known::is_alike(&self.program, compiled.program(), &self.assumed)
    }

    /// Works a phase out in the interpreter's place, unless the run has another
    /// number than one that the code was made for.
    pub(crate) fn work_out(
        &self,
        phase: Phase,
        memory: &mut [f64],
        shared: &Shared,
        kept: &mut Kept,
    ) -> bool {
        let is_so = |&(place, n): &(u32, f64)| memory[place as usize].to_bits() == n.to_bits();
        if !PHASES.contains(&phase) || !self.assumed.iter().all(is_so) {
            return false;
        }
        let mut lent = Lent {
            memory: Cell::from_mut(memory).as_slice_of_cells(),
            numbers: &self.numbers,
            code: instructions(&self.program, phase),
            from: 0,
            shared,
            kept,
        };
        for part in self.parts.iter().filter(|part| part.phase == phase) {
            lent.from = part.from;
            part.module.host.call(&mut lent);
        }
        true
    }
}

/// The modules of a project that a host has still to make.
///
/// What a module does is of its own equations and of where their variables are, so
/// after an edit of a model most of them are as they were, byte for byte. Those are
/// the host's already, and what it compiled them to is as fast as it was.
pub struct Unmade {
    parts: Vec<Part<Result<Arc<Made>, Bytes>>>,
    rest: Generated,
}

/// The bytes of a module that is still to be made.
type Bytes = Vec<u8>;

impl Unmade {
    /// The modules of a project, with those that it has in common with what was made
    /// `before`; or none if the project has something that this does not know.
    pub fn new(compiled: &Arc<Compiled>, before: Option<&Generated>) -> Option<Unmade> {
        let program = compiled.program();
        let code = PHASES.map(|phase| instructions(program, phase));
        let curves = Curves::new(program, &code);
        let mut known = Known::new(program);
        let mut ranges = write::Ranges::default();
        let before: Vec<&Arc<Made>> = before
            .iter()
            .flat_map(|b| b.parts.iter().map(|part| &part.module))
            .collect();
        let mut parts = Vec::new();
        for ((phase, code), starts) in PHASES.into_iter().zip(code).zip(&program.starts) {
            let mut reader = Reader::new(program, (code, starts), &mut known, &curves);
            let mut from = 0;
            while (from as usize) < code.len() {
                let (part, end) = reader.part(from, SIZE)?;
                let bytes = write::write(&part, &mut ranges);
                let made = before.iter().find(|made| made.bytes == bytes);
                parts.push(Part {
                    phase,
                    from,
                    module: made.map(|&made| made.clone()).ok_or(bytes),
                });
                from = end;
            }
        }
        Some(Unmade {
            parts,
            rest: Generated {
                parts: Vec::new(),
                numbers: curves.numbers,
                assumed: known.assumed,
                of: Arc::downgrade(compiled),
                program: program.clone(),
            },
        })
    }

    /// The bytes of the next module that the host has to make, if there is one.
    pub fn next(&self) -> Option<&[u8]> {
        let mut unmade = self.parts.iter().filter_map(|p| p.module.as_ref().err());
        unmade.next().map(|bytes| &bytes[..])
    }

    /// Takes that module, by how the host calls it.
    pub fn made(&mut self, host: Box<dyn Call>) {
        let next = self.parts.iter_mut().find(|p| p.module.is_err());
        if let Some(Part { module, .. }) = next
            && let Err(bytes) = module
        {
            let bytes = std::mem::take(bytes);
            *module = Ok(Arc::new(Made { bytes, host }));
        }
    }

    /// The code of the project, once there is no next module.
    pub fn finish(mut self) -> Option<Generated> {
        for Part {
            phase,
            from,
            module,
        } in self.parts
        {
            let module = module.ok()?;
            self.rest.parts.push(Part {
                phase,
                from,
                module,
            });
        }
        Some(self.rest)
    }
}

/// What the code of a module has while it works out a phase, and what it has the
/// engine do.
pub struct Lent<'a> {
    memory: &'a Memory,
    numbers: &'a [f64],
    /// The instructions of the phase, and the first of the part that is running.
    code: &'a [Instruction],
    from: u32,
    shared: &'a Shared<'a>,
    kept: &'a mut Kept,
}

impl Lent<'_> {
    /// Where the memory of the run is, which the code reads and writes.
    pub fn memory(&self) -> *const Cell<f64> {
        self.memory.as_ptr()
    }

    /// Where the numbers of the lookup tables are, which it reads.
    pub fn numbers(&self) -> *const f64 {
        self.numbers.as_ptr()
    }

    /// Runs the instructions of the part from one to before another.
    pub fn interpret(&mut self, from: u32, to: u32) {
        let part = (self.from + from) as usize..(self.from + to) as usize;
        machine::run_part(self.code, part, self.memory, self.shared, self.kept);
    }

    /// Where a value is among the numbers of a grid, which start at `grid`: twice
    /// the point to read a table at, and 1 more if the point has the value.
    pub fn find(&mut self, grid: u32, count: u32, x: f64, hint: u32) -> u32 {
        let grid = &self.numbers[grid as usize..][..count as usize];
        let (i, is_there) = between(grid, x, &mut self.kept.hints[hint as usize]);
        2 * i as u32 + u32::from(is_there)
    }

    pub fn lookup(&mut self, table: u32, mode: u32, x: f64, hint: u32) -> f64 {
        let table = &self.shared.tables[table as usize];
        let hint = &mut self.kept.hints[hint as usize];
        table.at(MODES[mode as usize], x, hint)
    }

    pub fn ternary(&self, op: u32, a: f64, b: f64, c: f64) -> f64 {
        let [time, dt] = [0, 1].map(|p: usize| self.memory[p].get());
        match TERNARY[op as usize] {
            Ternary::Sshape => sshape(a, b, c),
            Ternary::Pulse => pulse(time, dt, a, b, c),
            Ternary::Ramp => ramp(time, a, b, c),
            _ => unreachable!("the module does the others itself"),
        }
    }
}

pub fn call_binary(op: u32, a: f64, b: f64) -> f64 {
    binary(BINARY[op as usize], a, b)
}

pub fn call_unary(op: u32, a: f64) -> f64 {
    unary(UNARY[op as usize], a)
}

pub fn call_equal(a: f64, b: f64) -> bool {
    approx_eq(a, b)
}

fn calls_unary(op: Unary) -> bool {
    UNARY.contains(&op)
}

fn calls_binary(op: Binary) -> bool {
    BINARY.contains(&op)
}
