// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! Abstraction for opening and persisting Simlin projects.
//!
//! Tools in this crate operate against the [`ProjectAccess`] trait so the
//! same async tool functions run unchanged against the stateless
//! filesystem-backed implementation the `simlin-mcp` stdio binary mounts and
//! against the in-process stand-ins the tests use.
//!
//! The trait deliberately uses native async-fn-in-trait (AFIT) rather than
//! the `async-trait` crate.  rmcp's macro-generated dispatch wants concrete
//! handler types, so callers always know `A` statically; we never need
//! `dyn ProjectAccess` and therefore do not pay for `async-trait`'s heap
//! allocation.

use std::path::Path;

use crate::errors::AccessError;
use crate::types::{ErrorOutput, SourceFormat};

/// A snapshot of a project loaded from some backing store, together with
/// the metadata needed to write it back consistently.
///
/// `version` is an optional concurrency token: a stateless implementation
/// always returns `0`; an implementation that holds shared state returns a
/// monotonically increasing version, which callers pass back to `save` for
/// optimistic locking.  `warnings` says what the store holds that the project
/// runs otherwise than, or that a save would leave out; the tools put it in
/// their answers.
pub struct OpenedProject {
    pub project: simlin_base::datamodel::Project,
    pub source_format: SourceFormat,
    pub version: u64,
    pub warnings: Vec<ErrorOutput>,
}

/// Result of a successful [`ProjectAccess::save`].
///
/// `version` is the new post-write optimistic-lock token (always `0` for
/// stateless impls).  `warnings` says what became of the file: a construct
/// Vensim cannot express that was written in its closest representable form, a
/// name in a part of an XMILE file nothing here reads that no variable has any
/// more, a file that was written anew and what that left out.  The write has
/// succeeded whenever `save` returns `Ok`; a serialisation problem that would
/// corrupt the file is an `Err`, never a warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    pub version: u64,
    pub warnings: Vec<ErrorOutput>,
}

/// Loads, persists, and creates Simlin projects from some backing store.
///
/// All methods take `abs_path` as the canonical identifier of the
/// project; a backend is free to interpret it as something other than a
/// filesystem path provided it accepts the absolute paths callers produce.
///
/// `expected_version` on [`save`] is the optimistic-locking token: pass
/// `None` to skip the check, or pass the value returned by a previous
/// [`open`]/[`save`] to detect concurrent writers.  A stateless
/// implementation has nothing to lock against and ignores it.  The new
/// post-write version comes back inside a [`SaveOutcome`].
pub trait ProjectAccess: Send + Sync + 'static {
    fn open(
        &self,
        abs_path: &Path,
    ) -> impl Future<Output = Result<OpenedProject, AccessError>> + Send;

    fn save(
        &self,
        abs_path: &Path,
        project: &simlin_base::datamodel::Project,
        format: SourceFormat,
        expected_version: Option<u64>,
    ) -> impl Future<Output = Result<SaveOutcome, AccessError>> + Send;

    /// What [`save`] would say of the project, or the error it would fail with,
    /// with nothing written.
    ///
    /// [`save`]: ProjectAccess::save
    fn preview(
        &self,
        abs_path: &Path,
        project: &simlin_base::datamodel::Project,
        format: SourceFormat,
    ) -> impl Future<Output = Result<Vec<ErrorOutput>, AccessError>> + Send;

    fn create(
        &self,
        abs_path: &Path,
        project: &simlin_base::datamodel::Project,
        format: SourceFormat,
    ) -> impl Future<Output = Result<(), AccessError>> + Send;
}
