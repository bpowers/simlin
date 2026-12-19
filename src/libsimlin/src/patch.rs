// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Patch types, conversion, validation, and FFI.
//!
//! JSON-based project patching: deserialize a JSON patch (the engine's
//! `json::ProjectPatch`), convert to the engine's `ProjectPatch`, apply it
//! (with optional dry-run), and collect both compile-time and static-analysis
//! errors.

use simlin_base::common::ErrorCode;
use std::ptr;

use simlin_engine::errors;

pub use crate::ffi_error::ErrorDetail as ErrorDetailData;
use crate::ffi_error::SimlinError;
use crate::{
    build_simlin_error, clear_out_error, require_project, store_anyhow_error, store_error,
    write_bytes_to_ffi_output, SimlinErrorCode, SimlinErrorKind, SimlinProject,
    SimlinUnitErrorKind,
};

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PatchHookPoint {
    SnapshotWhileProjectLocked,
    StagedSyncWhileDbLocked,
}

#[cfg(test)]
type PatchTestHook = std::sync::Arc<dyn Fn(PatchHookPoint, &SimlinProject) + Send + Sync + 'static>;

#[cfg(test)]
static PATCH_TEST_HOOK_LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));
#[cfg(test)]
static PATCH_TEST_HOOK: std::sync::LazyLock<std::sync::Mutex<Option<PatchTestHook>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Lock one of the hook mutexes, recovering from poisoning. A test that
/// panics while holding `PatchTestHookGuard` poisons these mutexes; the
/// guard's `Drop` always resets the hook to `None`, so the protected state
/// is consistent even after a panic and recovery is sound. Without this,
/// one genuine test failure cascades into spurious `PoisonError` panics in
/// every other hook-based test (GH #726).
#[cfg(test)]
fn lock_unpoisoned<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) struct PatchTestHookGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for PatchTestHookGuard {
    fn drop(&mut self) {
        *lock_unpoisoned(&PATCH_TEST_HOOK) = None;
    }
}

#[cfg(test)]
pub(crate) fn install_patch_test_hook(hook: PatchTestHook) -> PatchTestHookGuard {
    let lock = lock_unpoisoned(&PATCH_TEST_HOOK_LOCK);
    *lock_unpoisoned(&PATCH_TEST_HOOK) = Some(hook);
    PatchTestHookGuard { _lock: lock }
}

#[cfg(test)]
fn invoke_patch_test_hook(point: PatchHookPoint, project_ref: &SimlinProject) {
    let hook = lock_unpoisoned(&PATCH_TEST_HOOK).clone();
    if let Some(hook) = hook {
        hook(point, project_ref);
    }
}

// ── ErrorDetailBuilder ─────────────────────────────────────────────────

// Builder for error details used to populate SimlinError instances
struct ErrorDetailBuilder {
    code: SimlinErrorCode,
    message: Option<String>,
    model_name: Option<String>,
    variable_name: Option<String>,
    start_offset: u16,
    end_offset: u16,
    kind: SimlinErrorKind,
    unit_error_kind: SimlinUnitErrorKind,
    severity: crate::SimlinErrorSeverity,
    details: Option<String>,
    element_name: Option<String>,
    read_past: Option<simlin_base::common::ReadPast>,
    mismatched_read: Option<simlin_base::common::MismatchedRead>,
}

impl ErrorDetailBuilder {
    fn new(code: ErrorCode) -> Self {
        Self {
            code: SimlinErrorCode::from(code),
            message: None,
            model_name: None,
            variable_name: None,
            start_offset: 0,
            end_offset: 0,
            kind: SimlinErrorKind::default(),
            unit_error_kind: SimlinUnitErrorKind::default(),
            severity: crate::SimlinErrorSeverity::default(),
            details: None,
            element_name: None,
            read_past: None,
            mismatched_read: None,
        }
    }

    fn message(mut self, msg: Option<String>) -> Self {
        self.message = msg;
        self
    }

