// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! C FFI library wrapping simlin-engine.
//!
//! This crate exposes the simulation engine to C, Go, and WASM consumers
//! through a set of `extern "C"` functions.  The public surface is split
//! across several focused modules:
//!
//! | Module          | Responsibility                                      |
//! |-----------------|-----------------------------------------------------|
//! | `memory`        | `simlin_malloc`, `simlin_free`, `simlin_free_string` |
//! | `error_api`     | Error inspection helpers (code, message, details)   |
//! | `project`       | Project lifecycle (open, ref/unref, query models)   |
//! | `model`         | Model queries (variables, links, LaTeX equations)   |
//! | `simulation`    | Simulation lifecycle (create, run, set values, reset) |
//! | `results`       | Standalone results handles (Vensim VDF import)      |
//! | `serialization` | Serialize to protobuf, JSON, XMILE, MDL, SVG        |
//! | `analysis`      | Feedback-loop / causal-link analysis, LTM scores    |
//! | `patch`         | JSON patch application and error collection          |
//! | `tools`         | The agent tool catalog and tool sessions             |
//! | `lock_order`    | The crate's lock order, checked where a lock is taken |
//!
//! Shared types (enums, structs, helpers) live here in `lib.rs` and are
//! imported by the modules via `crate::`.

// The Rust global allocator, chosen per target. The engine compile path is
// allocation-heavy (tens of millions of small, short-lived allocations on a
// large model; see docs/design/engine-performance.md), so allocator speed is a
// first-order term in compile time. This is independent of the
// `simlin_malloc`/`simlin_free` cross-boundary helpers in `memory`.
//
// Native consumers of this cdylib/staticlib (pysimlin via cffi, C/C++ FFI) opt
// into mimalloc with the `mimalloc` feature: it roughly halves allocator time
// vs the system malloc. mimalloc is C and is cfg'd off for wasm32 so that the
// feature can never declare a second global allocator alongside the wasm one.
#[cfg(all(feature = "mimalloc", not(target_arch = "wasm32")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// The wasm32 bundle uses wasmalloc, a pure-Rust single-threaded implementation
// of mimalloc's design (https://github.com/bpowers/wasmalloc), in place of the
// dlmalloc port std installs on wasm32-unknown-unknown. It is unconditional
// rather than a feature because both artifacts src/engine/build.sh produces
// (the full Node bundle and the --no-default-features browser bundle) are the
// same single-threaded target, which is the one thing wasmalloc requires (it
// refuses to build with the `atomics` target feature). Link-time optimization
// matters here: wasmalloc's fast paths are `#[inline]` and only specialise per
// call site when LLVM can see them across the crate boundary, which is why
// src/engine/build.sh builds the bundle as a cdylib alone (cargo passes
// `-C lto` only for a target whose every crate type allows it, and this
// crate's rlib does not).
//
// Measured with src/engine/bench/clearn-alloc.mjs on C-LEARN v77 with LTM
// (node 22 and 24, at `opt-level = "z"` without LTO): the salsa compile, ~34M
// mostly sub-128-byte allocations, takes 0.72-0.75x the time it takes on
// dlmalloc, dispose 0.52x, the allocation-free run is unchanged, and the whole
// open-compile-run pipeline 0.83-0.85x. The costs are +5% peak `memory.size`
// (wasmalloc keeps at least one 64 KiB page per size class in use) and about
// 9 KiB of optimized bundle. `allocator` has what is added to it.
#[cfg(target_arch = "wasm32")]
mod allocator;
#[cfg(target_arch = "wasm32")]
#[global_allocator]
static GLOBAL: allocator::Allocator = allocator::Allocator::new();

use anyhow::{Error as AnyError, Result};
use std::collections::HashMap;
use std::ffi::CString;
use std::os::raw::c_char;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

use simlin_engine::simulation::Compilation;

#[cfg(test)]
use simlin_formats::buffa::Message;
#[cfg(test)]
use simlin_formats::serde as engine_serde;
#[cfg(test)]
use std::ffi::CStr;

// ── internal modules ───────────────────────────────────────────────────
mod ffi;
mod ffi_error;

mod analysis;
mod contents;
mod editing;
mod error_api;
/// cbindgen:ignore
#[cfg(target_arch = "wasm32")]
mod generated;
mod layout;
pub mod lock_order;
mod memory;
mod model;
mod panic_hook;
mod patch;
pub mod project;
mod results;
mod serialization;
mod simulation;
#[cfg(feature = "agent_tools")]
mod tools;

// ── re-exports ─────────────────────────────────────────────────────────
// Re-export every `#[no_mangle] pub extern "C"` function so that the
// final cdylib / staticlib symbol table is complete, and so that
// `use super::*;` in the test module keeps working.

pub use analysis::*;
pub use contents::ProjectContents;
pub use editing::*;
pub use error_api::*;
#[cfg(target_arch = "wasm32")]
pub use generated::*;
pub use layout::*;
pub use memory::*;
pub use model::*;
pub use panic_hook::*;
pub use patch::{simlin_project_apply_patch, simlin_project_apply_patch_reporting};
pub use project::*;
pub use results::*;
pub use serialization::*;
pub use simulation::*;
#[cfg(feature = "agent_tools")]
pub use tools::*;

