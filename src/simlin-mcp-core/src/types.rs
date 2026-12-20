// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! MCP-facing input/output types shared between tools.
//!
//! All `#[serde(rename_all = "camelCase")]` attributes are deliberate
//! wire-format choices preserved from the pre-refactor `simlin-mcp`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use simlin_base::datamodel;
use simlin_formats::json as ejson;

use crate::errors::AccessError;

/// Identifies how a model file was parsed so write-back can use the same
/// format.  `Xmile` covers `.stmx`, `.xmile`, and `.xml`; `Mdl` is a Vensim
/// `.mdl` file, read by the engine's MDL parser and written back in place by
/// its MDL writer (`simlin_formats::to_mdl_with_warnings`); the JSON variants
/// are distinguished by content rather than extension (`models` vs
/// `variables` at the top level).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Xmile,
    Mdl,
    NativeJson,
    SdaiJson,
}

/// The JSON of the model an analysis of `model_name` is of, without its
/// diagrams.
pub(crate) fn model_snapshot(
    project: &datamodel::Project,
    model_name: &str,
) -> Result<ejson::Model, AccessError> {
    let model = simlin_engine::loops::analyzed_model(project, model_name)
        .map_err(|e| AccessError::ParseError(anyhow::anyhow!("analysis failed: {e}")))?;
    let mut snapshot: ejson::Model = model.clone().into();
    snapshot.views.clear();
    Ok(snapshot)
}

/// Convert the MDL writer's lossiness warnings into the wire `ErrorOutput`
/// shape so they ride the same `warnings` field as the engine's other
/// non-fatal diagnostics.
///
/// An `ExportWarning` carries only a message naming the affected variable,
/// dimension, or group; there is no engine `ErrorCode` for lossiness, so
/// each rides the `generic` code (the same choice libsimlin makes for
/// `simlin_project_serialize_mdl`, so pysimlin and MCP report the same
/// thing).  The message is prefixed with `MDL export:` so an agent can tell a
/// degraded-on-disk construct from a model diagnostic.  The warning is scoped
/// to the project's single non-macro model, which is the only model an MDL
/// file can hold.
pub(crate) fn mdl_export_warnings_to_outputs(
    project: &datamodel::Project,
    warnings: &[simlin_formats::mdl::ExportWarning],
) -> Vec<ErrorOutput> {
    warnings
        .iter()
        .map(|w| mdl_export_output(project, &w.message))
        .collect()
}

/// The wire shape of an MDL writer *hard error* (a project Vensim structurally
/// cannot hold: more than one non-macro model, an ordinary Module variable).
/// Same code/kind/prefix as the warnings so a client renders both channels
/// uniformly; callers put it in a `Validation` error so the edit is rejected
/// with the violated invariant named, rather than an opaque write failure.
fn mdl_export_error_to_output(
    project: &datamodel::Project,
    err: &simlin_base::Error,
) -> ErrorOutput {
    let detail = err.details.as_deref().unwrap_or("export failed");
    mdl_export_output(project, strip_mdl_export_lead_in(detail))
}

/// The engine's hard-error messages sometimes open with their own
/// "MDL export ..." lead-in; `mdl_export_output` adds the wire prefix, so
/// drop the engine's to avoid "MDL export: MDL export cannot ...".
fn strip_mdl_export_lead_in(detail: &str) -> &str {
    detail
        .strip_prefix("MDL export: ")
        .or_else(|| detail.strip_prefix("MDL export "))
        .unwrap_or(detail)
}

fn mdl_export_output(project: &datamodel::Project, message: &str) -> ErrorOutput {
    let model_name = project
        .models
        .iter()
        .find(|m| m.macro_spec.is_none())
        .map(|m| m.name.clone());
    ErrorOutput {
        code: simlin_base::common::ErrorCode::Generic.to_string(),
        message: format!("MDL export: {message}"),
        model_name,
        variable_name: None,
        kind: "model".to_string(),
    }
}

/// Dry-run the on-disk writer for `format` without producing bytes: the
/// lossiness warnings a save would report, or the `Validation` error a save
/// would fail with. Only the MDL writer has either today; every other format
/// is lossless and returns an empty list.
///
/// `edit_model` calls this on a dry run so an agent can preview what a real
/// save would degrade, and before a real save so a structurally
/// unrepresentable project is rejected as a `Validation` error before the
/// backing store is touched.
pub(crate) fn preflight_export(
    project: &datamodel::Project,
    format: SourceFormat,
) -> Result<Vec<ErrorOutput>, crate::errors::AccessError> {
    match format {
        SourceFormat::Mdl => match simlin_formats::to_mdl_with_warnings(project) {
            Ok((_text, warnings)) => Ok(mdl_export_warnings_to_outputs(project, &warnings)),
            Err(e) => Err(crate::errors::AccessError::Validation {
                errors: vec![mdl_export_error_to_output(project, &e)],
            }),
        },
        SourceFormat::Xmile | SourceFormat::NativeJson | SourceFormat::SdaiJson => Ok(Vec::new()),
    }
}

/// The simulation settings an edit changes. What is left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SimSpecsChange {
    #[serde(default)]
    pub start_time: Option<f64>,
    #[serde(default)]
    pub end_time: Option<f64>,
    /// The time step: a number, or a fraction such as 1/4.
    #[serde(default)]
    pub dt: Option<String>,
    /// The time between saved values.
    #[serde(default)]
    pub save_step: Option<f64>,
    /// euler, rk2 or rk4.
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub time_units: Option<String>,
}