    fn model_name(mut self, name: &str) -> Self {
        self.model_name = Some(name.to_string());
        self
    }

    fn variable_name(mut self, name: &str) -> Self {
        self.variable_name = Some(name.to_string());
        self
    }

    fn offsets(mut self, start: u16, end: u16) -> Self {
        self.start_offset = start;
        self.end_offset = end;
        self
    }

    fn kind(mut self, kind: SimlinErrorKind) -> Self {
        self.kind = kind;
        self
    }

    fn unit_error_kind(mut self, unit_error_kind: SimlinUnitErrorKind) -> Self {
        self.unit_error_kind = unit_error_kind;
        self
    }

    fn severity(mut self, severity: crate::SimlinErrorSeverity) -> Self {
        self.severity = severity;
        self
    }

    fn details(mut self, details: Option<String>) -> Self {
        self.details = details;
        self
    }

    fn element_name(mut self, element: Option<String>) -> Self {
        self.element_name = element;
        self
    }

    fn read_past(mut self, read_past: Option<simlin_base::common::ReadPast>) -> Self {
        self.read_past = read_past;
        self
    }

    fn mismatched_read(mut self, read: Option<simlin_base::common::MismatchedRead>) -> Self {
        self.mismatched_read = read;
        self
    }

    fn build(self) -> ErrorDetailData {
        ErrorDetailData {
            code: self.code,
            message: self.message,
            model_name: self.model_name,
            variable_name: self.variable_name,
            start_offset: self.start_offset,
            end_offset: self.end_offset,
            kind: self.kind,
            unit_error_kind: self.unit_error_kind,
            severity: self.severity,
            details: self.details,
            element_name: self.element_name,
            read_past: match &self.read_past {
                Some(read) if read.before_first => crate::SimlinReadPast::BeforeFirst,
                Some(_) => crate::SimlinReadPast::AfterLast,
                None => crate::SimlinReadPast::None,
            },
            read_past_dimension: self.read_past.map(|read| read.dimension),
            mismatched_read_dimensions: self
                .mismatched_read
                .as_ref()
                .filter(|read| !read.unpaired.is_empty())
                .map(|read| read.unpaired.join(",")),
            mismatched_read_variable: self.mismatched_read.map(|read| read.variable),
        }
    }

    /// Build an `ErrorDetailData` from a `FormattedError`, carrying the
    /// diagnostic's real severity.
    ///
    /// The severity rides on the `FormattedError` itself (GH #919), so it can
    /// neither be forgotten here nor drift from the wording of `message`. A
    /// `format_simulation_error` detail (a compile/VM-validation failure, with
    /// no `Diagnostic` behind it) is `Error` by construction.
    fn from_formatted(error: errors::FormattedError) -> ErrorDetailData {
        let severity = crate::SimlinErrorSeverity::from(error.severity);
        let kind = match error.kind {
            errors::FormattedErrorKind::Project => SimlinErrorKind::Project,
            errors::FormattedErrorKind::Model => SimlinErrorKind::Model,
            errors::FormattedErrorKind::Variable => SimlinErrorKind::Variable,
            errors::FormattedErrorKind::Units => SimlinErrorKind::Units,
            errors::FormattedErrorKind::Simulation => SimlinErrorKind::Simulation,
        };
        let unit_error_kind = match error.category {
            Some(simlin_engine::db::DiagnosticCategory::UnitDefinition) => {
                SimlinUnitErrorKind::Definition
            }
            Some(simlin_engine::db::DiagnosticCategory::UnitConsistency) => {
                SimlinUnitErrorKind::Consistency
            }
            Some(simlin_engine::db::DiagnosticCategory::UnitInference) => {
                SimlinUnitErrorKind::Inference
            }
            _ => SimlinUnitErrorKind::NotApplicable,
        };
        let mut builder = ErrorDetailBuilder::new(error.code)
            .kind(kind)
            .unit_error_kind(unit_error_kind)
            .severity(severity)
            .details(error.details)
            .element_name(error.element)
            .read_past(error.read_past)
            .mismatched_read(error.mismatched_read);
        if let Some(message) = error.message {
            builder = builder.message(Some(message));
        }
        if let Some(model_name) = error.model_name {
            builder = builder.model_name(&model_name);
        }
        if let Some(variable_name) = error.variable_name {
            builder = builder.variable_name(&variable_name);
        }
        builder
            .offsets(error.start_offset, error.end_offset)
            .build()
    }
}