use contents::ModelReads;
pub use ffi::{
    SimlinDominantPeriod, SimlinJsonFormat, SimlinLink, SimlinLinkPolarity, SimlinLinks,
    SimlinLoop, SimlinLoopPolarity, SimlinLoops, SimlinPartition, SimlinSaveFormat,
};
pub use ffi_error::{ErrorDetail as ErrorDetailData, FfiError, SimlinError};
use lock_order::{OrderedMutex, Rank};

// ── shared types ───────────────────────────────────────────────────────

/// Error codes for the C API
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimlinErrorCode {
    /// Success - no error
    NoError = 0,
    DoesNotExist = 1,
    XmlDeserialization = 2,
    VensimConversion = 3,
    ProtobufDecode = 4,
    InvalidToken = 5,
    UnrecognizedEof = 6,
    UnrecognizedToken = 7,
    ExtraToken = 8,
    UnclosedComment = 9,
    UnclosedQuotedIdent = 10,
    ExpectedNumber = 11,
    UnknownBuiltin = 12,
    BadBuiltinArgs = 13,
    EmptyEquation = 14,
    BadModuleInputDst = 15,
    BadModuleInputSrc = 16,
    NotSimulatable = 17,
    BadTable = 18,
    BadSimSpecs = 19,
    NoAbsoluteReferences = 20,
    CircularDependency = 21,
    ArraysNotImplemented = 22,
    MultiDimensionalArraysNotImplemented = 23,
    BadDimensionName = 24,
    BadModelName = 25,
    MismatchedDimensions = 26,
    ArrayReferenceNeedsExplicitSubscripts = 27,
    DuplicateVariable = 28,
    UnknownDependency = 29,
    VariablesHaveErrors = 30,
    UnitDefinitionErrors = 31,
    Generic = 32,
    UnitMismatch = 33,
    BadOverride = 34,
    // Unit-definition parse errors (appended additively; the C ABI requires
    // existing discriminants stay stable). These carry the same meaning as
    // the engine `ErrorCode` variants of the same name, so GUI consumers can
    // show a precise reason for a malformed units string instead of Generic.
    NoAppInUnits = 35,
    NoSubscriptInUnits = 36,
    NoIfInUnits = 37,
    NoUnaryOpInUnits = 38,
    BadBinaryOpInUnits = 39,
    NoConstInUnits = 40,
    ExpectedInteger = 41,
    ExpectedIntegerOne = 42,
    DuplicateUnit = 43,
    ExpectedModule = 44,
    ExpectedIdent = 45,
    /// The entry point stopped for an edit that was waiting for it and kept
    /// nothing: made again once the edit is made, it answers. A host's read of a
    /// tool session's run (`simlin_tool_session_get_run`) reports it, where no
    /// such run is `DoesNotExist`.
    Interrupted = 46,
    /// A run that began cannot go on from the time it has come to, which the
    /// message says. `simlin_sim_get_stepcount` and `simlin_sim_get_series` have
    /// the rows up to then.
    RunStopped = 47,
}

impl TryFrom<u32> for SimlinErrorCode {
    type Error = ();

    fn try_from(value: u32) -> std::result::Result<Self, Self::Error> {
        match value {
            0 => Ok(SimlinErrorCode::NoError),
            1 => Ok(SimlinErrorCode::DoesNotExist),
            2 => Ok(SimlinErrorCode::XmlDeserialization),
            3 => Ok(SimlinErrorCode::VensimConversion),
            4 => Ok(SimlinErrorCode::ProtobufDecode),
            5 => Ok(SimlinErrorCode::InvalidToken),
            6 => Ok(SimlinErrorCode::UnrecognizedEof),
            7 => Ok(SimlinErrorCode::UnrecognizedToken),
            8 => Ok(SimlinErrorCode::ExtraToken),
            9 => Ok(SimlinErrorCode::UnclosedComment),
            10 => Ok(SimlinErrorCode::UnclosedQuotedIdent),
            11 => Ok(SimlinErrorCode::ExpectedNumber),
            12 => Ok(SimlinErrorCode::UnknownBuiltin),
            13 => Ok(SimlinErrorCode::BadBuiltinArgs),
            14 => Ok(SimlinErrorCode::EmptyEquation),
            15 => Ok(SimlinErrorCode::BadModuleInputDst),
            16 => Ok(SimlinErrorCode::BadModuleInputSrc),
            17 => Ok(SimlinErrorCode::NotSimulatable),
            18 => Ok(SimlinErrorCode::BadTable),
            19 => Ok(SimlinErrorCode::BadSimSpecs),
            20 => Ok(SimlinErrorCode::NoAbsoluteReferences),
            21 => Ok(SimlinErrorCode::CircularDependency),
            22 => Ok(SimlinErrorCode::ArraysNotImplemented),
            23 => Ok(SimlinErrorCode::MultiDimensionalArraysNotImplemented),
            24 => Ok(SimlinErrorCode::BadDimensionName),
            25 => Ok(SimlinErrorCode::BadModelName),
            26 => Ok(SimlinErrorCode::MismatchedDimensions),
            27 => Ok(SimlinErrorCode::ArrayReferenceNeedsExplicitSubscripts),
            28 => Ok(SimlinErrorCode::DuplicateVariable),
            29 => Ok(SimlinErrorCode::UnknownDependency),
            30 => Ok(SimlinErrorCode::VariablesHaveErrors),
            31 => Ok(SimlinErrorCode::UnitDefinitionErrors),
            32 => Ok(SimlinErrorCode::Generic),
            33 => Ok(SimlinErrorCode::UnitMismatch),
            34 => Ok(SimlinErrorCode::BadOverride),
            35 => Ok(SimlinErrorCode::NoAppInUnits),
            36 => Ok(SimlinErrorCode::NoSubscriptInUnits),
            37 => Ok(SimlinErrorCode::NoIfInUnits),
            38 => Ok(SimlinErrorCode::NoUnaryOpInUnits),
            39 => Ok(SimlinErrorCode::BadBinaryOpInUnits),
            40 => Ok(SimlinErrorCode::NoConstInUnits),
            41 => Ok(SimlinErrorCode::ExpectedInteger),
            42 => Ok(SimlinErrorCode::ExpectedIntegerOne),
            43 => Ok(SimlinErrorCode::DuplicateUnit),
            44 => Ok(SimlinErrorCode::ExpectedModule),
            45 => Ok(SimlinErrorCode::ExpectedIdent),
            46 => Ok(SimlinErrorCode::Interrupted),
            47 => Ok(SimlinErrorCode::RunStopped),
            _ => Err(()),
        }
    }
}

