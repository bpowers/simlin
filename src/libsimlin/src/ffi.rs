// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! FFI type definitions for cbindgen

use std::os::raw::c_char;

/// Opaque project structure
#[repr(C)]
#[allow(dead_code)]
pub struct SimlinProject {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque simulation structure  
#[repr(C)]
#[allow(dead_code)]
pub struct SimlinSim {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque model structure
#[repr(C)]
#[allow(dead_code)]
pub struct SimlinModel {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque error structure returned by the API
#[repr(C)]
#[allow(dead_code)]
pub struct SimlinError {
    _private: [u8; 0],
    _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
}

/// Opaque standalone results structure (e.g. an imported VDF file)
#[repr(C)]
#[allow(dead_code)]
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
/// `SimlinLoop.polarity_confidence` / `SimlinDiscoveredLoop.polarity_confidence`
/// carries the `[0.0, 1.0]` confidence ratio behind the classification.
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

/// What `simlin_sim_get_ltm_mode` says of a simulation: whether its loops were
/// asked for when it was made, and have scores. `Discovery` is never given: a
/// list of loops says itself whether it is all of them (`SimlinLoops::complete`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimlinLtmMode {
    Disabled = 0,
    Exhaustive = 1,
    Discovery = 2,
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

/// A single feedback loop
#[repr(C)]
pub struct SimlinLoop {
    pub id: *mut c_char,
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
}

/// List of loops returned by analysis
#[repr(C)]
pub struct SimlinLoops {
    pub loops: *mut SimlinLoop,
    pub count: usize,
    /// The partitions that the loops are in, in the order the loops first come to
    /// them.
    pub partitions: *mut SimlinDiscoveredPartition,
    pub partition_count: usize,
    /// Which loops led and when, partition by partition: none for the loops of a
    /// model that was not run, nor in a partition where elements of an array meet
    /// in a total.
    pub periods: *mut SimlinDominantPeriod,
    pub period_count: usize,
    /// Whether these are all the loops there are: of the run those that acted, and
    /// of a model those that its equations make. Where they are not, there were
    /// too many to look at, and these are the strongest that were found of a run
    /// or the shortest of a model.
    pub complete: bool,
}

/// What a variable has on another, through all the ways that it has: what a model
/// keeps inside itself, as a delay does, is no variable of it.
#[repr(C)]
pub struct SimlinLink {
    pub from: *mut c_char,
    pub to: *mut c_char,
    pub polarity: SimlinLinkPolarity,
    /// How much of the change of `to` the link made at each saved step
    /// (`score_len` of them), or NULL where nothing was run. It is over the change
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
}

/// A loop of a run, with its share of what went on at every saved step.
#[repr(C)]
pub struct SimlinDiscoveredLoop {
    /// `r1`, `b2`, `u3`, or `r1[north]` for the loop of one element of an array
    /// (`simlin_analyze_get_loops`).
    pub id: *mut c_char,
    /// The variables around the loop, each once (`var_count` of them), with their
    /// elements.
    pub variables: *mut *mut c_char,
    pub var_count: usize,
    pub polarity: SimlinLoopPolarity,
    /// The loop's share of all that the loops of its partition did at each saved
    /// step (`importance_len` of them), from -1 to 1: below zero where it
    /// counteracted change, and zero where it did nothing.
    pub importance: *mut f64,
    pub importance_len: usize,
    /// The name that the model gives the loop (`SetLoopName`), or NULL.
    pub name: *mut c_char,
    /// Its place in `SimlinDiscoveryResult.partitions`, or -1 for a loop that
    /// passes no stock of the model.
    pub partition: i32,
    /// How much of what the loop did was of one sign, from 0 to 1.
    pub polarity_confidence: f64,
}

/// Stocks that feed each other. A loop's share is of what went on in its own
/// partition, so only the loops of one partition compare.
#[repr(C)]
pub struct SimlinDiscoveredPartition {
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
}

/// The loops of one run of a model, when each led, and whether they are all of
/// them.
#[repr(C)]
pub struct SimlinDiscoveryResult {
    pub loops: *mut SimlinDiscoveredLoop,
    pub loop_count: usize,
    pub periods: *mut SimlinDominantPeriod,
    pub period_count: usize,
    /// The partitions that the loops are in, in the order the loops first come to
    /// them.
    pub partitions: *mut SimlinDiscoveredPartition,
    pub partition_count: usize,
    /// Whether the search was cut short, by `budget_ms` or by the engine's own
    /// bounds: `loops` is then the strongest of those that were seen.
    pub truncated: bool,
    /// Always false: `truncated` says all there is to say.
    pub agg_recovery_truncated: bool,
    /// Whether every loop that acted in the run was seen, so that one that is not
    /// listed did not matter: `loops` leaves out those that were never a
    /// thousandth of what went on in their partition, and what is over a cap. False
    /// where there is an `analysis_error`.
    pub enumeration_complete: bool,
    /// How many loops were a thousandth of what went on in their partition at some
    /// step: more than `loop_count` where the cap left some out.
    pub retained_loops: usize,
    /// How many loops acted in the run at all, or -1 where `enumeration_complete`
    /// is false.
    pub universe_loops: i64,
    /// Why there are no loops, where the model does not compile or does not run, or
    /// NULL. Look at it first: every other field is then empty.
    pub analysis_error: *mut c_char,
}