// ── error collection ───────────────────────────────────────────────────

/// Collect all error details from the salsa accumulator diagnostics.
///
/// Uses only `collect_all_diagnostics` (the tracked accumulator path).
/// If a VM validation error is provided, it is appended to the result.
/// The caller is responsible for running `compile_project_incremental`
/// separately and passing the result here.
///
/// The `datamodel` parameter enables snippet/squiggle formatting by
/// providing variable equation text for equation and unit errors.
pub(crate) fn gather_error_details_with_db(
    db: &simlin_engine::db::SimlinDb,
    project: simlin_engine::db::SourceProject,
    vm_error: Option<&simlin_base::Error>,
    datamodel: &simlin_base::datamodel::Project,
    overlay: simlin_engine::db::LtmOverlay,
) -> Vec<ErrorDetailData> {
    let diags = simlin_engine::db::collect_all_diagnostics(db, project, overlay);
    let mut all_errors: Vec<ErrorDetailData> = diags
        .iter()
        .map(|d| {
            ErrorDetailBuilder::from_formatted(errors::format_diagnostic_with_datamodel(
                d, datamodel,
            ))
        })
        .collect();

    // A compile that failed because variables' fragments did not compile is
    // `NotSimulatable`, naming them all in one project-wide row. Each of those
    // fragments files the reason it failed as a diagnostic of its variable
    // (`db::fragment_compile`), so once an Error-severity diagnostic is
    // reported, that row only repeats them, as a second problem a host would
    // list beside the real one. The command line drops it for the same reason
    // (`simulation_error_is_redundant`). Any other build error is reported.
    let explained = |error: &simlin_base::Error| {
        error.code == ErrorCode::NotSimulatable
            && diags
                .iter()
                .any(|d| d.severity == simlin_engine::db::DiagnosticSeverity::Error)
    };
    if let Some(error) = vm_error.filter(|error| !explained(error)) {
        let formatted = errors::format_simulation_error("main", error);
        all_errors.push(ErrorDetailBuilder::from_formatted(formatted));
    }

    all_errors
}

/// The code reported for a rejected patch: the first Error-severity diagnostic,
/// else the VM validation error.
///
/// "First" is now deterministic. `collect_all_diagnostics` emits the
/// project-level failures (bad unit declarations, an invalid macro set) ahead of
/// the per-model passes, where they used to surface in whatever order the salsa
/// accumulator DFS happened to walk. Accept/reject is unchanged -- the set of
/// Error-severity diagnostics is the same -- but a project carrying both a
/// project-level and a per-model error now reports the project-level code.
fn first_error_code(
    diagnostics: &[simlin_engine::db::Diagnostic],
    sim_error: Option<&simlin_base::Error>,
) -> Option<SimlinErrorCode> {
    for d in diagnostics {
        if d.severity == simlin_engine::db::DiagnosticSeverity::Error {
            return Some(diagnostic_to_error_code(d));
        }
    }

    sim_error.map(|error| SimlinErrorCode::from(error.code))
}

/// The wire code of a diagnostic: its own code, except that every unit
/// diagnostic reports as `UnitDefinitionErrors` (the one unit code the wire
/// numbering had before the per-definition parse codes were added).
fn diagnostic_to_error_code(diagnostic: &simlin_engine::db::Diagnostic) -> SimlinErrorCode {
    if is_unit_diagnostic(diagnostic) {
        SimlinErrorCode::UnitDefinitionErrors
    } else {
        SimlinErrorCode::from(diagnostic.code())
    }
}

