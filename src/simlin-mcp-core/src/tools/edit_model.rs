// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! Async `EditModel` library function with diagnostic-gated writes.
//!
//! Curated input types here deliberately exclude the engine-internal
//! `uid`, `compat`, and `aiState` fields so an LLM never has to author
//! bookkeeping data.  An upsert replaces what these types can say of a
//! variable and keeps the rest of it (`keep_unsaid`).
//!
//! After patch application a salsa-driven diagnostic pass ensures the
//! edit does not introduce *new* errors (existing errors are tolerated so
//! models can be repaired incrementally); a gate failure surfaces as
//! `AccessError::Validation { errors }` with the same `ErrorOutput` shape
//! the wire format already uses.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use simlin_base::common::{CanonicalElementName, IdentMap};
use simlin_base::datamodel::{Equation, Project, SimSpecs, Variable};
use simlin_base::{ModelOperation, ModelPatch, ProjectOperation, ProjectPatch};
use simlin_formats::json as ejson;

use crate::access::ProjectAccess;
use crate::errors::AccessError;
use crate::open::resolve_model_name;
use crate::types::{
    DominantPeriodOutput, ErrorOutput, LoopDominanceSummary, PartitionOutput, check_sim_specs,
    model_snapshot, preflight_export,
};

// ── Curated input types ───────────────────────────────────────────────
//
// These types expose only the fields meaningful to an LLM building a
// model.  `uid`, `compat`, and `aiState` are intentionally excluded.

/// An element equation for one subscript element of an arrayed variable.
/// Excludes `compat` (internal compatibility field).
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ElementEquationInput {
    /// Subscript label for this element.
    pub subscript: String,
    /// Equation for this element.
    pub equation: String,
    /// Optional graphical (table) function for this element.
    #[serde(default)]
    pub graphical_function: Option<ejson::GraphicalFunction>,
}

/// Equation for an arrayed (subscripted) variable.
/// Excludes `compat` (internal compatibility field).
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArrayedEquationInput {
    /// Dimension names for this array.
    pub dimensions: Vec<String>,
    /// Apply-to-all equation (when the same equation applies to every element).
    #[serde(default)]
    pub equation: Option<String>,
    /// Per-element equations (for element-wise overrides).
    #[serde(default)]
    pub elements: Option<Vec<ElementEquationInput>>,
}

/// Create or update a stock (accumulator) variable.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpsertStockInput {
    /// Variable name (used as identifier).
    pub name: String,
    /// Initial value equation for the stock.
    pub initial_equation: String,
    /// Optional units string.
    #[serde(default)]
    pub units: Option<String>,
    /// Optional documentation / description.
    #[serde(default)]
    pub documentation: Option<String>,
    /// Names of flows that flow into this stock.
    #[serde(default)]
    pub inflows: Option<Vec<String>>,
    /// Names of flows that flow out of this stock.
    #[serde(default)]
    pub outflows: Option<Vec<String>>,
    /// Equation for arrayed (subscripted) stocks.
    #[serde(default)]
    pub arrayed_equation: Option<ArrayedEquationInput>,
}

/// Create or update a flow (rate) variable.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpsertFlowInput {
    /// Variable name (used as identifier).
    pub name: String,
    /// Rate equation for this flow.
    pub equation: String,
    /// Optional units string.
    #[serde(default)]
    pub units: Option<String>,
    /// Optional documentation / description.
    #[serde(default)]
    pub documentation: Option<String>,
    /// Optional graphical (table) function.
    #[serde(default)]
    pub graphical_function: Option<ejson::GraphicalFunction>,
    /// Equation for arrayed (subscripted) flows.
    #[serde(default)]
    pub arrayed_equation: Option<ArrayedEquationInput>,
}

/// Create or update an auxiliary (constant or computed) variable.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpsertAuxiliaryInput {
    /// Variable name (used as identifier).
    pub name: String,
    /// Equation for this auxiliary variable.
    pub equation: String,
    /// Optional units string.
    #[serde(default)]
    pub units: Option<String>,
    /// Optional documentation / description.
    #[serde(default)]
    pub documentation: Option<String>,
    /// Optional graphical (table) function.
    #[serde(default)]
    pub graphical_function: Option<ejson::GraphicalFunction>,
    /// Equation for arrayed (subscripted) auxiliaries.
    #[serde(default)]
    pub arrayed_equation: Option<ArrayedEquationInput>,
}

/// Remove a variable from the model by name.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemoveVariableInput {
    /// Name of the variable to remove.
    pub name: String,
}

/// Rename a variable. Every equation that reads it is rewritten to the new
/// name, and its diagram element keeps its place and connectors.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameVariableInput {
    /// Current name of the variable.
    pub from: String,
    /// New name for the variable; no other variable may already have it.
    pub to: String,
}