impl From<simlin_base::ErrorCode> for SimlinErrorCode {
    fn from(code: simlin_base::ErrorCode) -> Self {
        match code {
            simlin_base::ErrorCode::NoError => SimlinErrorCode::NoError,
            simlin_base::ErrorCode::DoesNotExist => SimlinErrorCode::DoesNotExist,
            simlin_base::ErrorCode::XmlDeserialization => SimlinErrorCode::XmlDeserialization,
            simlin_base::ErrorCode::VensimConversion => SimlinErrorCode::VensimConversion,
            simlin_base::ErrorCode::ProtobufDecode => SimlinErrorCode::ProtobufDecode,
            simlin_base::ErrorCode::InvalidToken => SimlinErrorCode::InvalidToken,
            simlin_base::ErrorCode::UnrecognizedEof => SimlinErrorCode::UnrecognizedEof,
            simlin_base::ErrorCode::UnrecognizedToken => SimlinErrorCode::UnrecognizedToken,
            simlin_base::ErrorCode::ExtraToken => SimlinErrorCode::ExtraToken,
            simlin_base::ErrorCode::UnclosedComment => SimlinErrorCode::UnclosedComment,
            simlin_base::ErrorCode::UnclosedQuotedIdent => SimlinErrorCode::UnclosedQuotedIdent,
            simlin_base::ErrorCode::ExpectedNumber => SimlinErrorCode::ExpectedNumber,
            simlin_base::ErrorCode::UnknownBuiltin => SimlinErrorCode::UnknownBuiltin,
            simlin_base::ErrorCode::BadBuiltinArgs => SimlinErrorCode::BadBuiltinArgs,
            simlin_base::ErrorCode::EmptyEquation => SimlinErrorCode::EmptyEquation,
            simlin_base::ErrorCode::BadModuleInputDst => SimlinErrorCode::BadModuleInputDst,
            simlin_base::ErrorCode::BadModuleInputSrc => SimlinErrorCode::BadModuleInputSrc,
            simlin_base::ErrorCode::NotSimulatable => SimlinErrorCode::NotSimulatable,
            simlin_base::ErrorCode::BadTable => SimlinErrorCode::BadTable,
            simlin_base::ErrorCode::BadSimSpecs => SimlinErrorCode::BadSimSpecs,
            simlin_base::ErrorCode::NoAbsoluteReferences => SimlinErrorCode::NoAbsoluteReferences,
            simlin_base::ErrorCode::CircularDependency => SimlinErrorCode::CircularDependency,
            simlin_base::ErrorCode::ArraysNotImplemented => SimlinErrorCode::ArraysNotImplemented,
            simlin_base::ErrorCode::MultiDimensionalArraysNotImplemented => {
                SimlinErrorCode::MultiDimensionalArraysNotImplemented
            }
            simlin_base::ErrorCode::BadDimensionName => SimlinErrorCode::BadDimensionName,
            simlin_base::ErrorCode::BadModelName => SimlinErrorCode::BadModelName,
            simlin_base::ErrorCode::MismatchedDimensions => SimlinErrorCode::MismatchedDimensions,
            simlin_base::ErrorCode::ArrayReferenceNeedsExplicitSubscripts => {
                SimlinErrorCode::ArrayReferenceNeedsExplicitSubscripts
            }
            simlin_base::ErrorCode::DuplicateVariable => SimlinErrorCode::DuplicateVariable,
            // A duplicate macro name / macro-vs-model name collision is, at
            // the FFI granularity, the same user-facing failure as a
            // duplicate variable (a name defined twice). The precise
            // `duplicate_macro_name` distinction is preserved in the
            // engine-level `ErrorCode` and the error's `details` message;
            // collapsing here avoids a gratuitous C-ABI enum addition.
            simlin_base::ErrorCode::DuplicateMacroName => SimlinErrorCode::DuplicateVariable,
            simlin_base::ErrorCode::UnknownDependency => SimlinErrorCode::UnknownDependency,
            simlin_base::ErrorCode::VariablesHaveErrors => SimlinErrorCode::VariablesHaveErrors,
            simlin_base::ErrorCode::UnitDefinitionErrors => SimlinErrorCode::UnitDefinitionErrors,
            simlin_base::ErrorCode::Generic => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::NoAppInUnits => SimlinErrorCode::NoAppInUnits,
            simlin_base::ErrorCode::NoSubscriptInUnits => SimlinErrorCode::NoSubscriptInUnits,
            simlin_base::ErrorCode::NoIfInUnits => SimlinErrorCode::NoIfInUnits,
            simlin_base::ErrorCode::NoUnaryOpInUnits => SimlinErrorCode::NoUnaryOpInUnits,
            simlin_base::ErrorCode::BadBinaryOpInUnits => SimlinErrorCode::BadBinaryOpInUnits,
            simlin_base::ErrorCode::NoConstInUnits => SimlinErrorCode::NoConstInUnits,
            simlin_base::ErrorCode::ExpectedInteger => SimlinErrorCode::ExpectedInteger,
            simlin_base::ErrorCode::ExpectedIntegerOne => SimlinErrorCode::ExpectedIntegerOne,
            simlin_base::ErrorCode::DuplicateUnit => SimlinErrorCode::DuplicateUnit,
            simlin_base::ErrorCode::ExpectedModule => SimlinErrorCode::ExpectedModule,
            simlin_base::ErrorCode::ExpectedIdent => SimlinErrorCode::ExpectedIdent,
            simlin_base::ErrorCode::UnitMismatch => SimlinErrorCode::UnitMismatch,
            simlin_base::ErrorCode::TodoWildcard => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::TodoStarRange => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::TodoRange => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::TodoArrayBuiltin => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::CantSubscriptScalar => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::DimensionInScalarContext => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::BadOverride => SimlinErrorCode::BadOverride,
            simlin_base::ErrorCode::UnsupportedForSerialization => SimlinErrorCode::Generic,
            // A bare reference to a lookup table (used as a value without an
            // argument) is, at the FFI granularity, a generic model error; the
            // precise distinction is preserved in the engine-level `ErrorCode`
            // and the error's `details` message (issue #606).
            simlin_base::ErrorCode::LookupReferencedWithoutArgument => SimlinErrorCode::Generic,
            // Conveyor diagnostics collapse to the wire Generic code (the wire
            // enum deliberately does not track the engine's growing tail).
            simlin_base::ErrorCode::ConveyorWithoutOutflow => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorNonEulerMethod => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorQueueUpstreamNotDiscrete => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorTransitNotPositive => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorTransitTooLong => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorTransitNotDtMultiple => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorLeakFractionsExceedOne => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorLeakFractionOutsideRange => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorLtmDegraded => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorDrivenFlowRead => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorNotExpanded => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorSpreadflowUnsupported => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorArrayedDimensionUnresolved => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorContainerAccessUnsupported => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueNotExpanded => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueNonEulerMethod => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueDrivenFlowRead => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueOverflowNotOnQueue => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueLtmDegraded => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::RepeatedStockFlow => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorInSubmodelUnsupported => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueInSubmodelUnsupported => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::QueueSecondaryOutflowToConveyor => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorMultipleNonLeakOutflows => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::StockBothConveyorAndQueue => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::ConveyorInitListUnsupported => SimlinErrorCode::Generic,
            // Unknown-element-subscript advisories likewise collapse to the
            // wire Generic code; the specific engine code and the message
            // carry the detail (GH #905).
            simlin_base::ErrorCode::UnknownElementSubscript => SimlinErrorCode::Generic,
            // A macro body instantiating a module likewise collapses to the wire
            // Generic code; the engine code and the message carry the detail.
            simlin_base::ErrorCode::MacroContainsModule => SimlinErrorCode::Generic,
            // An unfilled equation (a variable whose equation is nothing but the
            // NaN literal) likewise collapses to the wire Generic code; the
            // message names the variable, which is the whole point of it.
            simlin_base::ErrorCode::UnfilledEquation => SimlinErrorCode::Generic,
            // A declared element with no equation likewise collapses to the
            // wire Generic code; the message names the variable and elements.
            simlin_base::ErrorCode::MissingElementEquation => SimlinErrorCode::Generic,
            // A save step off the step grid likewise collapses to the wire
            // Generic code; the message says what the saved rows are.
            simlin_base::ErrorCode::SaveStepOffTheStepGrid => SimlinErrorCode::Generic,
            simlin_base::ErrorCode::NotSimulated => SimlinErrorCode::NotSimulatable,
            simlin_base::ErrorCode::RunStopped => SimlinErrorCode::RunStopped,
            simlin_base::ErrorCode::SubscriptOutOfRange => SimlinErrorCode::Generic,
        }
    }
}