fn is_unit_diagnostic(diagnostic: &simlin_engine::db::Diagnostic) -> bool {
    use simlin_engine::db::DiagnosticCategory;
    matches!(
        diagnostic.category(),
        DiagnosticCategory::UnitDefinition
            | DiagnosticCategory::UnitConsistency
            | DiagnosticCategory::UnitInference
    )
}

/// Collects models that have unit warnings as a set of model names.
///
/// We use model names rather than (model, details) tuples because unit inference
/// can produce different details strings (e.g., different variable ordering) for
/// the same underlying issue when the model is recompiled. Comparing by model name
/// ensures that if a model already had unit warnings before a patch, further patches
/// to that model are allowed (even if they don't fix the existing warnings).
fn collect_models_with_unit_warnings(
    diagnostics: &[simlin_engine::db::Diagnostic],
) -> std::collections::HashSet<String> {
    diagnostics
        .iter()
        .filter(|d| {
            d.severity == simlin_engine::db::DiagnosticSeverity::Warning && is_unit_diagnostic(d)
        })
        .map(|d| d.model.clone())
        .collect()
}

// ── patch application ──────────────────────────────────────────────────

/// Whether `patch` holds any operation: one with none, however it is spelled
/// (no models, or models with no operations), applies as no change.
fn has_operations(patch: &simlin_base::ProjectPatch) -> bool {
    !patch.project_ops.is_empty() || patch.models.iter().any(|model| !model.ops.is_empty())
}

