// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! FFI type definitions for cbindgen

// The opaque handles are never made in Rust: cbindgen reads them to declare the
// types that the header names.
#![allow(dead_code)]

use std::os::raw::c_char;

/// Opaque project structure
#[repr(C)]
pub struct SimlinProject {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque simulation structure  
#[repr(C)]
pub struct SimlinSim {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque model structure
#[repr(C)]
pub struct SimlinModel {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque error structure returned by the API
#[repr(C)]
pub struct SimlinError {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque standalone results structure (e.g. an imported VDF file)
#[repr(C)]
pub struct SimlinResults {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Loop polarity for C API.
///
/// `MostlyReinforcing`/`MostlyBalancing` ("Rux"/"Bux" in the LTM literature)
/// are the mixed-sign runtime polarities the engine determines when a loop has
/// expressed both signs over a simulation but one dominates with high
/// confidence; they are reported here verbatim rather than coalesced down to
/// `Reinforcing`/`Balancing` (GH #495).  The companion
/// `SimlinLoop.polarity_confidence` carries the `[0.0, 1.0]` confidence ratio
/// behind the classification.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimlinLoopPolarity {
    Reinforcing = 0,
    Balancing = 1,
    Undetermined = 2,
    /// "Rux" -- mixed-sign runtime scores, predominantly reinforcing.
    MostlyReinforcing = 3,
    /// "Bux" -- mixed-sign runtime scores, predominantly balancing.
    MostlyBalancing = 4,
}

/// Link polarity for C API
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimlinLinkPolarity {
    Positive = 0,
    Negative = 1,
    Unknown = 2,
}

/// JSON format specifier for C API
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimlinJsonFormat {
    Native = 0,
    Sdai = 1,
}

/// The format `simlin_project_check_save` checks a save in.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimlinSaveFormat {
    Mdl = 0,
    Xmile = 1,
    Json = 2,
    JsonSdai = 3,
    Protobuf = 4,
}

impl TryFrom<u32> for SimlinSaveFormat {
    type Error = ();

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(SimlinSaveFormat::Mdl),
            1 => Ok(SimlinSaveFormat::Xmile),
            2 => Ok(SimlinSaveFormat::Json),
            3 => Ok(SimlinSaveFormat::JsonSdai),
            4 => Ok(SimlinSaveFormat::Protobuf),
            _ => Err(()),
        }
    }
}

impl From<SimlinSaveFormat> for simlin_save_check::SaveFormat {
    fn from(format: SimlinSaveFormat) -> Self {
        use simlin_save_check::SaveFormat;
        match format {
            SimlinSaveFormat::Mdl => SaveFormat::Mdl,
            SimlinSaveFormat::Xmile => SaveFormat::Xmile,
            SimlinSaveFormat::Json => SaveFormat::Json,
            SimlinSaveFormat::JsonSdai => SaveFormat::SdaiJson,
            SimlinSaveFormat::Protobuf => SaveFormat::Protobuf,
        }
    }
}

impl TryFrom<u32> for SimlinJsonFormat {
    type Error = ();

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(SimlinJsonFormat::Native),
            1 => Ok(SimlinJsonFormat::Sdai),
            _ => Err(()),
        }
    }
}

/// A feedback loop, or those that the elements of an array have alike as one.
#[repr(C)]
pub struct SimlinLoop {
    /// `r1`, `b2`, `u3`, or `r1[north]` for the loop of one element
    /// (`simlin_analyze_get_loops`).
    pub id: *mut c_char,
    /// The variables around the loop, each once (`var_count` of them): with their
    /// elements for one loop, and without for those of an array taken as one.
    pub variables: *mut *mut c_char,
    pub var_count: usize,
    pub polarity: SimlinLoopPolarity,
    /// The name that the model gives the loop (`SetLoopName`), or NULL.
    pub name: *mut c_char,
    /// How much of what the loop did was of one sign, from 0 to 1. Of a model that
    /// was not run it is 1 where the sign is known and 0 where it is not.
    pub polarity_confidence: f64,
    /// Its place in `SimlinLoops.partitions`, or -1 for a loop that passes no stock
    /// of the model. It is of this one result: the names of a partition's stocks
    /// are what two results have in common.
    pub partition: i32,
    /// The loop's score at each saved step (`score_len` of them), or NULL where
    /// there is none: of a model that was not run, or of a loop that there is no rule
    /// to score (`simlin_analyze_get_loops_runtime`). A step at which a score is not
    /// defined is NaN.
    pub score: *mut f64,
    pub score_len: usize,
    /// That over the sizes of the scores of every loop that it is measured against,
    /// from -1 to 1, or NULL where `score` is: below zero where it counteracted
    /// change, and zero where it did nothing. A loop alone has a share of one
    /// whatever it does, and `score` says more of it.
    pub relative_score: *mut f64,
    pub relative_score_len: usize,
    /// How many loops it is: more than one for those that the elements of an array
    /// have alike.
    pub loop_count: usize,
    /// Those by themselves, the most important first: `element_count` of
    /// `SimlinLoops.elements`, from `first_element` on. None for one loop, and fewer
    /// than `loop_count` where some did too little to speak of, or were too many.
    /// The share of each is of what went on among the stocks that it feeds, and
    /// where those are its own that of all of them is the mean of theirs.
    pub first_element: usize,
    pub element_count: usize,
    /// Why the loop has no score in any run, as "passes a leak", or NULL for one that has:
    /// the method has no rule for what it passes. What it did is not known.
    pub not_scored: *mut c_char,
}