/// Error kind categorizing where in the project the error originates.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimlinErrorKind {
    Project = 0,
    Model = 1,
    #[default]
    Variable = 2,
    Units = 3,
    Simulation = 4,
}

/// Unit error kind for distinguishing types of unit-related errors.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimlinUnitErrorKind {
    /// Not a unit error
    #[default]
    NotApplicable = 0,
    /// Syntax error in unit string definition
    Definition = 1,
    /// Dimensional analysis mismatch
    Consistency = 2,
    /// Inference error spanning multiple variables
    Inference = 3,
}

/// Severity of an error detail. Distinguishes hard errors (the model cannot be
/// simulated, or a value is wrong) from advisory warnings (the model is still
/// usable, e.g. the LTM auto-flip-to-discovery advisory). Defaults to `Error`
/// so the common case (compile/parse/unit errors) keeps its meaning; the LTM
/// diagnostic pipeline marks its advisories `Warning` so callers (pysimlin's
/// `check()`, the TS engine) can present them without claiming the model is
/// broken.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimlinErrorSeverity {
    #[default]
    Error = 0,
    Warning = 1,
}

/// For a detail about a subscript that runs off a dimension, which end it
/// runs off: before the first element, or past the last. `None` for every
/// other detail. With `SimlinErrorDetail::read_past_dimension` and
/// `element_name`, a host says the problem in its model's own words ("there
/// is no Age before Young") rather than repeating `details`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimlinReadPast {
    #[default]
    None = 0,
    BeforeFirst = 1,
    AfterLast = 2,
}