/// Internal helper that applies a ProjectPatch to a project.
///
/// This is the core patch application logic. It handles staging a copy of
/// the datamodel, patch application, error gathering, validation, and
/// committing changes (unless dry_run is true).
///
/// The datamodel lock is held for the entire operation to prevent
/// concurrent patchers from snapshotting a stale datamodel between
/// validation and commit (lost-update).
/// Applies `patch` as `simlin_project_apply_patch` describes, and returns
/// what it did that the project it leaves cannot say (`PatchReport`): for a
/// patch committed, or one a dry run would commit; None for one refused.
pub(crate) unsafe fn apply_project_patch_internal(
    project_ref: &SimlinProject,
    patch: simlin_base::ProjectPatch,
    dry_run: bool,
    allow_errors: bool,
    out_collected_errors: *mut *mut SimlinError,
    out_error: *mut *mut SimlinError,
) -> Option<simlin_edit::PatchReport> {
    // Hold the datamodel lock for the entire operation. This prevents
    // concurrent patchers from snapshotting a stale datamodel between
    // our validation and commit phases.
    let mut datamodel_locked = project_ref.datamodel.lock().unwrap();

    // Diagnosing and compiling the model is for deciding whether its errors
    // refuse the patch, and for reporting them. A view-only patch (view upserts
    // and deletes, and view edits that imply no model operation) changes none;
    // a caller that allows every error and gives nowhere to report them asks
    // about none. Either is applied to the datamodel and nothing more.
    let view_only = simlin_edit::is_view_only_patch(&datamodel_locked, &patch);
    let asks_nothing = allow_errors && out_collected_errors.is_null();

    if (view_only || asks_nothing) && !dry_run {
        // A patch with no operation changes nothing, so it is no change: a
        // mutable borrow would advance the revision and copy a datamodel a
        // copy of the project shares.
        if !has_operations(&patch) {
            return Some(simlin_edit::PatchReport::default());
        }
        // Staged, so that a patch refused is no change: a mutable borrow of the
        // contents is one.
        let mut staged_datamodel = (*datamodel_locked.shared()).clone();
        return match simlin_edit::apply_patch_reporting(&mut staged_datamodel, patch) {
            Ok(report) => {
                if !view_only {
                    if let Some(mut db) = project_ref.built_db() {
                        db.sync(&staged_datamodel);
                    }
                }
                datamodel_locked.replace(std::sync::Arc::new(staged_datamodel));
                Some(report)
            }
            Err(err) => {
                store_error(
                    out_error,
                    SimlinError::new(SimlinErrorCode::from(err.code)).with_message(err.to_string()),
                );
                None
            }
        };
    }

    // Snapshot the pre-patch warning baseline while holding the db lock.
    let models_with_existing_warnings = {
        let db_locked = project_ref.lock_db_with(&datamodel_locked);
        if let Some(source_project) = db_locked.current_source_project() {
            let diags = simlin_engine::db::collect_all_diagnostics(
                &db_locked,
                source_project,
                simlin_engine::db::LtmOverlay::Off,
            );
            collect_models_with_unit_warnings(&diags)
        } else {
            std::collections::HashSet::new()
        }
    };

    // The one copy an edit makes: the original stays shared (with the project
    // and any copy of it), so a rejected or dry-run patch restores it as it
    // was, and a committed one replaces it with the staged copy.
    let original_datamodel = datamodel_locked.shared();
    let mut staged_datamodel = (*original_datamodel).clone();
    #[cfg(test)]
    invoke_patch_test_hook(PatchHookPoint::SnapshotWhileProjectLocked, project_ref);

    let report = match simlin_edit::apply_patch_reporting(&mut staged_datamodel, patch) {
        Ok(report) => report,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::from(err.code)).with_message(err.to_string()),
            );
            return None;
        }
    };

    // Hold the db lock for the entire sync-evaluate-decide cycle so that
    // concurrent readers (simlin_sim_new, simlin_project_get_errors) never
    // observe staged state for patches that are ultimately rejected or
    // are dry runs. `sync_staged` stages the patched datamodel into the db's
    // own sync state and hands back the PRE-staging handles (`prev`) so a
    // rejected/dry-run patch can be rolled back exactly.
    let mut db = project_ref.lock_db_with(&datamodel_locked);
    let (staged_sp, prev) = db.sync_staged(&staged_datamodel);
    #[cfg(test)]
    invoke_patch_test_hook(PatchHookPoint::StagedSyncWhileDbLocked, project_ref);

    // Collect diagnostics from the tracked accumulator path. A patch is
    // validated against the model as written (no LTM overlay): the overlay's
    // advisories belong to `simlin_project_get_errors`, and an LTM-only
    // rejection must never veto an edit to a model that simulates fine.
    let overlay = simlin_engine::db::LtmOverlay::Off;
    let staged_diags = simlin_engine::db::collect_all_diagnostics(&db, staged_sp, overlay);

    // Attempt compilation + VM validation to detect assembly-level errors
    // that are not captured by per-variable diagnostics. `build_sim` routes a
    // staged conveyor/queue datamodel through its special expansion build path,
    // so a valid special-stock edit is not rejected (and rolled back) by the
    // ordinary compile path's NotExpanded guard.
    let sim_error =
        simlin_engine::build_sim(&mut db, staged_sp, &staged_datamodel, "main", overlay).err();

    let all_errors = gather_error_details_with_db(
        &db,
        staged_sp,
        sim_error.as_ref(),
        &staged_datamodel,
        overlay,
    );

    // Check for blocking errors (not including unit warnings, which are handled separately)
    let maybe_first_code = if !allow_errors {
        first_error_code(&staged_diags, sim_error.as_ref())
    } else {
        None
    };

    // Check for NEW unit warnings in models that were previously clean.
    // If a model already had unit warnings, further changes to it are allowed.
    let new_unit_warning = if !allow_errors && maybe_first_code.is_none() {
        let models_with_new_warnings = collect_models_with_unit_warnings(&staged_diags);
        // Find models that now have warnings but didn't before
        models_with_new_warnings
            .difference(&models_with_existing_warnings)
            .next()
            .map(|model_name| {
                (
                    SimlinErrorCode::UnitMismatch,
                    format!(
                        "patch introduces unit warning in model '{}' which previously had none",
                        model_name
                    ),
                )
            })
    } else {
        None
    };

    if !out_collected_errors.is_null() && !all_errors.is_empty() {
        let code = maybe_first_code
            .or(new_unit_warning.as_ref().map(|(code, _)| *code))
            .or_else(|| all_errors.first().map(|detail| detail.code))
            .unwrap_or(SimlinErrorCode::NoError);
        let aggregate = build_simlin_error(code, &all_errors);
        *out_collected_errors = aggregate.into_raw();
    }

    let rejected = maybe_first_code.is_some() || new_unit_warning.is_some();

    if let Some(code) = maybe_first_code {
        let error = build_simlin_error(code, &all_errors);
        store_error(out_error, error);
    }

    if let Some((code, message)) = new_unit_warning {
        store_error(out_error, SimlinError::new(code).with_message(message));
    }

    if rejected || dry_run {
        // Roll back: re-sync the ORIGINAL datamodel with the PRE-staging
        // handles (`prev`), restoring every input's prior field values and
        // dropping variables added during staging -- still under the db lock,
        // so no concurrent reader can observe staged state. The restore is an
        // input write, so it sweeps what the staging replaced; the memos the
        // staged diagnostics and compile produced stay resident until the next
        // entry point re-derives them for the restored state, and are freed
        // then (the lock's drop releases whatever that entry point supersedes).
        db.restore(&original_datamodel, prev);
        return (!rejected).then_some(report);
    }

    // Commit: the staged state is already the db's current sync state from
    // `sync_staged`, so only the canonical datamodel needs to be written. The
    // memos the staged diagnostics and compile superseded are freed when the
    // db lock drops (`DbLock`), inside this edit rather than the next.
    datamodel_locked.replace(std::sync::Arc::new(staged_datamodel));
    Some(report)
}