/// Assign a human-readable name to a feedback loop identified by its
/// participating variables.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetLoopNameInput {
    /// Variable names that form the loop (order does not matter).
    pub variables: Vec<String>,
    /// Human-readable name for the loop.
    pub name: String,
    /// Optional description of the loop's behavior.
    pub description: Option<String>,
}

/// An edit operation on a model.
///
/// Serde's default externally-tagged representation produces JSON like:
/// `{ "upsertStock": { "name": "population", ... } }`
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EditOperation {
    UpsertStock(UpsertStockInput),
    UpsertFlow(UpsertFlowInput),
    UpsertAuxiliary(UpsertAuxiliaryInput),
    RemoveVariable(RemoveVariableInput),
    RenameVariable(RenameVariableInput),
    SetLoopName(SetLoopNameInput),
}

/// Input for the `EditModel` tool.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EditModelInput {
    /// Absolute or relative path to the model file.
    pub project_path: String,

    /// Name of the model within the project to edit. Defaults to "main".
    #[serde(default)]
    pub model_name: Option<String>,

    /// If true, validate and preview changes without writing to disk.
    #[serde(default)]
    pub dry_run: Option<bool>,

    /// Optional simulation spec changes to apply before variable operations.
    /// `method` is euler, rk2 or rk4, and `dt` a number or a fraction such as
    /// 1/4; what is left out stays as it is.
    #[serde(default)]
    pub sim_specs: Option<ejson::SimSpecs>,

    /// Variable operations to apply in order.
    #[serde(default)]
    pub operations: Option<Vec<EditOperation>>,
}

/// Output from the `EditModel` tool — matches `ReadModel` shape plus
/// the `dry_run` flag.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditModelOutput {
    /// Path where the model was written -- always the same as the input
    /// path, regardless of source format.
    pub project_path: String,
    pub model: ejson::Model,
    pub time: Vec<f64>,
    pub loop_dominance: Vec<LoopDominanceSummary>,
    /// The cycle partitions referenced by `loopDominance` (each summary's
    /// `partition` indexes this list).  Elided when empty to preserve the
    /// stable wire shape.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partitions: Vec<PartitionOutput>,
    pub dominant_loops_by_period: Vec<DominantPeriodOutput>,
    /// True when discovery's cross-element-through-aggregate loop recovery hit
    /// its budget, so `loopDominance` may be missing some cross-agg reducer
    /// loops. A result-level structural-completeness signal (not per-loop);
    /// elided when false to preserve the stable wire shape.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agg_recovery_truncated: bool,
    /// True when candidate generation stopped before covering every saved
    /// step (the fallback's candidate bound tripped); elided when false. See
    /// `ReadModelOutput::truncated`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// True when loop discovery ENUMERATED every loop that could ever score
    /// and `loopDominance` is the exact selection from that set (exact for
    /// cross-aggregate reducer loops too only while `aggRecoveryTruncated` is
    /// absent/false); false when a budget cut the enumeration short and a
    /// shortest-path search SAMPLED the model's loops instead. See
    /// `ReadModelOutput::enumeration_complete`
    /// for why this one is always serialized where `aggRecoveryTruncated` is
    /// elided: here the interesting value is `false`, and a reader that
    /// cannot see the field cannot tell an exact analysis from a sample.
    pub enumeration_complete: bool,
    /// How many loops passed discovery's importance filter before the report
    /// cap truncated `loopDominance`; above `loopDominance.len()` when the cap
    /// bound (a coverage-aware subset in importance order, not a strict
    /// prefix). Always serialized -- see `ReadModelOutput::retained_loops`.
    pub retained_loops: usize,
    /// How many DISTINCT loops' mass the discovery denominators sum. Elided
    /// when `enumerationComplete` is false, since a sample has no universe
    /// to report -- see `ReadModelOutput::universe_loops`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub universe_loops: Option<usize>,
    /// Non-fatal diagnostics scoped to the edited model: the LTM auto-flip
    /// advisory and synthetic-fragment compile-failure warnings (GH #662),
    /// plus the on-disk writer's lossiness warnings (an MDL project holding
    /// a construct Vensim cannot express is saved in its closest
    /// representable form; the message carries an `MDL export:` prefix), and a
    /// diagram sync that failed (the edit landed but the diagram still shows
    /// the model as it was; the message carries a `diagram sync:` prefix), and
    /// an upsert that could not keep what the tool has no field for (the
    /// message carries an `upsert:` prefix), and what the file held that this
    /// edit's rewrite of it leaves out (an `import:` prefix).
    /// A `dryRun` computes the writer warnings without writing, so an agent
    /// can preview what a real save would degrade.  Empty (and elided from
    /// JSON) when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ErrorOutput>,
    /// `Some(message)` when the just-edited model could not be compiled for
    /// LTM loop analysis (so `loop_dominance` is empty because of a failure,
    /// not an absence of loops); see `ReadModelOutput::analysis_error` and
    /// GH #660.  Elided from the wire shape when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis_error: Option<String>,
    pub dry_run: bool,
}