/// List of loops returned by analysis
#[repr(C)]
pub struct SimlinLoops {
    pub loops: *mut SimlinLoop,
    pub count: usize,
    /// The partitions that the loops are in, in the order the loops first come to
    /// them.
    pub partitions: *mut SimlinPartition,
    pub partition_count: usize,
    /// Which loops led and when, partition by partition: none for the loops of a
    /// model that was not run, nor in a partition where elements of an array meet
    /// in a total.
    pub periods: *mut SimlinDominantPeriod,
    pub period_count: usize,
    /// Whether none was left out: `total` is known and is `count`. A loop that
    /// never was a thousandth of what went on in its partition is not told of
    /// either way.
    pub complete: bool,
    /// How many there would be with all of them, or -1 where nobody counted them:
    /// there were too many to look at, whoever asked had no more time, or some have no
    /// score and the model has too many loops to list all of those. Where it
    /// is more than `count` (at most some 200 are listed) these are the strongest
    /// of each partition and of each step, and then the most important others; of a
    /// model that was not run they are the shortest.
    pub total: i32,
    /// The scores are of the first saved step and of every so many after it: 1
    /// where each was scored, and more where that would have been too much. A step
    /// that was not scored has the values of the last one before it that was.
    pub scored_every: usize,
    /// The loops of single elements that `loops` stand for, those of each one after
    /// those of the last (`SimlinLoop.first_element`).
    pub elements: *mut SimlinLoop,
    pub element_count: usize,
    /// What there is to say of the scores of a run, for a person: why no loop has one,
    /// where none was active, as in a model at rest; and that the shares are of the
    /// loops that have one, where others have none. Null otherwise.
    pub note: *mut c_char,
}

/// What a variable has on another, through all the ways that it has: what a model
/// keeps inside itself, as a delay does, is no variable of it.
#[repr(C)]
pub struct SimlinLink {
    pub from: *mut c_char,
    pub to: *mut c_char,
    pub polarity: SimlinLinkPolarity,
    /// How much of the change of `to` the link made at each saved step
    /// (`score_len` of them), or NULL where nothing was run and of a link that there is
    /// no rule to score, as one by what leaks from a conveyor. It is over the change
    /// of `to`, so it says nothing about links to different variables: compare
    /// those by `relative_score`.
    pub score: *mut f64,
    pub score_len: usize,
    /// That over what all the links to `to` made, from -1 to 1, or NULL where
    /// `score` is.
    pub relative_score: *mut f64,
    pub relative_score_len: usize,
    /// How many of the links to `to` ever acted. Where it is one, `relative_score`
    /// is 1 or -1 whatever the link does, and says nothing (GH #998).
    pub scored_input_count: usize,
}

/// Collection of links
#[repr(C)]
pub struct SimlinLinks {
    pub links: *mut SimlinLink,
    pub count: usize,
    /// As `SimlinLoops.scored_every`, of the links' scores.
    pub scored_every: usize,
}

/// Stocks that feed each other. A loop's share is of what went on in its own
/// partition, so only the loops of one partition compare.
#[repr(C)]
pub struct SimlinPartition {
    /// The names of the stocks, each element of an array by itself, in order
    /// (`stock_count` of them).
    pub stocks: *mut *mut c_char,
    pub stock_count: usize,
    /// How many of the listed loops are in it.
    pub loop_count: usize,
}

/// A time over which the same loops led in a partition: the fewest whose shares
/// have one sign and come to half of what went on there. Partitions follow each
/// other in the order of their loops (GH #998).
#[repr(C)]
pub struct SimlinDominantPeriod {
    /// Start time of this period.
    pub start: f64,
    /// End time of this period.
    pub end: f64,
    /// The ids of the loops that led (`dominant_loop_count` of them).
    pub dominant_loops: *mut *mut c_char,
    pub dominant_loop_count: usize,
    /// Their share together, over the period.
    pub combined_score: f64,
    /// Its place in the partitions of the same result, or -1 for a loop that is in
    /// none.
    pub partition: i32,
    /// Which loop led in which elements of an array, such as "r1 in north; b2 in
    /// south", where they go their own way and were not led by the same one: those
    /// above are then what leads on average, which may be true of none. Null
    /// otherwise.
    pub elements_differ: *mut c_char,
}