/// A patch's report as JSON: `{"renamed": [{"model", "from", "to"}],
/// "deleted": [{"model", "ident"}], "created": [{"model", "ident"}]}`.
#[derive(serde::Serialize)]
struct PatchReportJson<'a> {
    renamed: &'a [simlin_edit::Renamed],
    deleted: &'a [simlin_edit::VariableRef],
    created: &'a [simlin_edit::VariableRef],
}

fn patch_report_json(report: &simlin_edit::PatchReport) -> Vec<u8> {
    let json = PatchReportJson {
        renamed: &report.renamed,
        deleted: &report.deleted,
        created: &report.created,
    };
    serde_json::to_vec(&json).expect("a patch report serializes")
}

/// The patch `patch_data` holds, as `simlin_project_apply_patch` reads it;
/// None, with `out_error` set, when it holds none.
unsafe fn read_patch(
    patch_data: *const u8,
    patch_len: usize,
    out_error: *mut *mut SimlinError,
) -> Option<simlin_base::ProjectPatch> {
    if patch_len > 0 && patch_data.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("patch_data pointer must not be NULL when patch_len > 0"),
        );
        return None;
    }

    let patch_slice = if patch_len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(patch_data, patch_len)
    };

    let json_str = match std::str::from_utf8(patch_slice) {
        Ok(s) => s,
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("input JSON is not valid UTF-8: {err}")),
            );
            return None;
        }
    };

    // Treat empty input as a valid no-op patch (maintains backwards compatibility
    // with callers that pass NULL+0 for "no changes")
    let json_str = if json_str.trim().is_empty() {
        r#"{"projectOps":[],"models":[]}"#
    } else {
        json_str
    };

    match serde_json::from_str::<simlin_formats::json::ProjectPatch>(json_str) {
        Ok(patch) => Some(simlin_base::ProjectPatch::from(patch)),
        Err(err) => {
            store_error(
                out_error,
                SimlinError::new(SimlinErrorCode::Generic)
                    .with_message(format!("failed to parse JSON patch: {err}")),
            );
            None
        }
    }
}

// ── FFI entry point ────────────────────────────────────────────────────

