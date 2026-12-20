// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a project is compiled to: lists of instructions for the register
//! machine, and the memory they work on.
//!
//! The machine has one memory of numbers: the clock, the states, the values,
//! the constants, the temporaries. An instruction names places in it and how
//! many elements it works on, so reading a variable or a constant takes none.

use crate::belt::{Part, Shape};
use crate::ir::{ArrayFunction, Binary, Reducer, Ternary, Unary};
use crate::table::{Mode, Table};

/// What an instruction does: `d` is where the result goes, and `n` how many
/// elements it has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    /// `d[i] = a[i]`
    Copy,
    /// `d[i] = a`
    Fill,
    /// `d[i] = memory[places[b + i]]`
    Gather,
    /// `d[i] = d[i] + (a[i] - 1) * b`, not a number where `a[i]` is not in
    /// `1..=c`
    Place,
    /// `d[i] = memory[b + a[i]]`
    Fetch,
    /// `memory[places[b + i]] = a[i]`
    Scatter,
    /// `Gather` from places that move as a loop does: each is
    /// `places[c + memory[a]]` further on, and not a number where that is
    /// [`NOWHERE`]. Where they are side by side only the first is given, and
    /// `lanes` is 1.
    Window,
    /// `d[i]` combines what it is and `a[i * c ..][.. c]`
    Fold(Reducer),
    /// Adds 1 to `d`, and goes `b` instructions back while it is less than `c`.
    Again,
    Unary(Unary),
    /// Both operands arrays.
    ArrayArray(Binary),
    /// The second one value.
    ArrayValue(Binary),
    /// The first one value.
    ValueArray(Binary),
    /// `lanes` says which of `a`, `b` and `c` are arrays.
    Ternary(Ternary),
    /// `d[i]` combines `a[i * c ..][.. c]`
    Reduce(Reducer),
    /// `d[i] = table[places[b + i]](a[i])`, or one table for all; the searches'
    /// hints from `c` on.
    Lookup(Option<Mode>),
    /// To `d` if `a` is false.
    Skip,
    /// To `d` if `a`, which is 0 or 1, is 0.
    SkipZero,
    Jump,
    /// The arguments' places in `places[b..]`; `c` elements to a group.
    Select,
    /// The arguments' places in `places[b..]`; `c` elements to a group.
    Array(ArrayFunction),
    /// `d[i]` goes into a delay as long as `b[i]`, and what comes out goes to
    /// `d[i]`; delays from `c` on. One starts full of `a[i]`.
    Shift,
    /// `d[i]` is what belt `places[a + i]`, of shape `c`, gives, or not a number
    /// where that is [`NOWHERE`]. Its arguments are at `places[b..]`, two numbers
    /// for each: where the first element's is, and how far on the next one's.
    Belt(Part),
    /// `d[i] = a[i] + b[i] * dt`
    Advance,
}

/// A run reads them all at every step, so one that is longer makes each slower.
const _: () = assert!(size_of::<Instruction>() == 24);

/// Which operands are arrays, for `Instruction::lanes`.
pub const A: u8 = 1;
pub const B: u8 = 2;
pub const C: u8 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Instruction {
    pub code: Code,
    /// The number the machine goes by, for `code` over `n` elements
    /// ([`crate::machine::dispatch`]).
    pub op: u8,
    pub lanes: u8,
    pub n: u32,
    pub d: u32,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

/// Where in memory something is, and how many numbers it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Slot {
    pub at: u32,
    pub len: u32,
}

/// A compiled project, for the machine.
#[derive(Clone, Default, Debug)]
pub struct Program {
    /// The first values of what has a state.
    pub start: Vec<Instruction>,
    /// What is the same at every step, after `start` and again when a constant
    /// is given another value.
    pub once: Vec<Instruction>,
    /// The values of a step.
    pub step: Vec<Instruction>,
    /// The stocks' next values, to `next`.
    pub advance: Vec<Instruction>,
    /// The lagged values' next ones, to `next` after the stocks'.
    pub lag: Vec<Instruction>,
    /// Where in `step`, `advance` and `lag` something is worked out by itself, an
    /// equation or a value that is kept: no temporary is read there or later that
    /// was written before.
    pub starts: [Vec<u32>; 3],
    /// The temporaries: what is worked out on the way to a value.
    pub temporaries: Slot,
    /// Where the constants start, the last of memory: no instruction writes them.
    pub constants: u32,
    /// Lists of places in memory that instructions name.
    pub places: Vec<u32>,
    pub tables: Vec<Table>,
    /// How many hints and delays the instructions number.
    pub hints: u32,
    pub delays: u32,
    /// The shapes of the conveyors.
    pub shapes: Vec<Shape>,
    /// The memory as a run starts, constants in place.
    pub image: Vec<f64>,
    /// Where each variable is.
    pub slots: Vec<Slot>,
    pub stocks: Slot,
    /// The stocks and the lagged values after them.
    pub states: Slot,
    /// What is on each belt, the last of the lagged values: a belt's number is
    /// where in this it is.
    pub belts: Slot,
    /// Where the states' next values are worked out.
    pub next: u32,
    /// The part of memory that changes from step to step, from its start: what
    /// a row of results holds.
    pub row: u32,
}

/// The place that holds not a number, for reads of no element. The clock is in
/// the places before it.
pub const NAN_AT: u32 = 5;
/// The first place after the clock's and [`NAN_AT`].
pub const AFTER_CLOCK: u32 = 6;
/// How far on a moving place is that is at no element.
pub const NOWHERE: u32 = u32::MAX >> 1;