impl From<simlin_engine::db::DiagnosticSeverity> for SimlinErrorSeverity {
    fn from(severity: simlin_engine::db::DiagnosticSeverity) -> Self {
        match severity {
            simlin_engine::db::DiagnosticSeverity::Error => SimlinErrorSeverity::Error,
            simlin_engine::db::DiagnosticSeverity::Warning => SimlinErrorSeverity::Warning,
        }
    }
}

/// Error detail structure containing contextual information for failures.
#[repr(C)]
pub struct SimlinErrorDetail {
    pub code: SimlinErrorCode,
    pub message: *const c_char,
    pub model_name: *const c_char,
    pub variable_name: *const c_char,
    pub start_offset: u16,
    pub end_offset: u16,
    pub kind: SimlinErrorKind,
    pub unit_error_kind: SimlinUnitErrorKind,
    pub severity: SimlinErrorSeverity,
    /// The bare human-readable reason without the source snippet or the
    /// model/variable summary line that `message` carries (e.g. "the equation
    /// computes to units 'people', but the variable's specified units are
    /// 'person'"), and without the code's name. Never NULL on a detail
    /// libsimlin reports: when the raising site wrote no reason of its own (a
    /// parse error, whose reason `message` shows as a snippet), it says what
    /// the code means. Appended additively: existing field offsets are
    /// unchanged.
    pub details: *const c_char,
    /// The element of an arrayed variable the detail is about, as its
    /// canonical key (`young`; `nyc,young` for an element of two
    /// dimensions), or NULL when it is about the variable as a whole. When
    /// the element has an equation of its own, `start_offset..end_offset`
    /// index that equation's text; otherwise they index the equation every
    /// element follows. Appended additively: existing field offsets are
    /// unchanged.
    pub element_name: *const c_char,
    /// For a subscript that runs off a dimension, the dimension, by its
    /// canonical name; NULL for every other detail. Appended additively.
    pub read_past_dimension: *const c_char,
    /// Which end of `read_past_dimension` the subscript runs off;
    /// `SIMLIN_READ_PAST_NONE` for every other detail. Appended additively.
    pub read_past: SimlinReadPast,
    /// For a reference whose dimensions disagree with those of the variable
    /// reading it (`SIMLIN_ERROR_CODE_MISMATCHED_DIMENSIONS`), the variable
    /// the reference reads, by its canonical name; NULL for every other
    /// detail. `variable_name` is the reader, and `start_offset..end_offset`
    /// the reference in its equation (both 0 for a read no equation spells:
    /// a stock's flow, a module's input). Appended additively.
    pub mismatched_read_variable: *const c_char,
    /// The read variable's dimensions the reader has no element of, by their
    /// canonical names, comma-separated as `element_name` is: what splitting
    /// the reader would give it, or what reading one value from the variable
    /// would remove. NULL when the reference instead subscripts the variable
    /// on more dimensions than it has, and for every other detail. Appended
    /// additively.
    pub mismatched_read_dimensions: *const c_char,
}

/// Opaque project structure
pub struct SimlinProject {
    /// The datamodel, with the indexes derived from it, which any mutable
    /// borrow of the datamodel drops (`ProjectContents`). What only reads them
    /// locks this to share them and no longer, so whatever is worked out from them
    /// -- a run, the loops, what is wrong with the model -- keeps no one waiting,
    /// and an edit that lands meanwhile leaves it the contents it has.
    pub datamodel: OrderedMutex<ProjectContents>,
    /// Whether anyone asked for the loops or the links of a run of this project. A name
    /// that is of no loop is then told of (`simlin_project_get_errors`): whoever never
    /// asks is not kept waiting for a search.
    pub(crate) loops_requested: AtomicBool,
    /// The generated code of the last model that some was made for (`generated`).
    #[cfg(target_arch = "wasm32")]
    pub(crate) generated: std::sync::Mutex<Option<Arc<simlin_engine::simulation::wasm::Generated>>>,
    pub ref_count: AtomicUsize,
}

impl SimlinProject {
    /// A project holding `datamodel`, with nothing worked out from it yet: the one
    /// constructor every open function shares.
    pub(crate) fn new(datamodel: simlin_base::datamodel::Project) -> SimlinProject {
        SimlinProject {
            datamodel: OrderedMutex::new(Rank::Contents, ProjectContents::new(datamodel)),
            loops_requested: AtomicBool::new(false),
            #[cfg(target_arch = "wasm32")]
            generated: Default::default(),
            ref_count: AtomicUsize::new(1),
        }
    }