/// Apply curated edit operations to a project.
///
/// Reads the project via `access.open(...)`, applies the patch, runs a
/// diagnostic pass, and writes the result back via `access.save(...)`
/// when no new errors were introduced.  Existing errors are tolerated
/// so an LLM can repair a broken model incrementally; an edit is
/// rejected only when it introduces a (code, variable_name) pair that
/// was not present before.  Failures during the validation pass surface
/// as `AccessError::Validation { errors: Vec<ErrorOutput> }` so the
/// rmcp tool layer can serialise the same wire shape `ReadModel`
/// already emits.
pub async fn edit_model<A: ProjectAccess>(
    access: &A,
    input: EditModelInput,
) -> Result<EditModelOutput, AccessError> {
    let path = Path::new(&input.project_path);

    let opened = access.open(path).await?;
    let mut project = opened.project;
    let source_format = opened.source_format;
    let expected_version = opened.version;

    let requested_name = input.model_name.as_deref().unwrap_or("main");
    let model_name = resolve_model_name(&project, requested_name).to_string();
    let dry_run = input.dry_run.unwrap_or(false);

    // SetLoopName only writes loop metadata -- it doesn't add, remove, or
    // rename any variables, so it must not trigger diagram regeneration.
    let has_variable_ops = input.operations.as_ref().is_some_and(|ops| {
        ops.iter()
            .any(|op| !matches!(op, EditOperation::SetLoopName(_)))
    });

    // Collect pre-edit error signatures for the target model so we can
    // detect NEW errors after the edit. Comparing on (error_code,
    // variable_name) rather than count means edits that fix one error
    // while introducing a different one are still rejected even though
    // the count stayed the same.
    //
    // EditModel always runs LTM loop analysis (via `analyze_model`), so both
    // diagnostic passes collect under the LTM overlay (GH #662), as libsimlin
    // does for a project that simulated with LTM (GH #466). Collecting under
    // the overlay on the pre- AND post-edit passes keeps the new-error delta
    // symmetric: the LTM-only diagnostics (advisory Warnings) are computed
    // the same way on both sides, so they can never spuriously read as a
    // "new error".
    let pre_edit_error_keys: std::collections::HashSet<_> = {
        let pre_db = simlin_engine::db::SimlinDb::default();
        let pre_sync = simlin_engine::db::sync_from_datamodel(&pre_db, &project);
        let pre_source_project = pre_sync.project;
        let all_diags = simlin_engine::db::collect_all_diagnostics(
            &pre_db,
            pre_source_project,
            simlin_engine::db::LtmOverlay::On,
        );
        simlin_engine::errors::collect_formatted_errors(
            all_diags
                .iter()
                .filter(|d| matches!(d.severity, simlin_engine::db::DiagnosticSeverity::Error)),
            &project,
        )
        .errors
        .into_iter()
        .filter(|e| e.model_name.as_ref().is_none_or(|name| name == &model_name))
        .map(|e| (e.code, e.variable_name))
        .collect()
    };

    if let Some(given) = input.sim_specs {
        check_sim_specs(&given)?;
        let specs = sim_specs_over(given, &project);
        apply(
            &mut project,
            build_patch(&model_name, Some(specs), Vec::new()),
        )?;
    }
    let (operations, upsert_warnings) = apply_operations(
        &mut project,
        &model_name,
        input.operations.unwrap_or_default(),
    )?;
    let model_patch = build_patch(&model_name, None, operations).models.pop();

    let diagram_warning = if !dry_run && has_variable_ops {
        sync_diagram(&mut project, &model_name, model_patch.as_ref())
    } else {
        None
    };

    // One SimlinDb shared between the diagnostic gate and analyze_model
    // so salsa's caches are reused.
    let mut db = simlin_engine::db::SimlinDb::default();
    let sync = simlin_engine::db::sync_from_datamodel(&db, &project);
    let source_project = sync.project;

    // Collect post-edit diagnostics under the LTM overlay (GH #662), so LTM
    // advisory Warnings reach the caller.
    let all_diagnostics = simlin_engine::db::collect_all_diagnostics(
        &db,
        source_project,
        simlin_engine::db::LtmOverlay::On,
    );
    let post_formatted = simlin_engine::errors::collect_formatted_errors(
        all_diagnostics
            .iter()
            .filter(|d| matches!(d.severity, simlin_engine::db::DiagnosticSeverity::Error)),
        &project,
    );
    let post_edit_model_errors: Vec<_> = post_formatted
        .errors
        .iter()
        .filter(|e| e.model_name.as_ref().is_none_or(|name| name == &model_name))
        .collect();

    // Model-scoped non-fatal warnings (e.g. the LTM auto-flip advisory) to
    // include in the success response (GH #662).
    // What the edit's rewrite of the file leaves out of it comes first.
    let mut warnings = opened.warnings;
    warnings.extend(
        simlin_engine::errors::collect_formatted_errors(
            all_diagnostics
                .iter()
                .filter(|d| matches!(d.severity, simlin_engine::db::DiagnosticSeverity::Warning)),
            &project,
        )
        .errors
        .iter()
        .filter(|e| e.model_name.as_ref().is_none_or(|name| name == &model_name))
        .map(ErrorOutput::from),
    );
    warnings.extend(upsert_warnings);
    warnings.extend(diagram_warning);

    let has_new_errors = post_edit_model_errors
        .iter()
        .any(|e| !pre_edit_error_keys.contains(&(e.code, e.variable_name.clone())));

    if has_new_errors {
        let error_outputs: Vec<ErrorOutput> = post_edit_model_errors
            .iter()
            .map(|e| ErrorOutput::from(*e))
            .collect();
        return Err(AccessError::Validation {
            errors: error_outputs,
        });
    }

    // No discovery budget here (see the rationale in read_model.rs): EditModel
    // analyses the just-edited model for the MCP response, not a bulk run.
    let analysis = simlin_engine::analysis::analyze_model(
        &project,
        &mut db,
        source_project,
        &model_name,
        None,
    )
    .map_err(|e| AccessError::ParseError(anyhow::anyhow!("analysis failed: {e}")))?;
    let model = model_snapshot(&project, &model_name)?;

    // Pre-flight the on-disk writer before touching the backing store: a
    // project the format structurally cannot hold is rejected here as a
    // Validation error naming the violated invariant (the edit never lands),
    // and the lossiness warnings a save would report are known even on a dry
    // run.
    let export_warnings = preflight_export(&project, source_format)?;

    if dry_run {
        warnings.extend(export_warnings);
    } else {
        let saved = access
            .save(path, &project, source_format, Some(expected_version))
            .await?;
        // The writer's lossiness warnings (MDL today) ride the same field
        // as the model diagnostics: the write succeeded, but the agent has
        // to know a construct was degraded on disk to decide what to do
        // next. The store's own report is authoritative for what landed.
        warnings.extend(saved.warnings);
    }

    let agg_recovery_truncated = analysis.agg_recovery_truncated;
    let truncated = analysis.truncated;
    let enumeration_complete = analysis.enumeration_complete;
    let retained_loops = analysis.retained_loops;
    let universe_loops = analysis.universe_loops;
    let partitions: Vec<PartitionOutput> = analysis.partitions.iter().map(Into::into).collect();
    let loop_dominance: Vec<LoopDominanceSummary> = analysis
        .loop_dominance
        .into_iter()
        .map(Into::into)
        .collect();

    let dominant_loops_by_period: Vec<DominantPeriodOutput> = analysis
        .dominant_loops_by_period
        .into_iter()
        .map(Into::into)
        .collect();

    Ok(EditModelOutput {
        project_path: path.display().to_string(),
        model,
        time: analysis.time,
        loop_dominance,
        partitions,
        dominant_loops_by_period,
        agg_recovery_truncated,
        truncated,
        enumeration_complete,
        retained_loops,
        universe_loops,
        warnings,
        analysis_error: analysis.analysis_error,
        dry_run,
    })
}