impl SimSpecsChange {
    /// `current` with these changes, or why no run could be made by it.
    pub(crate) fn over(
        self,
        current: &datamodel::SimSpecs,
    ) -> Result<datamodel::SimSpecs, AccessError> {
        let has_method = self.method.as_deref().is_some_and(|name| !name.is_empty());
        let has_dt = self.dt.as_deref().is_some_and(|dt| !dt.is_empty());
        if self.save_step == Some(0.0) {
            return Err(refused("saveStep must be greater than 0"));
        }
        let mut given = given_sim_specs(ejson::SimSpecs {
            start_time: self.start_time.unwrap_or(current.start),
            end_time: self.end_time.unwrap_or(current.stop),
            dt: self.dt.unwrap_or_default(),
            save_step: self.save_step.unwrap_or_default(),
            method: self.method.unwrap_or_default(),
            time_units: self.time_units.unwrap_or_default(),
        })?;
        if !has_dt {
            given.dt = current.dt.clone();
        }
        if !has_method {
            given.sim_method = current.sim_method;
        }
        given.save_step = given.save_step.or_else(|| current.save_step.clone());
        given.time_units = given.time_units.or_else(|| current.time_units.clone());
        check_a_run(&given)?;
        Ok(given)
    }
}

fn refused(reason: impl std::fmt::Display) -> AccessError {
    AccessError::ParseError(anyhow::anyhow!("simSpecs: {reason}"))
}

/// `specs` as the engine holds them. A method or time step that is none is
/// refused: the JSON reader takes an unknown method as Euler's and a time step
/// that is no number as 1, which a caller would not see.
fn given_sim_specs(specs: ejson::SimSpecs) -> Result<datamodel::SimSpecs, AccessError> {
    if !specs.method.is_empty() && datamodel::SimMethod::named(&specs.method).is_none() {
        return Err(refused(format!(
            "there is no integration method '{}'; use euler, rk2 or rk4",
            specs.method
        )));
    }
    let dt = specs.dt.strip_prefix("1/").unwrap_or(&specs.dt);
    if !dt.is_empty() && dt.parse::<f64>().is_err() {
        return Err(refused(format!(
            "dt '{}' is not a number or a fraction such as 1/4",
            specs.dt
        )));
    }
    Ok(specs.into())
}

/// Refuses settings no run can be made by, for the engine's own reason
/// (`Specs::refusal`) or because one of them has no end: the engine would run
/// the first step alone.
fn check_a_run(specs: &datamodel::SimSpecs) -> Result<(), AccessError> {
    let run = simlin_base::results::Specs::from(specs);
    if let Some(reason) = run.refusal() {
        return Err(refused(reason));
    }
    let save_step = specs.save_step.as_ref().map(|step| match step {
        datamodel::Dt::Dt(step) => *step,
        datamodel::Dt::Reciprocal(parts) => 1.0 / parts,
    });
    for (setting, value) in [
        ("startTime", run.start),
        ("endTime", run.stop),
        ("dt", run.dt),
        ("saveStep", save_step.unwrap_or(run.dt)),
    ] {
        if !value.is_finite() {
            return Err(refused(format!("{setting} must be a finite number")));
        }
    }
    if save_step.is_some_and(|step| step <= 0.0) {
        return Err(refused("saveStep must be greater than 0"));
    }
    Ok(())
}

/// Refuses simulation settings for a new model that say something Simlin would
/// not run.
pub(crate) fn check_sim_specs(specs: &ejson::SimSpecs) -> Result<(), AccessError> {
    check_a_run(&given_sim_specs(specs.clone())?)
}

/// The sim-specs a new model gets when the caller supplies none: a sensible
/// end-time, a small dt for accuracy, a save-step that aligns with dt
/// boundaries, and the most universally accepted integrator (Euler).
/// `CreateModelInput`'s schema description documents these values to clients.
pub(crate) fn default_sim_specs() -> ejson::SimSpecs {
    ejson::SimSpecs {
        start_time: 0.0,
        end_time: 100.0,
        dt: "0.25".to_string(),
        save_step: 1.0,
        method: "euler".to_string(),
        time_units: String::new(),
    }
}

/// Build a minimal valid `datamodel::Project`: the given sim-specs and one
/// empty model named `main`.
pub(crate) fn build_empty_project(sim_specs: ejson::SimSpecs) -> datamodel::Project {
    let json_models = vec![ejson::Model {
        name: "main".to_string(),
        stocks: vec![],
        flows: vec![],
        auxiliaries: vec![],
        modules: vec![],
        sim_specs: None,
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    }];

    let json_project = ejson::Project {
        name: String::new(),
        sim_specs,
        models: json_models,
        dimensions: vec![],
        units: vec![],
        source: None,
    };

    json_project.into()
}

/// Rounds a float to 3 significant figures via scientific-notation round-trip.
/// Mirrors Go's `strconv.FormatFloat(v, 'g', 3, 64)` behavior.
fn round_sig_figs_3(v: f64) -> f64 {
    if v == 0.0 {
        return 0.0;
    }
    let s = format!("{:.2e}", v);
    s.parse::<f64>().unwrap_or(v)
}