    /// What the model `model_name` comes to and what there is to say of the
    /// project, with the contents that it is of ([`Self::compilation_of`]).
    pub(crate) fn compilation(
        &self,
        model_name: &str,
    ) -> (Arc<simlin_base::datamodel::Project>, Compilation) {
        let contents = self.datamodel.lock().unwrap().shared();
        let made = self.compilation_of(&contents, model_name);
        (contents, made)
    }

    /// What the model `model_name` of `contents` comes to: compiled once for as
    /// long as they are the project's. No one waits for the compile, which has no
    /// lock; two callers that ask at one time may both compile.
    pub(crate) fn compilation_of(
        &self,
        contents: &Arc<simlin_base::datamodel::Project>,
        model_name: &str,
    ) -> Compilation {
        let locked = self.datamodel.lock().unwrap();
        let kept = locked
            .compilation(model_name)
            .filter(|_| locked.holds(contents))
            .cloned();
        drop(locked);
        kept.unwrap_or_else(|| {
            let made = Compilation::new(contents, model_name);
            let mut locked = self.datamodel.lock().unwrap();
            locked.keep_compilation(contents, model_name, made.clone());
            made
        })
    }

    /// What each variable of the model `model_name` reads, worked out once for as
    /// long as the contents stay the same; `None` for a model there is none of.
    pub(crate) fn reads(&self, model_name: &str) -> Option<ModelReads> {
        let locked = self.datamodel.lock().unwrap();
        if let Some(kept) = locked.reads(model_name) {
            return Some(kept);
        }
        let contents = locked.shared();
        drop(locked);
        let reads = Arc::new(simlin_engine::simulation::reads(&contents, model_name)?);
        let mut locked = self.datamodel.lock().unwrap();
        locked.keep_reads(&contents, model_name, &reads);
        Some(reads)
    }
}

/// Opaque model structure
pub struct SimlinModel {
    pub(crate) project: *const SimlinProject,
    pub model_name: Arc<String>,
    pub ref_count: AtomicUsize,
}

/// Internal state for SimlinSim
pub(crate) struct SimState {
    /// The model compiled to run, which outlives any one run of it: `reset`
    /// makes a run of this same one, and it says what may be set while there is
    /// no run. `None` where the model does not compile.
    pub(crate) simulation: Option<simlin_engine::simulation::Simulation>,
    /// The run under way. `run_to_end` turns it into `results`.
    pub(crate) run: Option<simlin_engine::simulation::Run>,
    /// Why there is no run to be had, for the calls that need one: they say
    /// this rather than that there is none.
    pub(crate) run_error: Option<simlin_base::Error>,
    pub(crate) results: Option<simlin_base::Results>,
    /// The values set, by column. They outlive a run, and are set again in the
    /// one that a reset makes.
    pub(crate) overrides: HashMap<usize, f64>,
    /// What `results` were made from, which is what their loops are worked out
    /// from.
    pub(crate) history: Option<simlin_engine::loops::History>,
    /// The loops of what was run so far, once someone asked for them. Whatever
    /// moves the run or sets a value drops them.
    pub(crate) loops: Option<Arc<simlin_engine::loops::LoopAnalysis>>,
}

impl SimState {
    /// Whether a column may be given another value
    /// (`Simulation::is_settable`): the gate of `Run::set_value`, for a sim
    /// whose run is over. `false` with nothing compiled.
    pub(crate) fn is_settable(&self, column: usize) -> bool {
        let simulation = self.simulation.as_ref();
        simulation.is_some_and(|simulation| simulation.is_settable(column))
    }

    /// Whether anything was run since the start or the last reset.
    pub(crate) fn has_run(&self) -> bool {
        self.results.is_some() || self.run.as_ref().is_some_and(|run| run.rows() > 0)
    }

    /// What the run so far was made from, to ask for its loops.
    pub(crate) fn history(&self) -> Option<simlin_engine::loops::History> {
        match &self.run {
            Some(run) => run.history(),
            None => self.history.clone(),
        }
    }
}

/// Opaque simulation structure
pub struct SimlinSim {
    pub(crate) model: *const SimlinModel,
    pub(crate) state: OrderedMutex<SimState>,
    pub ref_count: AtomicUsize,
}

/// Opaque standalone results structure.
///
/// A named-time-series table (an `simlin_base::Results`) that is not tied to any
/// project/model/sim. Produced today by `simlin_results_open_vdf` (Vensim VDF
/// import). The table is immutable after construction, so the accessors need
/// no lock -- only the refcount is shared mutable state.
pub struct SimlinResults {
    pub(crate) results: simlin_base::Results,
    pub ref_count: AtomicUsize,
}

// ── shared helpers (pub(crate)) ────────────────────────────────────────

pub(crate) fn clear_out_error(out_error: *mut *mut SimlinError) {
    if out_error.is_null() {
        return;
    }
    unsafe {
        *out_error = ptr::null_mut();
    }
}

pub(crate) fn store_error(out_error: *mut *mut SimlinError, error: SimlinError) {
    if out_error.is_null() {
        return;
    }
    unsafe {
        *out_error = error.into_raw();
    }
}

pub(crate) fn store_ffi_error(out_error: *mut *mut SimlinError, error: FfiError) {
    store_error(out_error, error.into_simlin_error());
}

pub(crate) fn error_from_anyhow(err: AnyError) -> SimlinError {
    if let Some(ffi_error) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<FfiError>())
    {
        return ffi_error.clone().into_simlin_error();
    }

    let mut error = SimlinError::new(SimlinErrorCode::Generic);
    error.set_message(Some(err.to_string()));
    error
}