/// Applies a JSON patch to the project datamodel.
///
/// A model operation that edits one field of one variable leaves the rest of
/// it as it is, where an upsert replaces the variable whole:
/// - `setEquation {ident, equation}`: a scalar's equation -- a STOCK's is
///   its initial value; its flows are `updateStockFlows` -- or the equation
///   every element of an arrayed variable follows, each element keeping an
///   equation of its own;
/// - `setElementEquation {ident, element, equation}`: one element's own
///   equation, `element` naming it on each of the variable's dimensions in
///   order; a null `equation` returns the element to following the
///   equation every element follows;
/// - `setUnits {ident, units}` and `setNotes {ident, notes}`;
/// - `setLookup {ident, element?, lookup}`: the variable's lookup or one
///   element's, null removing it;
/// - `setDimensions {ident, dimensions, keep?}`: the dimensions it is
///   arrayed over, in order; one added repeats it along the dimension, one
///   removed keeps the element of `keep` on it or is refused where its
///   elements differ.
///
/// A project operation edits the project's dimensions, and carries the edit
/// through every variable and equation over them:
/// - `upsertDimension {dimension}`: adds a dimension, in the shape
///   `simlin_project_get_dimensions` gives it, or sets the elements, their
///   order, the mappings and the parent of the one of its name; an element
///   removed takes the variables' own equations there with it, and one added
///   follows the equation every element follows;
/// - `renameDimension {from, to}` and `renameElement {dimension, from, to}`:
///   rename, rewriting every variable's dimensions, its own elements' keys
///   and every equation that names it, refused where a name in a subscript
///   could then mean two things;
/// - `deleteDimension {name}`: refused while anything uses the dimension,
///   naming what does.
///
/// `allow_errors` commits a patch whatever errors the model then has, and
/// `out_collected_errors` receives them. With `allow_errors` and a NULL
/// `out_collected_errors` a caller asks nothing of the model, so none of it is
/// diagnosed or compiled: a host that keeps a copy of a project to draw and
/// edit, and has another check it, lands an edit in the copy for the price of
/// the edit. A patch that does not apply is refused into `out_error` either
/// way.
///
/// # Safety
/// - `project` must point to a valid `SimlinProject`.
/// - `patch_data` must either be null with `patch_len == 0` or reference at
///   least `patch_len` bytes containing UTF-8 JSON.
/// - `out_collected_errors` and `out_error` must be valid pointers for writing
///   error details, or null, and may be set to null on success.
///
/// # Thread Safety
/// - This function is thread-safe for concurrent calls with the same `project` pointer.
/// - The underlying `datamodel::Project` is protected by a `Mutex`.
/// - Multiple threads may safely modify the same project concurrently.
/// - Different projects may also be patched concurrently from different threads safely.
///
/// # Ownership and Mutation
/// - When `dry_run` is false, this function modifies the project in-place.
/// - When `dry_run` is true, the project remains unchanged and no modifications are committed.
/// - The `project` pointer remains valid and usable after this function returns.
/// - The project is not consumed or moved by this operation.
///
/// # Effect on live simulations
/// - A `SimlinSim` created BEFORE a committed patch is a stale snapshot for
///   the `simlin_sim_*` entry points: it was compiled from the old contents
///   and keeps its results and its ability to `reset`/re-run against that
///   program.
/// - The sim-bearing ANALYSIS entry points (`simlin_analyze_get_loops_runtime`,
///   `simlin_analyze_get_links`, ...) enumerate loops and links from the
///   project's CURRENT contents and read scores out of the stale sim's
///   results by loop id (the slot widths come from the sim's own snapshot),
///   so after a patch that changed the loop structure they mix old results
///   with the new model. Create and run a new sim after a patch before
///   analyzing -- the posture `simlin_project_replace_contents` documents.
#[no_mangle]
pub unsafe extern "C" fn simlin_project_apply_patch(
    project: *mut SimlinProject,
    patch_data: *const u8,
    patch_len: usize,
    dry_run: bool,
    allow_errors: bool,
    out_collected_errors: *mut *mut SimlinError,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if !out_collected_errors.is_null() {
        *out_collected_errors = ptr::null_mut();
    }
    let Some(patch) = read_patch(patch_data, patch_len, out_error) else {
        return;
    };
    let project_ref = match require_project(project) {
        Ok(p) => p,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return;
        }
    };
    apply_project_patch_internal(
        project_ref,
        patch,
        dry_run,
        allow_errors,
        out_collected_errors,
        out_error,
    );
}