/// Bring the named model's diagram in line with the patched model: its first
/// view is synced (incremental layout when a model patch is provided and the
/// view is non-empty, preserving existing element positions; a full layout
/// otherwise) and installed by [`install_synced_view`].
///
/// Returns the warning to report when the sync failed. A failed sync never
/// fails the edit -- the model data is correct -- but the agent has to know
/// the diagram no longer matches it.
fn sync_diagram(
    project: &mut simlin_base::datamodel::Project,
    model_name: &str,
    model_patch: Option<&ModelPatch>,
) -> Option<ErrorOutput> {
    let old_view = project
        .get_model(model_name)
        .and_then(|m| m.views.first())
        .map(|v| match v {
            simlin_base::datamodel::View::StockFlow(sf) => sf,
        });

    let synced = if let (Some(old_sf), Some(patch)) = (old_view, model_patch) {
        if !old_sf.elements.is_empty() {
            let old_sf = old_sf.clone();
            simlin_layout::incremental_layout(&old_sf, project, model_name, patch, None)
        } else {
            simlin_layout::generate_best_layout(project, model_name, None)
        }
    } else {
        simlin_layout::generate_best_layout(project, model_name, None)
    };

    install_synced_view(project, model_name, synced)
}

/// Install the result of syncing a model's first view.
///
/// A synced view replaces the first view only, keeping its zoom, and every
/// other view the model holds stays as it was: the layout syncs one view, and
/// a project can carry more (JSON and protobuf hold a list), which are the
/// author's and must not vanish because an agent edited the model.
///
/// A failed sync leaves every view as it was and returns a warning naming the
/// reason, so the agent learns the diagram still shows the model as it was
/// before this edit rather than reading a stale diagram as current.
fn install_synced_view(
    project: &mut simlin_base::datamodel::Project,
    model_name: &str,
    synced: Result<simlin_base::datamodel::StockFlow, String>,
) -> Option<ErrorOutput> {
    let mut layout = match synced {
        Ok(layout) => layout,
        Err(reason) => {
            return Some(ErrorOutput {
                code: simlin_base::common::ErrorCode::Generic.to_string(),
                message: format!(
                    "diagram sync: {reason}; the edit was applied, but the diagram was not \
                     updated and still shows the model as it was before this edit"
                ),
                model_name: Some(model_name.to_string()),
                variable_name: None,
                kind: "model".to_string(),
            });
        }
    };
    let model = project.get_model_mut(model_name)?;
    match model.views.first_mut() {
        Some(simlin_base::datamodel::View::StockFlow(first)) => {
            if first.zoom > 0.0 {
                layout.zoom = first.zoom;
            }
            *first = layout;
        }
        None => model
            .views
            .push(simlin_base::datamodel::View::StockFlow(layout)),
    }
    None
}