pub(crate) fn store_anyhow_error(out_error: *mut *mut SimlinError, err: AnyError) {
    store_error(out_error, error_from_anyhow(err));
}

/// Allocate an FFI output buffer and copy `bytes` into it.
///
/// On success, writes the buffer pointer and length to `out_buffer`/`out_len`
/// and returns `true`. On allocation failure, stores an error and returns `false`.
///
/// # Safety
/// `out_buffer` and `out_len` must be valid, non-null pointers.
pub(crate) unsafe fn write_bytes_to_ffi_output(
    bytes: &[u8],
    out_buffer: *mut *mut u8,
    out_len: *mut usize,
    out_error: *mut *mut SimlinError,
    context: &str,
) -> bool {
    let len = bytes.len();
    let buf = memory::simlin_malloc(len);
    if buf.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message(format!("allocation failed while serializing {context}")),
        );
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, len);
    *out_buffer = buf;
    *out_len = len;
    true
}

pub(crate) unsafe fn drop_c_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

pub(crate) unsafe fn drop_c_string_array(ptr: *mut *mut c_char, count: usize) {
    if ptr.is_null() || count == 0 {
        return;
    }
    let vars = std::slice::from_raw_parts_mut(ptr, count);
    for var in vars {
        drop_c_string(*var);
    }
    let _ = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, count));
}

pub(crate) unsafe fn drop_f64_array(ptr: *mut f64, count: usize) {
    if ptr.is_null() || count == 0 {
        return;
    }
    let _ = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, count));
}

pub(crate) unsafe fn drop_loop(loop_item: SimlinLoop) {
    drop_c_string(loop_item.id);
    drop_c_string_array(loop_item.variables, loop_item.var_count);
    drop_c_string(loop_item.name);
    drop_f64_array(loop_item.score, loop_item.score_len);
    drop_f64_array(loop_item.relative_score, loop_item.relative_score_len);
    drop_c_string(loop_item.not_scored);
}

pub(crate) unsafe fn drop_link(link: &mut SimlinLink) {
    drop_c_string(link.from);
    drop_c_string(link.to);
    drop_f64_array(link.score, link.score_len);
    drop_f64_array(link.relative_score, link.relative_score_len);
}

pub(crate) unsafe fn drop_partition(partition: &mut ffi::SimlinPartition) {
    drop_c_string_array(partition.stocks, partition.stock_count);
}

pub(crate) fn build_simlin_error(
    code: SimlinErrorCode,
    details: &[ErrorDetailData],
) -> SimlinError {
    let mut error = SimlinError::new(code);

    // The top-level message is the first detail's message; with none, the
    // first detail's reason, then the code's wire name (`simlin_error_str`).
    let message = details
        .iter()
        .find_map(|d| d.message.clone())
        .or_else(|| details.iter().find_map(|d| d.details.clone()))
        .unwrap_or_else(|| {
            // SAFETY: `simlin_error_str` returns a pointer to a static,
            // NUL-terminated string.
            unsafe { std::ffi::CStr::from_ptr(error_api::simlin_error_str(code as u32)) }
                .to_string_lossy()
                .into_owned()
        });
    error.set_message(Some(message));

    error.extend_details(details.iter().cloned());
    error
}

/// Stores a call's warnings in `out_collected_errors`: an aggregate
/// `SimlinError` with one `Warning`-severity detail per reason, or NULL when
/// there are none. A NULL `out_collected_errors` discards them.
///
/// A warning (an `ExportWarning`, an `ImportWarning`) carries only a reason,
/// and no engine `ErrorCode` names a loss, so each rides the wire `Generic`
/// code with `Warning` severity -- the severity is what tells a caller the
/// call succeeded. `message` is `"<source>: <reason>"` and `details` the bare
/// reason. The aggregate's own message is `summary` when there is one, and
/// otherwise the first detail's message.
///
/// # Safety
/// - `out_collected_errors` must be NULL or valid for writing
pub(crate) unsafe fn store_warnings(
    out_collected_errors: *mut *mut SimlinError,
    source: &str,
    reasons: impl IntoIterator<Item = String>,
    summary: Option<String>,
) {
    if out_collected_errors.is_null() {
        return;
    }
    let details: Vec<ErrorDetailData> = reasons
        .into_iter()
        .map(|reason| ErrorDetailData {
            message: Some(format!("{source}: {reason}")),
            kind: SimlinErrorKind::Model,
            severity: SimlinErrorSeverity::Warning,
            details: Some(reason),
            ..ErrorDetailData::new(SimlinErrorCode::Generic)
        })
        .collect();
    *out_collected_errors = if details.is_empty() {
        ptr::null_mut()
    } else {
        let mut error = build_simlin_error(SimlinErrorCode::Generic, &details);
        if summary.is_some() {
            error.set_message(summary);
        }
        error.into_raw()
    };
}

/// Macro for unwrapping a `Result` inside an FFI function, storing the
/// error into `out_error` and returning early on `Err`.
#[macro_export]
macro_rules! ffi_try {
    ($out_error:expr, $expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(err) => {
                $crate::store_anyhow_error($out_error, err);
                return;
            }
        }
    };
}

pub(crate) unsafe fn require_project<'a>(project: *mut SimlinProject) -> Result<&'a SimlinProject> {
    if project.is_null() {
        Err(FfiError::new(SimlinErrorCode::Generic)
            .with_message("project pointer must not be NULL")
            .into())
    } else {
        Ok(&*project)
    }
}