/// Serializes a single float rounded to 3 significant figures, matching
/// `serialize_importance`'s per-element rounding for scalar fields.
fn serialize_sig_figs_3<S: serde::Serializer>(
    value: &f64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64(round_sig_figs_3(*value))
}

/// Serializes an importance array with values rounded to 3 significant figures,
/// reducing token count in MCP tool output.
fn serialize_importance<S: serde::Serializer>(
    values: &[f64],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = serializer.serialize_seq(Some(values.len()))?;
    for &v in values {
        seq.serialize_element(&round_sig_figs_3(v))?;
    }
    seq.end()
}

/// A loop of a run, or those that the elements of an array have alike as one.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopDominanceSummary {
    pub loop_id: String,
    pub name: Option<String>,
    pub polarity: String,
    pub variables: Vec<String>,
    /// Per-timestep SIGNED partition-relative loop score in `[-1, 1]` (the
    /// engine's `LoopSummary::share`): the loop's share of its cycle
    /// partition's total |loop score|, sign preserved.  Comparable across
    /// loops/partitions, so a larger `|importance|` means a more dominant loop.
    /// Empty for a loop that has no score.
    #[serde(serialize_with = "serialize_importance")]
    pub importance: Vec<f64>,
    /// Why the loop has no score, as "passes a leak", elided where it has one: the
    /// method has no rule for what it passes.  What such a loop did is not known, and
    /// no other's `importance` counts it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_scored: Option<String>,
    /// How many loops it is, and those by themselves, the most important first:
    /// elided for one loop.  `elements` has fewer than `loops` where some did too
    /// little to speak of or there were too many ([`MAX_ELEMENTS`]).
    #[serde(skip_serializing_if = "is_one")]
    pub loops: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<LoopDominanceSummary>,
    /// Polarity-confidence ratio in `[0.0, 1.0]` (GH #495): `1.0` for a clean
    /// reinforcing/balancing loop, below 1.0 for a mixed-sign
    /// `mostlyReinforcing`/`mostlyBalancing` loop, `0.0` for `undetermined`.
    /// Rounded to 3 significant figures like `importance` to keep MCP output
    /// compact; additive so existing clients see the new field but the prior
    /// shape is unchanged.
    #[serde(serialize_with = "serialize_sig_figs_3")]
    pub polarity_confidence: f64,
    /// RESULT-SCOPED index into the analyze output's `partitions` list naming
    /// this loop's cycle partition, or absent (`None`) for a loop with no
    /// parent-level partition.  Indices are dense and in first-appearance order
    /// over `loopDominance`; they are NOT stable across edits -- key on a
    /// `PartitionOutput.stocks` set for a durable identity.  Additive and
    /// elided when absent so the prior wire shape is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partition: Option<usize>,
}

/// The most loops of single elements that one answer has: each comes with a number
/// for every step, and an array can have thousands.
const MAX_ELEMENTS: usize = 200;

/// Keeps the elements' loops that did the most, whichever loops they are of.
fn keep_strongest_elements(loops: &mut [simlin_engine::loops::LoopSummary], most: usize) {
    let mut means: Vec<f64> = loops
        .iter()
        .flat_map(|l| l.elements.iter().map(|e| e.mean))
        .collect();
    if means.len() <= most {
        return;
    }
    means.sort_by(|a, b| b.total_cmp(a));
    let (least, mut left) = (means[most - 1], most);
    // Those above the last one's are fewer than there is room for, and of those
    // that are as strong the first have the rest.
    let above = means.partition_point(|mean| *mean > least);
    left -= above;
    for l in loops {
        l.elements.retain(|e| {
            let is_even = e.mean == least && left > 0;
            left -= usize::from(is_even);
            e.mean > least || is_even
        });
    }
}

fn is_one(n: &usize) -> bool {
    *n == 1
}

impl From<simlin_engine::loops::LoopSummary> for LoopDominanceSummary {
    fn from(ls: simlin_engine::loops::LoopSummary) -> Self {
        use simlin_engine::loops::LoopPolarity;
        // The names of the Loops That Matter literature's R, B, Rux, Bux and U,
        // spelled out. `simlin-mcp/src/instructions.md` and
        // `skills/loop-dominance.md` explain them to an agent.
        let polarity = match ls.polarity {
            LoopPolarity::Reinforcing => "reinforcing",
            LoopPolarity::Balancing => "balancing",
            LoopPolarity::MostlyReinforcing => "mostly_reinforcing",
            LoopPolarity::MostlyBalancing => "mostly_balancing",
            LoopPolarity::Undetermined => "undetermined",
        };
        Self {
            variables: ls.variables(),
            loop_id: ls.id,
            name: ls.name,
            polarity: polarity.to_string(),
            importance: ls.share,
            not_scored: ls.not_scored,
            loops: ls.loops,
            elements: ls.elements.into_iter().map(Into::into).collect(),
            polarity_confidence: ls.polarity_confidence,
            partition: ls.partition,
        }
    }
}

/// One cycle partition referenced by an analyze result's loops: a group of
/// stocks connected by feedback, within which relative loop scores are
/// comparable.  Lets a client group loops partition-by-partition.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionOutput {
    /// The partition's stock names (element-level for arrayed models, e.g.
    /// `population[nyc]`), sorted lexicographically.  This SET is the durable
    /// per-result identity.
    pub stocks: Vec<String>,
    /// Number of loops in the returned `loopDominance` list that belong to
    /// this partition.
    pub loop_count: usize,
}