/// Applies a JSON patch as `simlin_project_apply_patch` does, and writes what
/// the patch did that the project it leaves cannot say, as UTF-8 JSON to a
/// buffer the caller frees with `simlin_free`:
///
/// ```json
/// {"renamed": [{"model": "main", "from": "birth_rate", "to": "fertility"}],
///  "deleted": [{"model": "main", "ident": "deaths"}],
///  "created": [{"model": "main", "ident": "births"}]}
/// ```
///
/// The report accounts for the identity of the variables the patch touched,
/// against the project before the patch and the project after it. A variable
/// renamed, and one deleted while another took its name, leave the same
/// names behind, so a host that follows a variable through an edit (a
/// selection, a page that shows it, text being typed about it) reads here
/// what happened, rather than guessing from the names:
///
/// - `renamed`: the variable that was `from` before the patch is `to` after
///   it, by a `renameVariable` operation or a view edit that relabels its
///   element. A variable the patch created is never a `from`.
/// - `deleted`: the variables, by their names before the patch, that no
///   longer exist after it.
/// - `created`: the variables, by their names after the patch, that did not
///   exist before it.
///
/// Every other variable is the same variable under the same name, so a host
/// follows what it holds under a name through `renamed`, ends it if the name
/// is `deleted`, and otherwise keeps it. A name deleted and then taken by
/// another variable is in both `deleted` and `created` (or a `to`). A rename
/// back, or a respelling (`students` to `Students`), keeps the identifier and
/// is not listed; nor is a variable created and deleted within the patch. No
/// name repeats within a model's list, and each list is sorted by model and
/// name, canonical identifiers throughout. The report may gain keys; a reader
/// ignores those it does not know.
///
/// A patch committed, or one a dry run would commit, writes its report; one
/// refused writes NULL with length 0 and sets `out_error` as
/// `simlin_project_apply_patch` does.
///
/// # Safety
/// - As `simlin_project_apply_patch`, and `out_report` and `out_report_len`
///   must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn simlin_project_apply_patch_reporting(
    project: *mut SimlinProject,
    patch_data: *const u8,
    patch_len: usize,
    dry_run: bool,
    allow_errors: bool,
    out_report: *mut *mut u8,
    out_report_len: *mut usize,
    out_collected_errors: *mut *mut SimlinError,
    out_error: *mut *mut SimlinError,
) {
    clear_out_error(out_error);
    if !out_collected_errors.is_null() {
        *out_collected_errors = ptr::null_mut();
    }
    if out_report.is_null() || out_report_len.is_null() {
        store_error(
            out_error,
            SimlinError::new(SimlinErrorCode::Generic)
                .with_message("output pointers must not be NULL"),
        );
        return;
    }
    *out_report = ptr::null_mut();
    *out_report_len = 0;
    let Some(patch) = read_patch(patch_data, patch_len, out_error) else {
        return;
    };
    let project_ref = match require_project(project) {
        Ok(p) => p,
        Err(err) => {
            store_anyhow_error(out_error, err);
            return;
        }
    };
    if let Some(report) = apply_project_patch_internal(
        project_ref,
        patch,
        dry_run,
        allow_errors,
        out_collected_errors,
        out_error,
    ) {
        write_bytes_to_ffi_output(
            &patch_report_json(&report),
            out_report,
            out_report_len,
            out_error,
            "a patch report",
        );
    }
}