pub(crate) unsafe fn require_model<'a>(model: *mut SimlinModel) -> Result<&'a SimlinModel> {
    if model.is_null() {
        Err(FfiError::new(SimlinErrorCode::Generic)
            .with_message("model pointer must not be NULL")
            .into())
    } else {
        Ok(&*model)
    }
}

pub(crate) unsafe fn require_sim<'a>(sim: *mut SimlinSim) -> Result<&'a SimlinSim> {
    if sim.is_null() {
        Err(FfiError::new(SimlinErrorCode::Generic)
            .with_message("simulation pointer must not be NULL")
            .into())
    } else {
        Ok(&*sim)
    }
}

pub(crate) unsafe fn require_results<'a>(results: *mut SimlinResults) -> Result<&'a SimlinResults> {
    if results.is_null() {
        Err(FfiError::new(SimlinErrorCode::Generic)
            .with_message("results pointer must not be NULL")
            .into())
    } else {
        Ok(&*results)
    }
}

pub(crate) fn ffi_error_from_engine(error: &simlin_base::Error) -> FfiError {
    FfiError::new(SimlinErrorCode::from(error.code)).with_message(error.to_string())
}

// ── handle ref-counting ────────────────────────────────────────────────
//
// Centralized here so that modules managing child handles (e.g. simulation
// dropping its model, model dropping its project) don't need cross-module
// imports that would create dependency cycles.

/// Increment the project reference count.
pub(crate) unsafe fn project_ref(project: *mut SimlinProject) {
    if !project.is_null() {
        (*project)
            .ref_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Decrement the project reference count, freeing it when it reaches zero.
pub(crate) unsafe fn project_unref(project: *mut SimlinProject) {
    if project.is_null() {
        return;
    }
    let prev_count = (*project)
        .ref_count
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if prev_count == 1 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let _ = Box::from_raw(project);
    }
}

/// Increment the model reference count.
pub(crate) unsafe fn model_ref(model: *mut SimlinModel) {
    if !model.is_null() {
        (*model)
            .ref_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Decrement the model reference count, freeing it when it reaches zero.
pub(crate) unsafe fn model_unref(model: *mut SimlinModel) {
    if model.is_null() {
        return;
    }
    let prev_count = (*model)
        .ref_count
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if prev_count == 1 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let model = Box::from_raw(model);
        project_unref(model.project as *mut SimlinProject);
    }
}

/// Increment the results reference count.
pub(crate) unsafe fn results_ref(results: *mut SimlinResults) {
    if !results.is_null() {
        (*results)
            .ref_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Decrement the results reference count, freeing the handle when it reaches zero.
pub(crate) unsafe fn results_unref(results: *mut SimlinResults) {
    if results.is_null() {
        return;
    }
    let prev_count = (*results)
        .ref_count
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if prev_count == 1 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let _ = Box::from_raw(results);
    }
}

/// Increment the simulation reference count.
pub(crate) unsafe fn sim_ref(sim: *mut SimlinSim) {
    if !sim.is_null() {
        (*sim)
            .ref_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Decrement the simulation reference count, freeing it when it reaches zero.
pub(crate) unsafe fn sim_unref(sim: *mut SimlinSim) {
    if sim.is_null() {
        return;
    }
    let prev_count = (*sim)
        .ref_count
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if prev_count == 1 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let sim = Box::from_raw(sim);
        model_unref(sim.model as *mut SimlinModel);
    }
}

// ── tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "entry_point_tests.rs"]
mod entry_point_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use simlin_engine::test_common::TestProject;

    fn open_project_from_datamodel(
        project: &simlin_base::datamodel::Project,
    ) -> *mut SimlinProject {
        let buf = engine_serde::serialize(project).unwrap().encode_to_vec();
        unsafe {
            let mut err: *mut SimlinError = ptr::null_mut();
            let proj = simlin_project_open_protobuf(
                buf.as_ptr(),
                buf.len(),
                &mut err as *mut *mut SimlinError,
            );
            assert!(!proj.is_null(), "project open failed");
            if !err.is_null() {
                let code = simlin_error_get_code(err);
                let msg_ptr = simlin_error_get_message(err);
                let msg = if !msg_ptr.is_null() {
                    CStr::from_ptr(msg_ptr).to_str().unwrap_or("")
                } else {
                    ""
                };
                simlin_error_free(err);
                panic!("project open failed with code {:?}: {}", code, msg);
            }
            proj
        }
    }

    /// An aggregate's message is its first detail's message, else its first
    /// detail's reason, else the code's wire name.
    #[test]
    fn an_aggregate_message_falls_back_to_a_reason_then_the_wire_name() {
        let message = |details: &[ErrorDetailData]| {
            let error = build_simlin_error(SimlinErrorCode::DoesNotExist, details);
            unsafe { CStr::from_ptr(error.message_ptr()) }
                .to_string_lossy()
                .into_owned()
        };
        let reason_only = ErrorDetailData {
            details: Some("there is no variable named 'x'".to_owned()),
            ..ErrorDetailData::new(SimlinErrorCode::DoesNotExist)
        };
        assert_eq!(
            message(std::slice::from_ref(&reason_only)),
            "there is no variable named 'x'"
        );
        assert_eq!(message(&[]), "does_not_exist");
    }

    include!("tests_concurrency.rs");
}