/// A time interval during which specific loops dominate model behavior.
///
/// Dominance is computed WITHIN a cycle partition (GH #998): a loop's
/// importance is its share of its own partition's total, so cross-partition
/// ranking is not well-defined.  `partition` says which partition the period
/// describes (indexing the result's `partitions` list, the same space as
/// `LoopDominanceSummary::partition`).  A partition in which elements of an
/// array meet in a total has none: each element's loop is then a small part of
/// what limits them all, and no loop leads.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DominantPeriodOutput {
    pub dominant_loops: Vec<String>,
    pub start_time: f64,
    pub end_time: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partition: Option<usize>,
    /// Which loop led in which elements of an array (`r1 in north; b2 in south`),
    /// where they go their own way and were not led by the same one:
    /// `dominantLoops` are then what leads on average, which may be true of none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elements_differ: Option<String>,
}

impl From<simlin_engine::loops::DominantPeriod> for DominantPeriodOutput {
    fn from(dp: simlin_engine::loops::DominantPeriod) -> Self {
        Self {
            dominant_loops: dp.dominant_loops,
            start_time: dp.start,
            end_time: dp.end,
            partition: dp.partition,
            elements_differ: dp.elements_differ,
        }
    }
}

/// The feedback loops of a run of the model as it is, which both ReadModel and
/// EditModel answer with.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopsOutput {
    pub time: Vec<f64>,
    /// The loops, the most important first, and last those of the model that never
    /// acted in the run: at most some 200.  The loops that the elements of an array
    /// have alike are one, with each in it.
    pub loop_dominance: Vec<LoopDominanceSummary>,
    /// The cycle partitions referenced by `loopDominance` (each summary's
    /// `partition` indexes this list).  Elided when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partitions: Vec<PartitionOutput>,
    pub dominant_loops_by_period: Vec<DominantPeriodOutput>,
    /// Whether `loopDominance` leaves none out but those that never held a
    /// thousandth of what went on in their partition.  Always serialized: a reader
    /// that cannot see it cannot tell a whole answer from one cut short.
    pub complete: bool,
    /// How many loops there would be with none left out.  More than `loopDominance`
    /// has where there are too many to list: it then has the leading loops of each
    /// partition and step, and fills up with the most important of the others.
    /// Elided where nobody counted them, since there were too many to look at, or some
    /// with no score are not listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_loops: Option<usize>,
    /// Loops were scored at the first step in `time` and at every so many after it;
    /// at the others `importance` is that of the last one scored.  Elided when each
    /// was.
    #[serde(skip_serializing_if = "is_one")]
    pub scored_every: usize,
    /// What there is to say of the scores: why no loop has one, where none was active,
    /// as in a model at rest, and `loopDominance` has the loops of the model's
    /// equations; and that every `importance` is of the loops that have a score, where
    /// others have none.  Elided otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why there are no loops, when the model does not compile or run (GH #660).
    /// Elided when it does, and an empty `loopDominance` then means that the model
    /// has none that acted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis_error: Option<String>,
}

impl LoopsOutput {
    /// Runs the model `name` of a project and finds the loops of the run.
    pub fn of(project: &datamodel::Project, name: &str) -> LoopsOutput {
        let compilation = simlin_engine::simulation::Compilation::new(project, name);
        simlin_engine::loops::analyze(&compilation, None).into()
    }
}

impl From<simlin_engine::loops::LoopAnalysis> for LoopsOutput {
    fn from(analysis: simlin_engine::loops::LoopAnalysis) -> LoopsOutput {
        let mut list = analysis.list();
        keep_strongest_elements(&mut list.loops, MAX_ELEMENTS);
        LoopsOutput {
            complete: list.is_whole(),
            total_loops: list.total,
            scored_every: analysis.every,
            note: analysis.note(),
            loop_dominance: list.loops.into_iter().map(Into::into).collect(),
            partitions: list
                .partitions
                .into_iter()
                .map(|p| PartitionOutput {
                    stocks: p.stocks,
                    loop_count: p.loop_count,
                })
                .collect(),
            dominant_loops_by_period: list.periods.into_iter().map(Into::into).collect(),
            time: analysis.time,
            analysis_error: analysis.error,
        }
    }
}

/// Structured error detail included in EditModel error responses.
///
/// Converts engine `FormattedError` into a serializable type suitable for
/// MCP structured content, so LLM clients can programmatically inspect
/// what went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorOutput {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable_name: Option<String>,
    pub kind: String,
}

impl From<&simlin_engine::errors::FormattedError> for ErrorOutput {
    fn from(fe: &simlin_engine::errors::FormattedError) -> Self {
        use simlin_engine::errors::FormattedErrorKind;
        let kind = match fe.kind {
            FormattedErrorKind::Project => "project",
            FormattedErrorKind::Model => "model",
            FormattedErrorKind::Variable => "variable",
            FormattedErrorKind::Units => "units",
            FormattedErrorKind::Simulation => "simulation",
        };
        Self {
            code: fe.code.to_string(),
            message: fe.message.clone().unwrap_or_default(),
            model_name: fe.model_name.clone(),
            variable_name: fe.variable_name.clone(),
            kind: kind.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_snapshot_views_are_empty() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test/logistic_growth_ltm/logistic_growth.stmx"
        );
        let file = std::fs::File::open(path).expect("failed to open test fixture");
        let project = simlin_formats::open_xmile(&mut std::io::BufReader::new(file))
            .expect("failed to parse XMILE");
        let snapshot = model_snapshot(&project, "main").expect("the model is there");

        assert!(
            snapshot.views.is_empty(),
            "model snapshot must have empty views, got {}",
            snapshot.views.len()
        );
    }