/// The simulation settings `given` asks for: what it leaves out is as the root
/// model runs now, since a caller who moves the end of the run has said
/// nothing of its time step or integration method.
fn sim_specs_over(given: ejson::SimSpecs, project: &Project) -> SimSpecs {
    let current = project
        .default_model()
        .and_then(|model| model.sim_specs.as_ref())
        .unwrap_or(&project.sim_specs);
    // A field left out reads as the JSON type's empty value.
    let (has_dt, has_method) = (!given.dt.is_empty(), !given.method.is_empty());
    let given = SimSpecs::from(given);
    SimSpecs {
        start: given.start,
        stop: given.stop,
        dt: if has_dt { given.dt } else { current.dt.clone() },
        save_step: given.save_step.or_else(|| current.save_step.clone()),
        sim_method: if has_method {
            given.sim_method
        } else {
            current.sim_method
        },
        time_units: given.time_units.or_else(|| current.time_units.clone()),
    }
}

/// Applies an edit's operations in order, and returns them as they landed,
/// with a warning for each upsert that could not keep what its variable held.
fn apply_operations(
    project: &mut Project,
    model_name: &str,
    operations: Vec<EditOperation>,
) -> Result<(Vec<ModelOperation>, Vec<ErrorOutput>), AccessError> {
    let mut landed = Vec::new();
    let mut warnings = Vec::new();
    for operation in operations {
        let mut operation = convert_operation(operation);
        // The variable as this operation finds it, which an earlier one may
        // have renamed, removed or changed.
        let stored = match &operation {
            ModelOperation::UpsertStock(stock) => Some(&stock.ident),
            ModelOperation::UpsertFlow(flow) => Some(&flow.ident),
            ModelOperation::UpsertAux(aux) => Some(&aux.ident),
            _ => None,
        }
        .and_then(|ident| project.get_model(model_name)?.get_variable(ident))
        .cloned();
        if let Some(stored) = &stored {
            keep_unsaid(&mut operation, stored);
        }
        apply(
            project,
            build_patch(model_name, None, vec![operation.clone()]),
        )?;
        landed.push(operation);

        let Some(stored) = stored else { continue };
        let now = project
            .get_model(model_name)
            .and_then(|model| model.get_variable(stored.get_ident()));
        let kept = now.map(options).unwrap_or_default();
        let lost: Vec<String> = options(&stored)
            .into_iter()
            .filter(|option| !kept.contains(option))
            .collect();
        if !lost.is_empty() {
            warnings.push(ErrorOutput {
                code: simlin_base::common::ErrorCode::Generic.to_string(),
                message: format!(
                    "upsert: '{}' lost what does not fit its new definition: {}",
                    stored.get_ident(),
                    lost.join(", ")
                ),
                model_name: Some(model_name.to_string()),
                variable_name: Some(stored.get_ident().to_string()),
                kind: "variable".to_string(),
            });
        }
    }
    Ok((landed, warnings))
}

/// Gives an upsert of `stored` what `stored` holds that the tool has no field
/// for, so that replacing a variable takes nothing the caller had no way to
/// say: a conveyor whose starting value changes is still a conveyor. A
/// variable of another kind keeps only what any kind has.
fn keep_unsaid(upsert: &mut ModelOperation, stored: &Variable) {
    let (equation, compat, ai_state, same_kind) = match upsert {
        ModelOperation::UpsertStock(stock) => (
            &mut stock.equation,
            &mut stock.compat,
            &mut stock.ai_state,
            matches!(stored, Variable::Stock(_)),
        ),
        ModelOperation::UpsertFlow(flow) => (
            &mut flow.equation,
            &mut flow.compat,
            &mut flow.ai_state,
            matches!(stored, Variable::Flow(_)),
        ),
        ModelOperation::UpsertAux(aux) => (
            &mut aux.equation,
            &mut aux.compat,
            &mut aux.ai_state,
            matches!(stored, Variable::Aux(_)),
        ),
        _ => return,
    };
    *ai_state = stored.get_ai_state();
    if !same_kind {
        compat.can_be_module_input = stored.compat().can_be_module_input;
        compat.visibility = stored.compat().visibility;
        return;
    }
    *compat = stored.compat().clone();
    if let (Equation::Arrayed(_, elements, _, _), Some(Equation::Arrayed(_, were, _, _))) =
        (equation, stored.get_equation())
    {
        let initials: IdentMap<CanonicalElementName, &Option<String>> = were
            .iter()
            .map(|(element, _, initial, _)| {
                (CanonicalElementName::from_subscript(element), initial)
            })
            .collect();
        for (element, _, initial, _) in elements {
            if let Some(was) = initials.get(&CanonicalElementName::from_subscript(element)) {
                initial.clone_from(was);
            }
        }
    }
}

/// The options a variable has that the tool has no field for, by the names
/// `ReadModel` shows them under (`compat`).
fn options(variable: &Variable) -> Vec<String> {
    let compat = match variable.clone() {
        Variable::Stock(stock) => ejson::Stock::from(stock).compat,
        Variable::Flow(flow) => ejson::Flow::from(flow).compat,
        Variable::Aux(aux) => ejson::Auxiliary::from(aux).compat,
        Variable::Module(module) => ejson::Module::from(module).compat,
    };
    let mut options: Vec<String> = match serde_json::to_value(compat) {
        Ok(serde_json::Value::Object(options)) => {
            options.into_iter().map(|(name, _)| name).collect()
        }
        _ => Vec::new(),
    };
    if let Some(Equation::Arrayed(_, elements, _, _)) = variable.get_equation()
        && elements.iter().any(|element| element.2.is_some())
    {
        options.push("activeInitial of its elements".to_string());
    }
    if matches!(variable, Variable::Module(_)) {
        options.push("the model it is an instance of".to_string());
    }
    options
}

fn apply(project: &mut Project, patch: ProjectPatch) -> Result<(), AccessError> {
    simlin_edit::apply_patch(project, patch).map_err(|e| {
        AccessError::ParseError(anyhow::anyhow!(
            "patch application failed: {}",
            crate::errors::engine_error_text(&e)
        ))
    })
}

/// An engine patch of the simulation settings, when there are any, and of
/// operations on one model.
fn build_patch(
    model_name: &str,
    sim_specs: Option<SimSpecs>,
    ops: Vec<ModelOperation>,
) -> ProjectPatch {
    let models = if ops.is_empty() {
        vec![]
    } else {
        vec![ModelPatch {
            name: model_name.to_string(),
            ops,
        }]
    };
    ProjectPatch {
        project_ops: sim_specs
            .map(ProjectOperation::SetSimSpecs)
            .into_iter()
            .collect(),
        models,
    }
}

/// Convert a curated `ArrayedEquationInput` to an `ejson::ArrayedEquation`,
/// filling in `compat: None` for the excluded field.
fn convert_arrayed_equation(a: ArrayedEquationInput) -> ejson::ArrayedEquation {
    // EXCEPT semantics: a default equation with per-element overrides.
    // When both are present, the default applies to unspecified elements.
    let has_except_default = if a.equation.is_some() && a.elements.is_some() {
        Some(true)
    } else {
        None
    };
    ejson::ArrayedEquation {
        dimensions: a.dimensions,
        equation: a.equation,
        compat: None,
        elements: a.elements.map(|els| {
            els.into_iter()
                .map(|el| ejson::ElementEquation {
                    subscript: el.subscript,
                    equation: el.equation,
                    compat: None,
                    graphical_function: el.graphical_function,
                })
                .collect()
        }),
        has_except_default,
    }
}