    /// What there is of a run's loops says itself whether it is all there is: of
    /// too many to list how many there are, of a search that was stopped that nobody
    /// knows, and which steps were scored.
    #[test]
    fn an_answer_says_what_loops_it_leaves_out() {
        use simlin_engine::simulation::Simulation;
        use simlin_engine::test_common::TestProject;
        // Stocks that all feed each other, 125,656 loops of nine and ten times that
        // of ten.
        let dense = |n: usize| {
            let project = TestProject::new("dense").with_sim_time(0.0, 5.0, 1.0);
            (0..n).fold(project, |project, i| {
                let others = (0..n).filter(|&j| j != i);
                let sum: Vec<String> = others
                    .map(|j| format!("s{j} * {}0.0{}", ["", "-"][j % 2], 2 + (i + 2 * j) % 3))
                    .collect();
                let (stock, flow) = (format!("s{i}"), format!("f{i}"));
                project
                    .stock(&stock, "10", &[&flow], &[], None)
                    .flow(&flow, &sum.join(" + "), None)
            })
        };
        let told = |project: &datamodel::Project, goes_on: bool| {
            let simulation = Simulation::compile(project, "main").expect("it compiles");
            let mut run = simulation.run().expect("it runs");
            run.run_to_end().expect("it runs");
            let history = run.history().expect("it has one");
            let loops = simulation.loops_of(&history, &mut || goes_on);
            loops.expect("its loops")
        };
        let on_the_wire = |loops: LoopsOutput| {
            let count = loops.loop_dominance.len();
            let value = serde_json::to_value(&loops).unwrap();
            (
                count,
                value["complete"].clone(),
                value.get("totalLoops").cloned(),
            )
        };
        let (listed, complete, total) = on_the_wire(told(&dense(9).build_datamodel(), true).into());
        assert_eq!((listed, complete), (200, false.into()));
        assert!(
            total.as_ref().and_then(|t| t.as_u64()) > Some(200),
            "{total:?}"
        );
        let stopped = on_the_wire(told(&dense(10).build_datamodel(), false).into());
        assert!(stopped.0 > 0);
        assert_eq!((stopped.1, stopped.2), (false.into(), None));

        // Of a model at rest it is said that no loop was active.
        let note = |first: &str| {
            let seeks = TestProject::new("seeks")
                .with_sim_time(0.0, 5.0, 1.0)
                .stock("level", first, &["inflow"], &[], None)
                .flow("inflow", "(100 - level) / 5", None)
                .build_datamodel();
            let value = serde_json::to_value(LoopsOutput::of(&seeks, "main")).unwrap();
            assert_eq!(value["loopDominance"].as_array().unwrap().len(), 1);
            value.get("note").cloned()
        };
        assert!(note("100").is_some_and(|n| n.as_str().unwrap().contains("No loop was active")));
        assert_eq!(note("50"), None);

        let regions = TestProject::new("regions")
            .with_sim_time(0.0, 5.0, 1.0)
            .named_dimension("region", &["north", "south"])
            .array_stock("people[region]", "10", &["births"], &[], None)
            .array_flow("births[region]", "people * 0.1", None)
            .aux("rate", "0.1", None)
            .stock("level", "10", &["growth"], &[], None)
            .flow("growth", "level * rate", None)
            .build_datamodel();
        let of_elements = LoopsOutput::of(&regions, "main");
        let value = serde_json::to_value(&of_elements).unwrap();
        assert_eq!(
            (&value["complete"], &value["totalLoops"]),
            (&true.into(), &2.into())
        );
        assert!(value.get("scoredEvery").is_none());
        let loops = value["loopDominance"].as_array().unwrap();
        let of = |name: &str| {
            let is_it = |l: &&serde_json::Value| l["variables"][1] == name;
            loops.iter().find(is_it).unwrap()
        };
        let people = of("people");
        assert_eq!(people["loops"], 2);
        let elements = people["elements"].as_array().unwrap();
        let ids: Vec<&serde_json::Value> = elements.iter().map(|e| &e["loopId"]).collect();
        let id = people["loopId"].as_str().unwrap();
        assert_eq!(ids, [&format!("{id}[north]"), &format!("{id}[south]")]);
        assert_eq!(elements[0]["importance"].as_array().unwrap().len(), 6);
        assert!(of("level").get("loops").is_none() && of("level").get("elements").is_none());

        // Where the elements have other leaders than each other, it is said which.
        let periods = |of: &LoopsOutput| {
            let all = serde_json::to_value(of).unwrap()["dominantLoopsByPeriod"].take();
            all.as_array().unwrap().clone()
        };
        let all = periods(&of_elements);
        assert!(!all.is_empty() && all.iter().all(|p| p.get("elementsDiffer").is_none()));
        let apart = TestProject::new("apart")
            .with_sim_time(0.0, 5.0, 1.0)
            .named_dimension("region", &["north", "south"])
            .array_with_ranges("rate[region]", vec![("north", "0.3"), ("south", "0.05")])
            .array_stock("people[region]", "10", &["births"], &["deaths"], None)
            .array_flow("births[region]", "people * rate", None)
            .array_flow("deaths[region]", "people * 0.1", None)
            .build_datamodel();
        let all = periods(&LoopsOutput::of(&apart, "main"));
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["elementsDiffer"], "r2 in north; b1 in south");