/// Convert a curated `EditOperation` to an engine `ModelOperation`.
///
/// Excluded fields (`uid`, `ai_state`, `compat`) are filled with engine
/// defaults (0 / None), over which `keep_unsaid` puts an existing variable's.
fn convert_operation(op: EditOperation) -> ModelOperation {
    match op {
        EditOperation::UpsertStock(s) => {
            let json_stock = ejson::Stock {
                uid: 0,
                name: s.name,
                initial_equation: s.initial_equation,
                units: s.units.unwrap_or_default(),
                inflows: s.inflows.unwrap_or_default(),
                outflows: s.outflows.unwrap_or_default(),
                documentation: s.documentation.unwrap_or_default(),
                arrayed_equation: s.arrayed_equation.map(convert_arrayed_equation),
                ai_state: None,
                compat: None,
                non_negative: false,
                can_be_module_input: false,
                is_public: false,
            };
            ModelOperation::UpsertStock(json_stock.into())
        }
        EditOperation::UpsertFlow(f) => {
            let json_flow = ejson::Flow {
                uid: 0,
                name: f.name,
                equation: f.equation,
                units: f.units.unwrap_or_default(),
                graphical_function: f.graphical_function,
                documentation: f.documentation.unwrap_or_default(),
                arrayed_equation: f.arrayed_equation.map(convert_arrayed_equation),
                ai_state: None,
                compat: None,
                non_negative: false,
                can_be_module_input: false,
                is_public: false,
            };
            ModelOperation::UpsertFlow(json_flow.into())
        }
        EditOperation::UpsertAuxiliary(a) => {
            let json_aux = ejson::Auxiliary {
                uid: 0,
                name: a.name,
                equation: a.equation,
                units: a.units.unwrap_or_default(),
                graphical_function: a.graphical_function,
                documentation: a.documentation.unwrap_or_default(),
                arrayed_equation: a.arrayed_equation.map(convert_arrayed_equation),
                ai_state: None,
                compat: None,
                can_be_module_input: false,
                is_public: false,
            };
            ModelOperation::UpsertAux(json_aux.into())
        }
        EditOperation::RemoveVariable(r) => ModelOperation::DeleteVariable { ident: r.name },
        EditOperation::RenameVariable(r) => ModelOperation::RenameVariable {
            from: r.from,
            to: r.to,
        },
        EditOperation::SetLoopName(input) => ModelOperation::SetLoopName {
            variables: input.variables,
            name: input.name,
            description: input.description,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{build_empty_project, default_sim_specs};

    /// Every arm of installing a sync's result: a synced view replaces a
    /// model's first view (keeping its zoom) and leaves the rest, is added to
    /// a model with no view, and a failed sync leaves the views as they were
    /// and reports why. How a sync fails is the layout's business; the warning
    /// is what this layer owes the agent whatever the reason.
    #[test]
    fn install_synced_view_arms() {
        use simlin_base::datamodel::View;
        let mut project = build_empty_project(default_sim_specs());
        simlin_edit::apply_patch(
            &mut project,
            build_patch(
                "main",
                None,
                vec![convert_operation(EditOperation::UpsertAuxiliary(
                    UpsertAuxiliaryInput {
                        name: "rate".into(),
                        equation: "0.1".into(),
                        units: None,
                        documentation: None,
                        graphical_function: None,
                        arrayed_equation: None,
                    },
                ))],
            ),
        )
        .expect("the patch applies");
        let synced = simlin_layout::generate_best_layout(&project, "main", None).expect("layout");
        let first = simlin_base::datamodel::StockFlow {
            elements: Vec::new().into(),
            zoom: 2.0,
            ..synced.clone()
        };
        let second = simlin_base::datamodel::StockFlow {
            zoom: 0.5,
            ..synced.clone()
        };

        project.models[0].views = vec![
            View::StockFlow(first.clone()),
            View::StockFlow(second.clone()),
        ];
        assert!(install_synced_view(&mut project, "main", Ok(synced.clone())).is_none());
        let kept_zoom = simlin_base::datamodel::StockFlow {
            zoom: 2.0,
            ..synced.clone()
        };
        assert!(
            project.models[0].views
                == vec![View::StockFlow(kept_zoom), View::StockFlow(second.clone())],
            "the first view is replaced at its zoom, the second is untouched"
        );

        project.models[0].views = Vec::new();
        assert!(install_synced_view(&mut project, "main", Ok(synced.clone())).is_none());
        assert!(project.models[0].views == vec![View::StockFlow(synced.clone())]);

        let before = vec![View::StockFlow(first), View::StockFlow(second)];
        project.models[0].views = before.clone();
        let warning = install_synced_view(&mut project, "main", Err("no room".into()))
            .expect("a failed sync is reported");
        assert!(
            project.models[0].views == before,
            "a failed sync changes no view"
        );
        assert_eq!(warning.code, "generic");
        assert_eq!(warning.kind, "model");
        assert_eq!(warning.model_name.as_deref(), Some("main"));
        assert_eq!(warning.variable_name, None);
        assert!(
            warning.message.starts_with("diagram sync: no room;"),
            "{}",
            warning.message
        );
    }

    #[test]
    fn convert_arrayed_equation_infers_except_default() {
        let input = ArrayedEquationInput {
            dimensions: vec!["DimA".to_string()],
            equation: Some("default_eq".to_string()),
            elements: Some(vec![ElementEquationInput {
                subscript: "A1".to_string(),
                equation: "override_eq".to_string(),
                graphical_function: None,
            }]),
        };
        let result = convert_arrayed_equation(input);
        assert_eq!(result.has_except_default, Some(true));
    }

    #[test]
    fn convert_arrayed_equation_no_except_without_both() {
        let input = ArrayedEquationInput {
            dimensions: vec!["DimA".to_string()],
            equation: Some("eq".to_string()),
            elements: None,
        };
        assert_eq!(convert_arrayed_equation(input).has_except_default, None);

        let input = ArrayedEquationInput {
            dimensions: vec!["DimA".to_string()],
            equation: None,
            elements: Some(vec![ElementEquationInput {
                subscript: "A1".to_string(),
                equation: "eq".to_string(),
                graphical_function: None,
            }]),
        };
        assert_eq!(convert_arrayed_equation(input).has_except_default, None);
    }

    /// `convert_operation` is a six-way dispatch over `EditOperation`, and
    /// each arm both selects a `ModelOperation` variant and carries the
    /// caller's fields across. The rows are derived from `EditOperation`'s
    /// variant list, not sampled from it: a seventh variant added there needs a
    /// seventh row here. `ModelOperation` is the wider enum (it also carries
    /// operations the MCP surface does not expose), so the match keeps a
    /// catch-all -- reaching it means an arm mapped to the wrong family.
    #[test]
    fn convert_operation_maps_every_edit_operation() {
        let ops = vec![
            EditOperation::UpsertStock(UpsertStockInput {
                name: "population".into(),
                initial_equation: "100".into(),
                units: Some("people".into()),
                inflows: Some(vec!["births".into()]),
                outflows: Some(vec!["deaths".into()]),
                documentation: None,
                arrayed_equation: None,
            }),
            EditOperation::UpsertFlow(UpsertFlowInput {
                name: "births".into(),
                equation: "population * 0.1".into(),
                units: Some("people/year".into()),
                documentation: None,
                graphical_function: None,
                arrayed_equation: None,
            }),
            EditOperation::UpsertAuxiliary(UpsertAuxiliaryInput {
                name: "rate".into(),
                equation: "0.1".into(),
                units: None,
                documentation: None,
                graphical_function: None,
                arrayed_equation: None,
            }),
            EditOperation::RemoveVariable(RemoveVariableInput {
                name: "deaths".into(),
            }),
            EditOperation::RenameVariable(RenameVariableInput {
                from: "rate".into(),
                to: "growth rate".into(),
            }),
            EditOperation::SetLoopName(SetLoopNameInput {
                variables: vec!["population".into(), "births".into()],
                name: "Growth Loop".into(),
                description: Some("reinforcing growth".into()),
            }),
        ];

        for op in ops {
            match convert_operation(op) {
                ModelOperation::UpsertStock(stock) => {
                    assert_eq!(stock.ident, "population");
                    assert_eq!(stock.inflows, vec!["births"]);
                    assert_eq!(stock.outflows, vec!["deaths"]);
                    assert_eq!(stock.units.as_deref(), Some("people"));
                }
                ModelOperation::UpsertFlow(flow) => {
                    assert_eq!(flow.ident, "births");
                    assert_eq!(flow.units.as_deref(), Some("people/year"));
                }
                ModelOperation::UpsertAux(aux) => {
                    assert_eq!(aux.ident, "rate");
                    // An omitted `units` must arrive as absent, not as "".
                    assert_eq!(aux.units, None);
                }
                // The one arm that changes operation FAMILY: a "remove"
                // request becomes a DeleteVariable, not an upsert.
                ModelOperation::DeleteVariable { ident } => {
                    assert_eq!(ident, "deaths");
                }
                ModelOperation::RenameVariable { from, to } => {
                    assert_eq!(from, "rate");
                    assert_eq!(to, "growth rate");
                }
                ModelOperation::SetLoopName {
                    variables,
                    name,
                    description,
                } => {
                    assert_eq!(variables, vec!["population", "births"]);
                    assert_eq!(name, "Growth Loop");
                    assert_eq!(description.as_deref(), Some("reinforcing growth"));
                }
                _ => panic!("an EditOperation mapped to an unexpected ModelOperation family"),
            }
        }
    }
}