        // Of an array of many elements those that do the most are listed.
        let names: Vec<String> = (0..260).map(|i| format!("e{i}")).collect();
        let names: Vec<&str> = names.iter().map(|n| &n[..]).collect();
        let many = TestProject::new("many")
            .with_sim_time(0.0, 5.0, 1.0)
            .named_dimension("place", &names)
            .array_aux("rate[place]", "0.05 + place / 1000")
            .array_stock("people[place]", "10", &["births"], &["deaths"], None)
            .array_flow("births[place]", "people * rate", None)
            .array_flow("deaths[place]", "people * 0.05", None)
            .build_datamodel();
        let listed = LoopsOutput::of(&many, "main").loop_dominance;
        assert_eq!(
            listed.iter().map(|l| l.loops).collect::<Vec<_>>(),
            [260, 260]
        );
        let elements = listed.iter().flat_map(|l| &l.elements);
        let share = |l: &LoopDominanceSummary| l.importance[5].abs();
        let least = elements.clone().map(share).fold(1.0, f64::min);
        assert_eq!(elements.clone().count(), 200);
        assert!(
            least > 0.6
                && elements
                    .clone()
                    .all(|e| e.loop_id.starts_with(&listed[0].loop_id))
        );

        let mut long = told(&regions, true);
        long.every = 3;
        let value = serde_json::to_value(LoopsOutput::from(long)).unwrap();
        assert_eq!(value["scoredEvery"], 3);
    }

    #[test]
    fn build_empty_project_has_one_model_named_main_with_no_variables() {
        let project = build_empty_project(default_sim_specs());
        assert_eq!(
            project.models.len(),
            1,
            "empty project must contain exactly one model"
        );
        let main = &project.models[0];
        assert_eq!(main.name.as_str(), "main");
        assert!(main.variables.is_empty(), "main must have no variables");
        assert!(main.views.is_empty(), "main must have no views");
    }

    #[test]
    fn default_sim_specs_are_the_documented_ones() {
        // The values `CreateModelInput::sim_specs` promises clients.
        let project = build_empty_project(default_sim_specs());
        let specs = &project.sim_specs;
        assert_eq!(specs.start, 0.0);
        assert_eq!(specs.stop, 100.0);
        assert_eq!(specs.dt, simlin_base::datamodel::Dt::Dt(0.25));
        assert_eq!(specs.save_step, Some(simlin_base::datamodel::Dt::Dt(1.0)));
        assert_eq!(specs.sim_method, simlin_base::datamodel::SimMethod::Euler);
    }

    #[test]
    fn build_empty_project_carries_caller_sim_specs() {
        let custom = ejson::SimSpecs {
            start_time: 5.0,
            end_time: 50.0,
            dt: "0.5".to_string(),
            save_step: 2.0,
            method: "rk4".to_string(),
            time_units: "weeks".to_string(),
        };
        let project = build_empty_project(custom);
        assert_eq!(project.sim_specs.start, 5.0);
        assert_eq!(project.sim_specs.stop, 50.0);
        assert_eq!(project.sim_specs.dt, simlin_base::datamodel::Dt::Dt(0.5));
        assert_eq!(
            project.sim_specs.sim_method,
            simlin_base::datamodel::SimMethod::RungeKutta4
        );
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("weeks"));
    }

    #[test]
    fn round_sig_figs_3_covers_each_magnitude_and_sign() {
        // (input, expected) across the cases the scientific-notation
        // round trip has to get right: the zero short-circuit, a value
        // below 1 (negative exponent), one above 1, a negative, and
        // values already at or below 3 significant figures, which must
        // come back bit-identical rather than being perturbed.
        let cases = [
            (0.0, 0.0),
            (2.449215777949112, 2.45),
            (0.000004781283, 4.78e-6),
            (25.189, 25.2),
            (-3.456, -3.46),
            (1.0, 1.0),
            (100.0, 100.0),
            (0.5, 0.5),
        ];
        for (input, expected) in cases {
            assert_eq!(
                round_sig_figs_3(input),
                expected,
                "round_sig_figs_3({input})"
            );
        }
    }

    #[test]
    fn importance_serializes_rounded() {
        let summary = LoopDominanceSummary {
            loop_id: "L1".into(),
            name: None,
            polarity: "positive".into(),
            variables: vec![],
            importance: vec![2.449, 0.0, 0.000004781, 25.189],
            not_scored: None,
            loops: 1,
            elements: vec![],
            polarity_confidence: 1.0,
            partition: None,
        };
        let json = serde_json::to_value(&summary).unwrap();
        let arr = json["importance"].as_array().unwrap();
        assert_eq!(arr[0].as_f64().unwrap(), 2.45);
        assert_eq!(arr[1].as_f64().unwrap(), 0.0);
        assert_eq!(arr[2].as_f64().unwrap(), 4.78e-6);
        assert_eq!(arr[3].as_f64().unwrap(), 25.2);
    }

    #[test]
    fn polarity_confidence_serializes_camel_case_rounded() {
        // The mixed-sign Rux/Bux confidence (GH #495) rides on the wire as a
        // camelCase, 3-sig-fig field alongside importance.
        let summary = LoopDominanceSummary {
            loop_id: "L3".into(),
            name: None,
            polarity: "mostly_reinforcing".into(),
            variables: vec![],
            importance: vec![0.5],
            not_scored: None,
            loops: 1,
            elements: vec![],
            polarity_confidence: 0.993871,
            partition: None,
        };
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["polarityConfidence"].as_f64().unwrap(), 0.994);
        assert_eq!(json["polarity"].as_str().unwrap(), "mostly_reinforcing");
    }

    /// The MDL lossiness channel rides the same `ErrorOutput` shape as every
    /// other non-fatal diagnostic: `generic` code (no engine code exists for
    /// lossiness), model-scoped to the single non-macro model, and a message
    /// an agent can attribute to the on-disk export rather than the model.
    #[test]
    fn mdl_export_warnings_map_to_generic_model_scoped_outputs() {
        let mut project = build_empty_project(default_sim_specs());
        project.models[0].name = "cooling".to_string();
        let warnings = vec![
            simlin_formats::mdl::ExportWarning {
                message: "flow 'heat loss' is non-negative; Vensim cannot express this".to_string(),
            },
            simlin_formats::mdl::ExportWarning {
                message: "graphical function for 'demand' uses discrete interpolation".to_string(),
            },
        ];
        let outputs = mdl_export_warnings_to_outputs(&project, &warnings);
        assert_eq!(outputs.len(), 2);
        for (out, w) in outputs.iter().zip(&warnings) {
            assert_eq!(out.code, "generic");
            assert_eq!(out.kind, "model");
            assert_eq!(out.model_name.as_deref(), Some("cooling"));
            assert_eq!(out.variable_name, None);
            assert_eq!(out.message, format!("MDL export: {}", w.message));
        }
        assert!(mdl_export_warnings_to_outputs(&project, &[]).is_empty());
    }

    /// The engine's own "MDL export ..." lead-in is stripped so the wire
    /// prefix is not doubled; a message without one passes through, and a
    /// missing detail gets a generic body.
    #[test]
    fn mdl_export_error_to_output_does_not_double_the_prefix() {
        use simlin_base::common::{ErrorCode, ErrorKind};
        let project = build_empty_project(default_sim_specs());
        let cases = [
            (
                Some("MDL export cannot faithfully reconstruct 1 macro"),
                "MDL export: cannot faithfully reconstruct 1 macro",
            ),
            (Some("MDL export: something"), "MDL export: something"),
            (
                Some("MDL format supports only a single model"),
                "MDL export: MDL format supports only a single model",
            ),
            (None, "MDL export: export failed"),
        ];
        for (detail, expected) in cases {
            let err = simlin_base::Error::new(
                ErrorKind::Import,
                ErrorCode::Generic,
                detail.map(str::to_string),
            );
            assert_eq!(mdl_export_error_to_output(&project, &err).message, expected);
        }
    }

    /// `preflight_export` is a four-way dispatch on `SourceFormat`; the three
    /// lossless arms return nothing, and the `Mdl` arm forwards the writer's
    /// two channels: warnings for a degraded construct, and a `Validation`
    /// error (same generic/model/`MDL export:` shape) for a project Vensim
    /// structurally cannot hold, or whose file would not open again.
    #[test]
    fn preflight_export_covers_every_format_and_both_mdl_channels() {
        let clean = build_empty_project(default_sim_specs());
        for format in [
            SourceFormat::Xmile,
            SourceFormat::NativeJson,
            SourceFormat::SdaiJson,
            SourceFormat::Mdl,
        ] {
            assert_eq!(
                preflight_export(&clean, format).expect("clean project"),
                Vec::new(),
                "{format:?}"
            );
        }

        let mut lossy = build_empty_project(default_sim_specs());
        lossy.models[0].loop_metadata.push(datamodel::LoopMetadata {
            uids: vec![1],
            deleted: false,
            name: "Growth".to_string(),
            description: String::new(),
        });
        let warnings = preflight_export(&lossy, SourceFormat::Mdl).expect("lossy still exports");
        assert!(
            warnings
                .iter()
                .any(|w| w.message.starts_with("MDL export:") && w.message.contains("Growth")),
            "{warnings:?}"
        );

        let mut two_models = build_empty_project(default_sim_specs());
        let mut second = two_models.models[0].clone();
        second.name = "second".to_string();
        two_models.models.push(second);
        let unset = simlin_engine::test_common::TestProject::new("unset")
            .aux("later", "???", None)
            .build_datamodel();
        for (project, why) in [(two_models, "single model"), (unset, "later = ???")] {
            match preflight_export(&project, SourceFormat::Mdl) {
                Err(crate::errors::AccessError::Validation { errors }) => {
                    assert_eq!(errors.len(), 1);
                    assert_eq!(errors[0].code, "generic");
                    assert_eq!(errors[0].kind, "model");
                    assert!(errors[0].message.starts_with("MDL export:"), "{errors:?}");
                    assert!(errors[0].message.contains(why), "{errors:?}");
                }
                other => panic!("expected Validation, got {other:?}"),
            }
        }
    }

    #[test]
    fn error_output_serializes_camel_case() {
        let err = ErrorOutput {
            code: "unknown_dependency".to_string(),
            message: "error in model 'main' variable 'x': unknown_dependency".to_string(),
            model_name: Some("main".to_string()),
            variable_name: Some("x".to_string()),
            kind: "variable".to_string(),
        };
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["code"], "unknown_dependency");
        assert_eq!(json["modelName"], "main");
        assert_eq!(json["variableName"], "x");
        assert_eq!(json["kind"], "variable");
        assert!(
            json["message"]
                .as_str()
                .unwrap()
                .contains("unknown_dependency")
        );
    }

    #[test]
    fn error_output_skips_none_fields() {
        let err = ErrorOutput {
            code: "not_simulatable".to_string(),
            message: "assembly error".to_string(),
            model_name: None,
            variable_name: None,
            kind: "simulation".to_string(),
        };
        let json = serde_json::to_value(&err).unwrap();
        assert!(
            json.get("modelName").is_none(),
            "None modelName must be omitted"
        );
        assert!(
            json.get("variableName").is_none(),
            "None variableName must be omitted"
        );
        assert_eq!(json["code"], "not_simulatable");
        assert_eq!(json["kind"], "simulation");
    }

    #[test]
    fn error_output_from_formatted_error() {
        use simlin_base::common::ErrorCode;
        use simlin_engine::db::DiagnosticSeverity;
        use simlin_engine::errors::{FormattedError, FormattedErrorKind};

        let fe = FormattedError {
            code: ErrorCode::UnknownDependency,
            message: Some("error in model 'main' variable 'bad': unknown_dependency".to_string()),
            model_name: Some("main".to_string()),
            variable_name: Some("bad".to_string()),
            start_offset: 4,
            end_offset: 9,
            kind: FormattedErrorKind::Variable,
            severity: DiagnosticSeverity::Error,
            category: None,
            details: None,
            element: None,
            read_past: None,
            mismatched_read: None,
        };
        let output = ErrorOutput::from(&fe);
        assert_eq!(output.code, "unknown_dependency");
        assert_eq!(output.model_name.as_deref(), Some("main"));
        assert_eq!(output.variable_name.as_deref(), Some("bad"));
        assert_eq!(output.kind, "variable");
    }

    /// Pins the snake_case strings `ErrorOutput::from` puts on the wire, and
    /// that it sources them from `ErrorCode`'s `Display` impl rather than a
    /// second table of its own.
    ///
    /// The MCP `code` field is the only thing asserted here. pysimlin reaches
    /// the same codes by a different route (libsimlin's `SimlinErrorCode`
    /// integer values), and the two surfaces are believed to agree on the
    /// commonly-encountered codes below -- but nothing in this test measures
    /// pysimlin, so treat that as background, not as a verified claim. The
    /// codes outside `SimlinErrorCode` are a documented divergence in any
    /// case: they collapse to `Generic` at the C boundary while MCP keeps
    /// reporting the precise string.
    #[test]
    fn error_code_strings_are_the_display_impl() {
        use simlin_base::common::ErrorCode;
        use simlin_engine::db::DiagnosticSeverity;
        use simlin_engine::errors::{FormattedError, FormattedErrorKind};

        let cases: Vec<(ErrorCode, &str)> = vec![
            (ErrorCode::NoError, "no_error"),
            (ErrorCode::DoesNotExist, "does_not_exist"),
            (ErrorCode::InvalidToken, "invalid_token"),
            (ErrorCode::UnrecognizedEof, "unrecognized_eof"),
            (ErrorCode::UnrecognizedToken, "unrecognized_token"),
            (ErrorCode::ExtraToken, "extra_token"),
            (ErrorCode::UnknownBuiltin, "unknown_builtin"),
            (ErrorCode::BadBuiltinArgs, "bad_builtin_args"),
            (ErrorCode::EmptyEquation, "empty_equation"),
            (ErrorCode::NotSimulatable, "not_simulatable"),
            (ErrorCode::CircularDependency, "circular_dependency"),
            (ErrorCode::DuplicateVariable, "duplicate_variable"),
            (ErrorCode::UnknownDependency, "unknown_dependency"),
            (ErrorCode::VariablesHaveErrors, "variables_have_errors"),
            (ErrorCode::UnitMismatch, "unit_mismatch"),
            (ErrorCode::Generic, "generic"),
        ];

        for (code, expected_str) in &cases {
            // Verify Display impl produces the expected snake_case string
            assert_eq!(
                code.to_string(),
                *expected_str,
                "ErrorCode::{code:?} Display mismatch"
            );

            // Verify ErrorOutput::from uses Display for the code field
            let fe = FormattedError {
                code: *code,
                message: None,
                model_name: None,
                variable_name: None,
                start_offset: 0,
                end_offset: 0,
                kind: FormattedErrorKind::Variable,
                severity: DiagnosticSeverity::Error,
                category: None,
                details: None,
                element: None,
                read_past: None,
                mismatched_read: None,
            };
            let output = ErrorOutput::from(&fe);
            assert_eq!(
                output.code, *expected_str,
                "ErrorOutput.code for {code:?} should match Display"
            );
        }
    }
}
