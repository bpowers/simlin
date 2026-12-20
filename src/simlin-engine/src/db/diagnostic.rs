// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The per-model diagnostic owner `model_all_diagnostics` and the drains
//! `collect_model_diagnostics` / `collect_all_diagnostics`. The payload
//! itself, `Diagnostic`, lives in `crate::diagnostic`.
//!
//! `model_all_diagnostics` is the single per-model query that drives every
//! PER-MODEL diagnostic source: it triggers `compile_var_fragment` per variable
//! (the emission half lives in `db/fragment_compile.rs`), the unit-check pass,
//! the advisories emitted from this file, and -- when LTM is enabled -- emits
//! the LTM facts. A recursive query never accumulates: `model_ltm_variables`
//! (which a parent reaches through a child's module scores and layout) and
//! `model_ltm_fragment_diagnostics` return their warnings as ordered facts on
//! their memoized values, and only this non-recursive owner emits them, so a
//! sub-model's warning is reported once however many parents reach it. The
//! dependency graph's cycle is a fact on `ModelDepGraphResult` for the same
//! reason (its memo is keyed by module inputs; the empty set is this pass's).
//!
//! Three diagnostics do NOT come from the accumulator. `collect_all_diagnostics`
//! emits each directly from a memoized derivation, and they differ in how many
//! rows each produces -- do not collapse them into one rule:
//!
//!   - the **macro-registry build error** (`project_macro_registry`): at most
//!     ONE row per project, naming no model and no variable. A project has one
//!     macro set, and it is either valid or not.
//!   - the **unit-definition errors** (`project_units_context_result`): one row
//!     per declaration that failed to parse, so several are normal. They name no
//!     model -- a project has one `units` list, belonging to none of them -- but
//!     they carry the offending unit's name as `variable`.
//!   - the **module-reference cycle** (`project_module_graph`): one row per
//!     MODEL that can reach a cycle, carrying that model's name, and that model's
//!     per-model passes are skipped. This one is deliberately per-model and must
//!     stay that way: a model reaching no cycle is still processed normally, so
//!     an unrelated draft cycle elsewhere in the project cannot hide a valid
//!     model's diagnostics (GH #806). Reporting it once project-wide would
//!     revert that.
//!
//! What the first two have in common is not their row count but their ORIGIN:
//! each is derived once per project. Every model's diagnostic subtree reaches
//! those queries, so a value accumulated inside the deriving query's body would
//! be found once per model and reported N times; and such a value is only
//! discoverable while the pruning flags along the whole path stay `Any`, so an
//! unrelated revision bump would prune it out of the collection entirely.
//! Reading the memoized value sidesteps both.
//!
//! `model_all_diagnostics` performs an untracked read so it always
//! re-executes: see the in-body comment for why that is load-bearing for
//! diagnostic stability across unrelated salsa revision bumps. Without it,
//! salsa's accumulator-DFS pruning silently drops previously-collected
//! diagnostics whenever the query is validated-but-not-re-executed.

use salsa::Accumulator;

use super::*;
use simlin_base::common::{Error, IdentSet, UnitError};

/// Per-model tracked function that triggers diagnostic accumulation from
/// all compilation stages. The salsa accumulator is the sole error source
/// for diagnostic reporting -- this function does not read struct fields.
///
/// Triggers three diagnostic sources:
/// 1. `compile_var_fragment` for each variable -- accumulates parse-level
///    equation errors (EmptyEquation, syntax errors), unit definition
///    syntax errors (bad unit strings), and compilation-level errors
///    (BadTable, MismatchedDimensions, etc.)
/// 1b. `model_cycle_diagnostics`, after the fragment loop -- the model's
///    `CircularDependency` rows, read off the dependency graph's memoized
///    cycle facts, so a cycle's row follows the rows of the variables in it:
///    a consumer that reads the first row (libsimlin's `SimlinError.code`)
///    sees a member's own failure before the cycle.
/// 2. When LTM is enabled, `model_ltm_diagnostics` -- the warning facts of
///    `model_ltm_variables` (the auto-flip to discovery mode, a declined
///    edge, an invalid pin, ...) and of `model_ltm_fragment_diagnostics` (an
///    LTM synthetic variable or helper whose fragment fails to compile),
///    each returned as data by its recursive derivation and emitted here
///    exactly once. Gated on the overlay so we don't run LTM synthesis for a
///    caller that never requested it.
/// 3. `emit_conveyor_spec_warnings` -- the unconditional compile-time
///    conveyor advisories: `ConveyorTransitNotDtMultiple` (a constant transit
///    time that is not an integer multiple of dt) and
///    `ConveyorLeakFractionsExceedOne` (constant linear leak fractions
///    summing above 1), docs/design/conveyors.md §4.1 / §5.1.
/// 3b. `emit_element_subscript_warnings` -- the unconditional arrayed-arm
///    advisories (GH #905): `UnknownElementSubscript`, a non-apply-to-all
///    arrayed variable's `<element>` entry whose subscript names no declared
///    element combination and is dropped everywhere downstream; and
///    `MissingElementEquation`, a declared element no entry names and no
///    EXCEPT default applies to, which the compiler assigns a fabricated 0.
/// 3c. `emit_unfilled_equation_warnings` -- the unconditional
///    `UnfilledEquation` advisory: a variable whose equation is nothing but
///    the NaN literal has no usable equation, so it simulates as NaN and that
///    NaN spreads through arithmetic into whatever reads it.
/// 4. When LTM is enabled, `emit_conveyor_ltm_degraded_warnings` and
///    `emit_queue_ltm_degraded_warnings` -- one `Warning` per conveyor stock
///    and per queue stock in THIS model, because LTM's flow-to-stock link score
///    treats a stock's net flow as its rate of change (plain INTEG) but both
///    are non-INTEG stock types
///    (docs/design/conveyors.md §9.6, docs/design/queues.md §10.5). Emitted here
///    rather than inside `model_ltm_variables` so each fires exactly once even
///    for a module-referenced sub-model (see those functions' rustdoc for the
///    double-drain they avoid).
///
/// Row order is the accumulator walk's: a memo's own rows, then each input's
/// rows in the order the memo first read it. So the rows this body files
/// itself (the duplicates, the three advisories and the special-stock
/// LTM-degraded warnings) lead, and every source that must follow the
/// variables' rows -- the cycle facts, the LTM facts -- is a tracked child
/// read after the fragment loop, like the wiring check.
#[salsa::tracked]
pub fn model_all_diagnostics(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    overlay: LtmOverlay,
) {
    // Force this query to re-execute on every revision rather than being
    // validated-but-skipped.
    //
    // The two `collect_*` helpers drain diagnostics via
    // `model_all_diagnostics::accumulated::<Diagnostic>(..)`. salsa
    // 0.26's `accumulated_by` does a DFS that prunes any dependency subtree
    // whose root memo's `accumulated_inputs` flag is `Empty`. That flag is set
    // to `Any` only while the query *executes* (when it reads a child whose
    // memo already holds accumulated values, e.g. `compile_var_fragment`). When an
    // UNRELATED salsa input changes (a `SetLoopName` patch touching only
    // `SourceModel.pinned_loops`, a sim-spec edit, ...) the revision bumps but
    // none of this query's tracked inputs change, so salsa validates the memo
    // without re-executing it -- and the deep-verify path recomputes the
    // pruning flag from each input's `maybe_changed_after` result, which
    // reports `Empty` for a self-accumulating child (a memo's
    // `accumulated_inputs` reflects only its *inputs*, never whether the memo
    // itself accumulated). The flag collapses to `Empty`, the DFS prunes the
    // whole subtree, and the previously-collected diagnostics silently vanish
    // on the next collection (engine `test_diagnostics_stable_across_*`;
    // libsimlin saw `get_errors` zero out after an unrelated patch). The inner
    // memos still hold their accumulated maps, so re-executing this trigger --
    // a cheap O(num_vars) walk of already-memoized children -- is enough to
    // refresh the flag to `Any` and let the DFS descend. An untracked read
    // makes this query ineligible for shallow/deep validation, so it always
    // re-executes (salsa `Database::report_untracked_read`: "queries which
    // report untracked reads will be re-executed in the next revision").
    db.report_untracked_read();

    // Duplicate canonical variable idents (GH #885): two variables whose
    // names canonicalize to the same identifier silently collapse into one on
    // every canonical-keyed map downstream (last-in-document-order wins in
    // sync), so the simulated model would not be the model the user wrote.
    // Error severity -- and `compile_project_incremental` fails hard on the
    // same query -- because a silently-wrong simulation is a model-integrity
    // failure like a duplicate macro name, not a partial-result advisory.
    emit_duplicate_variable_diagnostics(db, model);

    // A stock whose inflow or outflow list names a flow more than once: the
    // sync took the set (`datamodel::distinct_stock_flows`), so the model
    // simulated is not a naive sum over the list the file wrote. An advisory,
    // not an error -- the set is the engine's reading -- emitted from this
    // per-model owner, which `collect_all_diagnostics` drains once per model.
    emit_repeated_stock_flow_warnings(db, model);

    let source_vars = model.variables(db);

    // Trigger compile_var_fragment for each variable. This is a superset
    // of parse_source_variable: it first accumulates
    // unit definition syntax errors from the parsed variable, then checks
    // for equation parse errors, then proceeds with compilation which can
    // surface additional errors like BadTable, MismatchedDimensions, etc.
    //
    // The symbolic fragment is role-independent (`time`/`dt` lower to
    // `LoadGlobalVar` at fixed slots, never through the layout), so this
    // diagnostic pass produces byte-identical fragments to assembly and the
    // two SHARE one salsa cache entry per variable -- the win from dropping
    // `is_root`. The module inputs are empty because we are not in an
    // assembly context: this is purely for error detection.
    // Sorted for deterministic diagnostic emission ORDER (GH #999): the
    // accumulator drain returns rows in query-execution order, and
    // `variables` is a HashMap whose per-instance order is random.
    let empty_inputs = ModuleInputSet::empty(db);
    let mut sorted_vars: Vec<_> = source_vars.iter().collect();
    sorted_vars.sort_unstable_by_key(|(name, _)| name.as_str());
    for (_var_name, source_var) in sorted_vars {
        // Under the overlay the fragment is keyed on -- the requested one
        // only where the fragment resolves a module instance's shape
        // (`var_fragment::fragment_overlay`) -- so this pass and assembly
        // still share one entry per variable, now across both overlays for
        // every variable that reads no module.
        let var_overlay =
            crate::db::var_fragment::fragment_overlay(db, *source_var, model, project, overlay);
        let _fragment =
            compile_var_fragment(db, *source_var, model, project, empty_inputs, var_overlay);
    }

    // The cycle facts, a tracked child read after the loop so its rows
    // follow the variables' (the row-order rule above): read off the graph's
    // memo under the empty input set this pass compiles with -- the graph is
    // keyed by module inputs and read under other keys by assembly and the
    // invariance pass, where an accumulated value would be dormant. A cycle
    // whose every member is fatal is reported like any other.
    model_cycle_diagnostics(db, model, project);

    // Trigger the implicit-helper fragment compiles (GH #1000): a failure in
    // a SMOOTH/DELAY/TREND capture helper otherwise surfaces only as
    // `assemble_module`'s unattributed batch message, and the accumulation
    // `compile_implicit_var_fragment` performs there is never collected
    // (GH #581).
    //
    // Probed with the EMPTY input set: byte-identical to assembly for the
    // ROOT model (root assembly uses the empty set), and only there. For a
    // SUB-MODEL the input set genuinely changes compilation -- input names
    // widen the module-ident parse context and a reference can resolve
    // solely through `ContextCore.inputs` -- so this probe can MISS a
    // failure that only occurs under a parent's bindings (that class keeps
    // only the unattributed batch message, GH #581), and, symmetrically, a
    // degenerate phantom-dst binding (`BadModuleInputDst`-warned, and
    // nondeterministically compiling due to a pre-existing implicit-index
    // instability) can fail HERE while assembly passes. Probing each model
    // at its real instantiation input sets would need root context this
    // per-model query does not have; the empty set is the honest root-exact
    // choice, with the sub-model divergence disclosed rather than claimed
    // away.
    //
    // `compile_implicit_var_fragment` is a tracked query keyed per helper, so
    // what this loop costs is a memo lookup per helper rather than a compile.
    // That matters because `report_untracked_read` above forces THIS query's
    // body to re-execute every revision: the walk repeats on every revision's
    // first collection, but the compiles behind it do not. A helper
    // recompiles only when its own key is invalidated -- its parse, its
    // dimensions, or the input set it is instantiated at -- so an edit to an
    // unrelated variable leaves every other helper's memo intact.
    //
    // This is why the per-edit paths that call `collect_all_diagnostics`
    // (libsimlin `get_errors`, MCP `edit_model`) pay no whole-model helper
    // recompile per revision. Do not "optimize" the walk away on the
    // assumption it is doing the compiling; it is the accumulator replay that
    // needs it, and the compiles are already shared with assembly.
    {
        let implicit_info = crate::db::model_implicit_var_info(db, model, project);
        let mut sorted_implicit: Vec<&String> = implicit_info.keys().collect();
        sorted_implicit.sort_unstable_by_key(|name| name.as_str());
        for name in sorted_implicit {
            let helper_overlay = crate::db::var_fragment::implicit_fragment_overlay(
                db,
                model,
                project,
                name.clone(),
                overlay,
            );
            let _ = crate::db::compile_implicit_var_fragment(
                db,
                model,
                project,
                name.clone(),
                empty_inputs,
                helper_overlay,
            );
        }
    }

    // Validate each explicit module variable's input wiring (GH #806 sibling).
    // `build_module_inputs` runs at lowering and binds only what `bound_port`
    // returns, raising no error for what it does not: a reference whose `dst`
    // is not this instance's `{module}·{port}`, or whose `src` is inside the
    // instance's namespace, is dropped there silently, and a `dst` naming a
    // port the target model does not declare binds a slot nothing reads.
    // Either way the port reads its default -- a quietly-wrong simulation --
    // so this pass is the one place the wiring is validated
    // (`BadModuleInputDst`/`BadModuleInputSrc`) and the drop explained.
    model_module_wiring_diagnostics(db, model, project);

    // Conveyor compile-time spec advisories (docs/design/conveyors.md §4.1 /
    // §5.1): the DT-quantized-transit and constant-leak-fractions-sum
    // Warnings. Unconditional -- NOT inside the overlay gate below --
    // because they describe the simulation itself, not an analysis overlay.
    // Emitted from this per-model trigger for the same exactly-once reason as
    // the LTM-degraded twins, and because the special conveyor/queue build
    // path (`queue_compile::build_compiled`) returns a single hard `Err` with
    // no warnings channel: the salsa accumulator is the only route a
    // conveyor Warning can take to `collect_all_diagnostics` /
    // `simlin_project_get_errors` (GH #873).
    emit_conveyor_spec_warnings(db, model, project);

    // A model's own sim specs whose save step is off the step grid. The
    // project's specs are the project's fact, reported once by
    // `collect_all_diagnostics`.
    if let Some(specs) = model.model_sim_specs(db)
        && let Some(warning) = save_step_warning(specs)
    {
        Diagnostic {
            model: model.name(db).clone(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: warning,
        }
        .accumulate(db);
    }

    // Unknown element subscripts on non-apply-to-all arrays (GH #905):
    // an `<element>` entry naming no declared element is silently dropped
    // by every downstream consumer; surface it as a Warning here so the
    // typo'd equation does not vanish without a trace. Unconditional, like
    // the conveyor spec advisories above.
    emit_element_subscript_warnings(db, model, project);

    // Unfilled equations: a variable whose equation is nothing but the NaN
    // literal, which is where Vensim's `A FUNCTION OF(...)` placeholder lands.
    // Unconditional, for the same reason as the two advisories above -- it
    // describes the simulation, not an analysis overlay.
    emit_unfilled_equation_warnings(db, model, project);

    // Under the overlay, this model's LTM warning facts, through a child
    // read last (`model_ltm_diagnostics`; the derivations never accumulate,
    // since a parent's scores and layout reach the child's). Gated on the
    // overlay so projects that never requested LTM pay no synthesis cost;
    // `simlin_project_get_errors` asks for the overlay's diagnostics for
    // callers who created an LTM simulation (GH #466).
    if overlay == LtmOverlay::On {
        model_ltm_diagnostics(db, model, project);
        emit_conveyor_ltm_degraded_warnings(db, model);
        emit_queue_ltm_degraded_warnings(db, model);
    }
}

/// The `CircularDependency` diagnostics the dependency graph recorded for
/// `model` under the empty input set (`ModelDepGraphResult::cycles`),
/// accumulated on this child so they follow the variables' rows. Each names
/// the cycle it found, so the modeller sees which equations to break it in.
#[salsa::tracked]
pub(crate) fn model_cycle_diagnostics(db: &dyn Db, model: SourceModel, project: SourceProject) {
    use simlin_base::common::{ErrorCode, ErrorKind};

    let dep_graph = model_dependency_graph(db, model, project, ModuleInputSet::empty(db));
    // A cycle's members: its path closes on its first, which it repeats.
    let members = |c: &crate::db::DependencyCycle| -> std::collections::BTreeSet<String> {
        c.path.iter().skip(1).cloned().collect()
    };
    for cycle in &dep_graph.cycles {
        // A loop no stock breaks closes in both phases' walks; the time
        // step's report covers it. The two phases walk different relations,
        // so they may meet the loop at different members: the loop is the
        // same one when its members are.
        let reported = |c: &crate::db::DependencyCycle| !c.initial && members(c) == members(cycle);
        if cycle.initial && dep_graph.cycles.iter().any(reported) {
            continue;
        }
        // Filed under its least member, the path read from there: where a
        // walk met the loop depends on what else the model holds (the walk
        // is in name order, so a variable added ahead of the loop can move
        // it), and a report that moves between members reads as a new
        // problem each time it moves.
        let ring = &cycle.path[1..];
        let start = ring
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.cmp(b))
            .map_or(0, |(at, _)| at);
        let path: Vec<&str> = ring[start..]
            .iter()
            .chain(&ring[..start])
            .chain(ring.get(start))
            .map(String::as_str)
            .collect();
        let var = path.first().copied().unwrap_or(cycle.variable.as_str());
        let path = path.join(" → ");
        let mut reason = if cycle.initial {
            format!("the initial value of '{var}' depends on itself: {path}")
        } else {
            format!("'{var}' depends on itself: {path}")
        };
        // A recurrence whose elements read one another through an index the
        // model computes as it runs may be no circle at all, element by
        // element; it is refused because no order can be fixed before the
        // run, and the index is what the modeller can change.
        let members: std::collections::BTreeSet<
            simlin_base::common::Ident<simlin_base::common::Canonical>,
        > = cycle
            .path
            .iter()
            .map(|name| simlin_base::common::Ident::new(name))
            .collect();
        let phase = if cycle.initial {
            crate::db::SccPhase::Initial
        } else {
            crate::db::SccPhase::Dt
        };
        if let Some((reader, read)) =
            crate::db::dep_graph::computed_index_read(db, model, project, &members, phase)
        {
            reason.push_str(&format!(
                "; '{reader}' reads '{read}' at an element computed as the model runs, \
                 so its elements cannot be put in an order before the run, as they \
                 can where the index is fixed at each element (an element, or an \
                 offset of the dimension)"
            ));
        }
        Diagnostic {
            model: model.name(db).clone(),
            variable: Some(var.to_string()),
            owner: None,
            severity: DiagnosticSeverity::Error,
            error: DiagnosticError::Model(Error::new(
                ErrorKind::Model,
                ErrorCode::CircularDependency,
                Some(reason),
            )),
        }
        .accumulate(db);
    }
}

/// The warning facts the LTM derivations returned for `model`, in the order
/// they were derived -- `model_ltm_variables`' first, then the
/// fragment-compile failures -- accumulated on this child so they follow the
/// variables' rows. A parent that queries the child's derivations while
/// composing module scores never emits the child's facts; this query is
/// reached exactly once per model, through `model_all_diagnostics`.
#[salsa::tracked]
pub(crate) fn model_ltm_diagnostics(db: &dyn Db, model: SourceModel, project: SourceProject) {
    for diagnostic in &model_ltm_variables(db, model, project).diagnostics {
        diagnostic.clone().accumulate(db);
    }
    for diagnostic in model_ltm_fragment_diagnostics(db, model, project) {
        diagnostic.clone().accumulate(db);
    }
}

/// Per-model duplicate-canonical-ident groups (GH #885): for each canonical
/// ident that more than one declared variable canonicalizes to, the canonical
/// form plus every as-written spelling in declaration order.
///
/// Derived from the raw, pre-dedup `SourceModel::declared_variable_idents`
/// input -- the canonical-keyed `variables` map cannot answer this, exactly
/// like `SourceProject::macro_declarations` vs the `models` map (see
/// `db::macro_registry`). Salsa-tracked so both consumers -- the diagnostic
/// emission below and `compile_project_incremental`'s hard error -- share one
/// memoized derivation that only invalidates when the declared-ident list
/// changes.
#[salsa::tracked(returns(ref))]
pub(crate) fn model_duplicate_variables(
    db: &dyn Db,
    model: SourceModel,
) -> Vec<(String, Vec<String>)> {
    simlin_base::common::duplicate_variable_groups(
        model
            .declared_variable_idents(db)
            .iter()
            .map(|s| s.as_str()),
    )
}

/// The project's models known by one name (`datamodel::canonical_model_name`):
/// for each such name more than one of the project's models has, that name
/// plus every as-written spelling in declaration order.
///
/// Every model is filed under its canonical name (the `models` map, module
/// `model_name` lookups, the sync's handles), so of two such models the db
/// holds one -- the later -- and the other is a model no query reaches while
/// patches still address it by its stored name. An unnamed model and one
/// named `main` are the same hazard from the other side: a patch addressed to
/// `main` edits the unnamed one (`Project::model_index`) while a run of
/// `main` runs the other. Like two variables of one canonical name in a
/// model, either is a project to refuse rather than to run: the compile gate
/// and `collect_all_diagnostics` both read this.
///
/// Read from `model_names`, the as-written list in declaration order. A
/// stdlib model's name is on that list only where no project model stands in
/// its place (`db::sync`), so a project model named for a stdlib model is not
/// a duplicate.
#[salsa::tracked(returns(ref))]
pub(crate) fn project_duplicate_models(
    db: &dyn Db,
    project: SourceProject,
) -> Vec<(String, Vec<String>)> {
    simlin_base::common::duplicate_groups_by(
        project.model_names(db).iter().map(|s| s.as_str()),
        simlin_base::datamodel::canonical_model_name,
    )
}

/// Emit one Error-severity `DuplicateVariable` diagnostic per colliding
/// canonical-ident group in `model`, naming every original spelling and the
/// model (GH #885). The message text is shared with the hard compile error
/// via `common::duplicate_variable_message`, so every surface (diagnostics,
/// `compile_project_incremental`, the special-stock build path) reports
/// identically.
fn emit_duplicate_variable_diagnostics(db: &dyn Db, model: SourceModel) {
    use simlin_base::common::{ErrorCode, ErrorKind};

    let model_name = model.name(db);
    for (canonical, spellings) in model_duplicate_variables(db, model) {
        let msg = simlin_base::common::duplicate_variable_message(model_name, canonical, spellings);
        Diagnostic {
            model: model_name.clone(),
            variable: Some(canonical.clone()),
            owner: None,
            severity: DiagnosticSeverity::Error,
            error: DiagnosticError::Model(Error::new(
                ErrorKind::Model,
                ErrorCode::DuplicateVariable,
                Some(msg),
            )),
        }
        .accumulate(db);
    }
}

/// One `RepeatedStockFlow` `Warning` per stock in `model` whose inflow or
/// outflow list names a flow more than once, naming the repeated flows.
/// Stocks are visited in sorted-name order so the rows accumulate
/// deterministically. Carried as a `Model` error with the specific code, so
/// the advisory never makes the project look non-simulatable.
fn emit_repeated_stock_flow_warnings(db: &dyn Db, model: SourceModel) {
    use simlin_base::common::{ErrorCode, ErrorKind};

    let mut stocks: Vec<&SourceVariable> = model
        .variables(db)
        .values()
        .filter(|sv| !sv.repeated_inflows(db).is_empty() || !sv.repeated_outflows(db).is_empty())
        .collect();
    stocks.sort_unstable_by_key(|sv| sv.ident(db));

    let model_name = model.name(db);
    for sv in stocks {
        let name = sv.ident(db);
        let mut lists = Vec::new();
        for (noun, repeated) in [
            ("inflow", sv.repeated_inflows(db)),
            ("outflow", sv.repeated_outflows(db)),
        ] {
            if !repeated.is_empty() {
                let flows: Vec<String> = repeated.iter().map(|f| format!("'{f}'")).collect();
                lists.push(format!("{noun} list repeats {}", flows.join(", ")));
            }
        }
        let msg = format!(
            "stock '{name}': its {}; each flow is integrated once",
            lists.join(" and its ")
        );
        Diagnostic {
            model: model_name.clone(),
            variable: Some(name.clone()),
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: DiagnosticError::Model(Error::new(
                ErrorKind::Model,
                ErrorCode::RepeatedStockFlow,
                Some(msg),
            )),
        }
        .accumulate(db);
    }
}

/// Shared emitter behind the conveyor/queue LTM-degraded advisories: one
/// `Warning` per stock in `model` whose `Compat` carries the owner's marker
/// (`has_marker`).
///
/// Both stock types have non-INTEG dynamics -- a conveyor's material rides a
/// fixed-length belt and exits after the transit time, a queue is a FIFO of
/// batches whose outflow is demand-driven -- so the stock's rate of change is
/// NOT `inflows - outflows`. LTM's flow-to-stock link score is the partial of
/// exactly that net flow (`ltm_augment::generate_flow_to_stock_equation`,
/// which assumes plain INTEG), so any link or loop score touching such a
/// stock would be silently wrong. The salsa DIAGNOSTIC path never expands either stock type into its
/// hidden variables + native pass (only the special-stock build path
/// `queue_compile::build_vm` does, which CLEARS the marker), so the `Compat`
/// marker is still present here and the stock would be scored as plain INTEG.
/// Degrade LOUDLY rather than emit a silently-wrong score.
///
/// The callers live in `model_all_diagnostics`, the per-model owner that
/// `collect_all_diagnostics` drains exactly ONCE per model and that is never
/// invoked transitively across module edges, so the warning fires exactly once
/// per stock regardless of module nesting.
///
/// Only under LTM: the sole callers sit in `model_all_diagnostics`'s existing
/// `LtmOverlay::On` branch. Carried as a `Model` error with the owner's specific
/// `code` rather than `Assembly` (which `errors::format_diagnostic` surfaces
/// as the misleading `NotSimulatable` code) so this analysis-only advisory
/// never makes the project look non-simulatable. Names are sorted so multiple
/// stocks accumulate in a deterministic order.
///
/// `noun` (`conveyor`/`queue`), `dynamics_detail` (an optional parenthetical
/// after "non-INTEG dynamics"), and `doc_ref` shape the message per owner; the
/// wording is otherwise identical by construction.
fn emit_ltm_degraded_warnings(
    db: &dyn Db,
    model: SourceModel,
    has_marker: impl Fn(&simlin_base::datamodel::Compat) -> bool,
    code: simlin_base::common::ErrorCode,
    noun: &str,
    dynamics_detail: &str,
    doc_ref: &str,
) {
    use simlin_base::common::ErrorKind;

    let mut names: Vec<String> = model
        .variables(db)
        .values()
        .filter(|sv| has_marker(sv.compat(db)))
        .map(|sv| sv.ident(db).clone())
        .collect();
    names.sort_unstable();

    let model_name = model.name(db);
    for name in names {
        let msg = format!(
            "LTM (Loops That Matter) analysis over {noun} stock '{name}' is degraded: a {noun} \
             is a stock with non-INTEG dynamics{dynamics_detail}, but the flow-to-stock \
             link score treats the stock's net flow `inflows - outflows` as its rate of \
             change (plain INTEG), so any link or loop score touching '{name}' may be wrong.  \
             Treat scores involving this {noun} as advisory ({doc_ref})."
        );
        Diagnostic {
            model: model_name.clone(),
            variable: Some(name),
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: DiagnosticError::Model(Error::new(ErrorKind::Model, code, Some(msg))),
        }
        .accumulate(db);
    }
}

/// Emit one `ConveyorLtmDegraded` `Warning` per conveyor stock in `model`
/// (docs/design/conveyors.md §9.6). See [`emit_ltm_degraded_warnings`] for the
/// shared rationale (non-INTEG dynamics vs. LTM's INTEG assumption, and why
/// the emission site is the per-model `model_all_diagnostics` trigger).
fn emit_conveyor_ltm_degraded_warnings(db: &dyn Db, model: SourceModel) {
    emit_ltm_degraded_warnings(
        db,
        model,
        |c| c.conveyor.is_some(),
        simlin_base::common::ErrorCode::ConveyorLtmDegraded,
        "conveyor",
        "",
        "docs/design/conveyors.md \u{00A7}9.6",
    );
}

/// Emit one `QueueLtmDegraded` `Warning` per queue stock in `model`
/// (docs/design/queues.md §10.5). See [`emit_ltm_degraded_warnings`] for the
/// shared rationale; the queue-specific nuance is only the FIFO wording.
fn emit_queue_ltm_degraded_warnings(db: &dyn Db, model: SourceModel) {
    emit_ltm_degraded_warnings(
        db,
        model,
        |c| c.queue.is_some(),
        simlin_base::common::ErrorCode::QueueLtmDegraded,
        "queue",
        " (a FIFO of batches)",
        "docs/design/queues.md \u{00A7}10.5",
    );
}

/// Emit the two spec-mandated compile-time conveyor advisories for each
/// conveyor stock in `model`, Warning severity (docs/design/conveyors.md
/// §9.8 table; GH #873):
///
/// - [`ErrorCode::ConveyorTransitNotDtMultiple`] (§4.1): a compile-time-
///   constant transit time that is not an integer multiple of dt. The belt is
///   DT-quantized (`conveyor::slat_count` rounds half away from zero and
///   clamps to >= 1), so the message names the conveyor and reports the
///   effective transit time `slats * dt` the run will actually use. A
///   non-constant `<len>` expression gets no warning -- its value is only
///   known at runtime, where the latch path validates it separately
///   (`ConveyorTransitNotPositive` / `ConveyorTransitTooLong`).
/// - [`ErrorCode::ConveyorLeakFractionsExceedOne`] (§5.1): the conveyor's
///   compile-time-constant LINEAR leak fractions sum above 1 (the §5.1
///   constraint is `Σ f_k <= 1`; at runtime the step-2 content clamp
///   under-leaks the LATER flows, exactly the "later leakages may get less"
///   behavior isee documents). Each flow's fraction is resolved through the
///   shared `conveyor_compile::leak_fraction_source` -- an explicit `<leak>`
///   fraction wins, else the flow's own `<eqn>` carries it (the
///   bare-`<leak/>`-plus-`<eqn>` encoding real Stella files use, §3.3) -- so
///   the advisory sums exactly the fractions the runtime applies. Exponential
///   conveyors are skipped entirely: §5.2 rates are per-time-unit and
///   overlapping rates ADD by design, so a sum above 1 is legal there. Each
///   constant term is clamped to `[0, 1]` before summing, mirroring the
///   runtime's per-fraction `clamp_fraction` (a negative constant contributes
///   zero leakage at runtime, so it must not cancel other fractions out of
///   the sum; an over-1 constant caps at 1). Non-constant fractions are
///   excluded, which can never produce a false positive: they too clamp to
///   `>= 0` at runtime, so the summed constant subset is a lower bound on the
///   runtime total.
///
/// dt resolution mirrors `assemble_simulation`'s root rule: THIS model's
/// `model_sim_specs` override wins when present, else the project sim specs.
/// A non-positive/non-finite dt emits nothing (invalid sim specs are another
/// diagnostic's concern, and `transit_dt_mismatch` guards the domain).
///
/// Unconditional -- unlike the LTM-degraded twins above, these advisories
/// describe the simulation itself. Emitted from the `model_all_diagnostics`
/// per-model trigger (drained exactly once per model, never invoked across
/// module edges) because the special conveyor/queue build path
/// (`queue_compile::build_compiled`) returns a single hard `Err` with no
/// warnings channel: this accumulator is the only route to
/// `collect_all_diagnostics` / `simlin_project_get_errors`. Carried as a
/// `Model` error with the specific code (not `Assembly`) so the advisory
/// never surfaces as a misleading `NotSimulatable`; conveyors are visited in
/// sorted-name order for deterministic accumulation.
fn emit_conveyor_spec_warnings(db: &dyn Db, model: SourceModel, project: SourceProject) {
    use crate::conveyor_compile::{
        LEAK_FRACTION_SUM_TOLERANCE, LeakFractionSource, clamp_fraction, const_scalar_expr,
        leak_fraction_source, transit_dt_mismatch,
    };
    use simlin_base::common::{ErrorCode, ErrorKind};

    let source_vars = model.variables(db);
    let mut conveyors: Vec<&SourceVariable> = source_vars
        .values()
        .filter(|sv| sv.compat(db).conveyor.is_some())
        .collect();
    if conveyors.is_empty() {
        return;
    }
    conveyors.sort_unstable_by_key(|sv| sv.ident(db));

    // Per-model dt: THIS model's sim_specs override, else the project's. This
    // matches `assemble_simulation`'s rule when this model is the simulated
    // ROOT; for a module-instantiated SUBMODEL the executed dt would be the
    // root's, which can differ from this per-model resolution -- but a
    // conveyor in a submodel is rejected at sim time
    // (`ConveyorInSubmodelUnsupported`, compile_project_incremental), so no
    // runnable configuration can disagree with the dt used here today.
    let dt = {
        let dt_spec = if let Some(ref model_specs) = *model.model_sim_specs(db) {
            model_specs.dt.clone()
        } else {
            project.sim_specs(db).dt.clone()
        };
        match dt_spec {
            simlin_base::datamodel::Dt::Dt(v) => v,
            simlin_base::datamodel::Dt::Reciprocal(v) => 1.0 / v,
        }
    };

    let model_name = model.name(db);
    let emit = |stock: &str, code: ErrorCode, msg: String| {
        Diagnostic {
            model: model_name.clone(),
            variable: Some(stock.to_string()),
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: DiagnosticError::Model(Error::new(ErrorKind::Model, code, Some(msg))),
        }
        .accumulate(db);
    };

    for svar in conveyors {
        let compat = svar.compat(db);
        let Some(conv) = &compat.conveyor else {
            continue;
        };
        let stock_name = svar.ident(db);

        // §4.1: constant transit time that is not an integer multiple of dt.
        if let Some(transit) = const_scalar_expr(&conv.transit_time)
            && let Some((slats, effective)) = transit_dt_mismatch(transit, dt)
        {
            // For a transit within ~5e-5 of dt (or of the effective transit)
            // the trimmed display renders the values as the SAME string --
            // "transit time 0.3333 is not an integer multiple of dt 0.3333"
            // is self-contradictory. Fall back to the full round-trip form
            // for all three so the reader can see why the warning fired
            // (shortest-round-trip display is injective on doubles, and
            // transit == dt exactly can never warn, so full forms always
            // disambiguate).
            let (t_str, dt_str, eff_str) = {
                let t = fmt_diag_value(transit);
                let d = fmt_diag_value(dt);
                let e = fmt_diag_value(effective);
                if t == d || t == e {
                    (
                        format!("{transit}"),
                        format!("{dt}"),
                        format!("{effective}"),
                    )
                } else {
                    (t, d, e)
                }
            };
            let slat_word = if slats == 1 { "slat" } else { "slats" };
            emit(
                stock_name,
                ErrorCode::ConveyorTransitNotDtMultiple,
                format!(
                    "conveyor '{stock_name}' transit time {t_str} is not an integer \
                     multiple of dt {dt_str}: the belt is quantized to {slats} \
                     {slat_word}, an effective transit time of {eff_str} \
                     (docs/design/conveyors.md \u{00A7}4.1)"
                ),
            );
        }

        // §5.1: constant linear leak fractions summing above 1.
        if !conv.exponential_leak {
            let sum: f64 = svar
                .outflows(db)
                .iter()
                .filter_map(|out_name| {
                    // Outflow entries carry the display form; the variables
                    // map is keyed canonically.
                    let canon = simlin_base::canonicalize(out_name);
                    let flow = source_vars.get(canon.as_ref())?;
                    // Resolve which expression carries this flow's fraction
                    // through the SAME helper the runtime expansion uses
                    // (explicit `<leak>` fraction, else the flow's own
                    // `<eqn>` -- the encoding real Stella files use, §3.3).
                    // A truly bare marker (Absent) leaks nothing; an
                    // `Arrayed` per-element fraction has no single scalar
                    // expression and is excluded like any non-constant.
                    let expr = match leak_fraction_source(
                        Some(flow.compat(db).leakage.as_ref()?),
                        flow.equation(db),
                    ) {
                        LeakFractionSource::Explicit(e) => e,
                        LeakFractionSource::FlowEquation(
                            simlin_base::datamodel::Equation::Scalar(s)
                            | simlin_base::datamodel::Equation::ApplyToAll(_, s),
                        ) => s,
                        _ => return None,
                    };
                    // Apply the runtime's OWN per-fraction hygiene to each
                    // constant term (`clamp_fraction`, linear arm): clamp to
                    // [0, 1] -- a negative constant contributes zero leakage,
                    // so it must not cancel other fractions out of the sum --
                    // and NaN maps to 0, because `f64::clamp` PROPAGATES NaN
                    // and a literal `nan` fraction would otherwise poison the
                    // whole sum into silence while the runtime zeroes it and
                    // leaks the rest at full rate.
                    const_scalar_expr(expr).map(|v| clamp_fraction(v, false))
                })
                .sum();
            if sum > 1.0 + LEAK_FRACTION_SUM_TOLERANCE {
                emit(
                    stock_name,
                    ErrorCode::ConveyorLeakFractionsExceedOne,
                    format!(
                        "conveyor '{stock_name}' constant linear leak fractions sum to {}, \
                         exceeding 1: later leak flows will receive less than their declared \
                         fraction, and the primary outflow may be fully starved \
                         (docs/design/conveyors.md \u{00A7}5.1)",
                        fmt_diag_value(sum),
                    ),
                );
            }
        }
    }
}

/// Emit the two arrayed-arm advisories for every non-apply-to-all arrayed
/// variable: one Warning-severity
/// [`simlin_base::common::ErrorCode::UnknownElementSubscript`]
/// diagnostic per distinct non-apply-to-all `<element>` entry in `model` whose
/// subscript names no declared element combination of the variable's
/// dimensions (GH #905).
///
/// Every consumer of a per-element equation list matches entries against the
/// declared elements by canonical key and SILENTLY DROPS an unmatched entry:
/// the compiler's arrayed expansion (`compiler::expand_per_element`
/// falls back to the default equation or a constant 0 for a combination with
/// no entry, and never visits an entry matching no combination), the
/// per-element graphical-function table layout
/// (`variable::reorder_arrayed_element_tables` leaves an empty placeholder
/// table), and the conveyor per-element init lists
/// (`conveyor_compile::expand_conveyors` steady-fills the belt from 0). A
/// one-character typo therefore produces a plausible-looking but wrong
/// simulation with no signal anywhere.
///
/// An entry is flagged exactly when the ONE key every consumer matches by
/// -- [`CanonicalElementName::from_subscript`], the compiler's arm keys, the
/// GF-table layout, the conveyor init lists -- equals no declared
/// combination's key. There is no second rule to disagree with the
/// consumers: when this warns, every consumer really does drop the entry
/// and "the equation is ignored" is accurate, and an entry it accepts is
/// one the compiler expands. The owner splits on commas outside quotes
/// and canonicalizes each part, so whitespace and case variants
/// (`a1, b1`), quoted whole subscripts (`"a1,b1"`) and comma-containing
/// element names all resolve.
///
/// Indexed-dimension nuance: the combination keys are the exact
/// `SubscriptIterator` strings (`"1"`), so an alternate numeric spelling
/// like `"01"` matches nothing and IS warned -- which is also what every
/// consumer does with it.
///
/// The complementary GH #905 shape is the second advisory: one Warning-
/// severity [`simlin_base::common::ErrorCode::MissingElementEquation`] per declared
/// element combination no arm covers, in row-major order, each naming its
/// element (`Error::element`) -- the elements `compiler::expand_per_element`
/// assigns a fabricated 0. Coverage is `variable::elements_without_an_arm` over the PARSED
/// equation the compiler expands, not the entry list: an entry with an empty
/// equation is no arm, an empty EXCEPT default covers nothing, and a gf-only
/// entry is an arm. A variable carrying a fatal diagnostic (an arm that does
/// not parse, say) is skipped: it never evaluates, so its own error is the
/// report. It reads the same keys as the first advisory, so an entry that
/// one accepts covers its element and a typo'd entry fires both.
///
/// Both are Warnings, not Errors, deliberately. Vensim defines a
/// subscripted variable on part of its range as a matter of course
/// (`h[DimA] :EXCEPT: [SubA] = 8` defines `h[A1]` only), and its own output
/// (`test/sdeverywhere/models/except/except.dat`) lists no `h[A2]`: the
/// element does not exist there, so the fabricated 0 the MDL import gives it
/// is a value nothing in a valid Vensim model reads. An Error would refuse
/// those models; a Warning tells an API-built model exactly which elements
/// it left without an equation.
///
/// An unresolvable dimension NAME is skipped entirely: the equation already
/// surfaces `BadDimensionName` through `compile_var_fragment`, and cascading
/// one warning per entry on top of it would be noise. Variables are visited
/// in sorted-name order and duplicate unknown keys deduplicated so
/// accumulation is deterministic.
fn emit_element_subscript_warnings(db: &dyn Db, model: SourceModel, project: SourceProject) {
    use simlin_base::common::{CanonicalElementName, ErrorCode, ErrorKind};

    let source_vars = model.variables(db);
    let mut var_names: Vec<&String> = source_vars.keys().collect();
    var_names.sort_unstable();

    let project_dims = project.dimensions(db);
    let model_name = model.name(db);

    for var_name in var_names {
        let svar = &source_vars[var_name];
        let equation = svar.equation(db);
        let simlin_base::datamodel::Equation::Arrayed(dim_names, elements, _, _) = equation else {
            continue;
        };
        if dim_names.is_empty() {
            continue;
        }

        // Any unresolved dimension name means the equation already carries
        // BadDimensionName -- skip rather than cascade on top of it.
        let Some(dims) = resolve_equation_dimensions(project_dims, dim_names) else {
            continue;
        };

        // The declared combinations' keys -- the same keys
        // `compiler::expand_per_element` expands the arms against --
        // materialized once per arrayed variable.
        let combination_keys: IdentSet<CanonicalElementName> =
            simlin_base::dimensions::SubscriptIterator::new(&dims)
                .map(|combination| CanonicalElementName::from_parts(&combination))
                .collect();

        let mut warned: IdentSet<CanonicalElementName> = IdentSet::default();
        for (subscript, _, _, _) in elements {
            let key = CanonicalElementName::from_subscript(subscript);
            if combination_keys.contains(&key) {
                continue;
            }
            if !warned.insert(key.clone()) {
                continue;
            }
            let dims_display = dim_names.join(", ");
            let msg = format!(
                "array variable '{var_name}' has an equation for element '{subscript}', but \
                 '{subscript}' does not name an element of its dimension(s) [{dims_display}]; \
                 the equation is ignored"
            );
            Diagnostic {
                model: model_name.clone(),
                variable: Some(var_name.clone()),
                owner: None,
                severity: DiagnosticSeverity::Warning,
                error: DiagnosticError::Model(
                    Error::new(
                        ErrorKind::Model,
                        ErrorCode::UnknownElementSubscript,
                        Some(msg),
                    )
                    .in_element(&key),
                ),
            }
            .accumulate(db);
        }

        // The declared elements no arm covers: `compiler::arrayed_arm` gives
        // each of these the fabricated 0. Read off the parsed equation (a memo
        // read, see `parsed_equation_ast`) and the per-element table layout,
        // the two shapes the compiler expands. One Warning per element, in
        // row-major order, so a run reports the same rows every time.
        let parsed = parse_source_variable(db, *svar, project);
        let Some(ast) = parsed.variable.ast() else {
            continue;
        };
        // A variable that will not compile never evaluates, so there is no
        // fabricated 0 to name: an arm that does not parse is dropped from the
        // map like an empty one, but it is reported by its own parse error,
        // and "evaluates to 0" would be false beside it.
        if parsed.variable.fatal_diagnostics().next().is_some() {
            continue;
        }
        // An element's own table is an arm; the variable's, which fills the
        // slots of elements without one, is not.
        let own_tables: IdentSet<CanonicalElementName> = match equation {
            simlin_base::datamodel::Equation::Arrayed(_, arms, _, _) => arms
                .iter()
                .filter(|(_, _, _, gf)| gf.is_some())
                .map(|(subscript, ..)| CanonicalElementName::from_subscript(subscript))
                .collect(),
            _ => IdentSet::default(),
        };
        let missing = crate::variable::elements_without_an_arm(ast, |key| own_tables.contains(key));
        for key in &missing {
            let msg = format!(
                "array variable '{var_name}' has no equation for '{}': no element entry \
                 names it and no default equation applies, so it evaluates to 0",
                key.as_str()
            );
            Diagnostic {
                model: model_name.clone(),
                variable: Some(var_name.clone()),
                owner: None,
                severity: DiagnosticSeverity::Warning,
                error: DiagnosticError::Model(
                    Error::new(
                        ErrorKind::Model,
                        ErrorCode::MissingElementEquation,
                        Some(msg),
                    )
                    .in_element(key),
                ),
            }
            .accumulate(db);
        }
    }
}

/// Resolve an arrayed equation's dimension NAMES against the project's
/// dimension declarations, by canonical name -- the same rule as
/// `variable::get_dimensions`. `None` if any name is unresolvable, which means
/// the equation already carries `BadDimensionName` from `compile_var_fragment`.
///
/// Shared by the two arrayed-equation advisories so they cannot drift about what
/// a dimension name resolves to.
fn resolve_equation_dimensions(
    project_dims: &[simlin_base::datamodel::Dimension],
    dim_names: &[String],
) -> Option<Vec<simlin_base::dimensions::Dimension>> {
    dim_names
        .iter()
        .map(|name| {
            let canonical = simlin_base::canonicalize(name);
            project_dims
                .iter()
                .find(|d| simlin_base::canonicalize(d.name()) == canonical)
                .map(simlin_base::dimensions::Dimension::from)
        })
        .collect()
}

/// The parsed `Ast` for `var`'s equation, or `None` when it has none (an
/// unparseable equation or an unresolvable dimension name, both of which
/// `compile_var_fragment` already reports).
///
/// This is a memo READ, not a parse. `model_all_diagnostics` triggers
/// `compile_var_fragment` for every variable before this pass runs, and that
/// path parses through `parse_source_variable` -- the one parse memo a
/// variable has, so it is already populated and shared.
///
/// Callers must still gate on `variable::may_have_unfilled_arms` first: this is
/// cheap, but the classification it feeds walks the equation's declared slots.
fn parsed_equation_ast(
    db: &dyn Db,
    project: SourceProject,
    var: SourceVariable,
) -> Option<simlin_base::ast::Ast<simlin_base::ast::Expr0>> {
    let parsed = parse_source_variable(db, var, project);
    parsed.variable.ast().cloned()
}

/// Is `var`'s own equation only a FALLBACK -- a stand-in for a value a calling
/// model normally supplies -- rather than the formula that produces its value?
///
/// A module input port's equation is dead whenever a caller binds the port: the
/// compiler replaces it with the caller's expression, so the port simulates as
/// the caller's value. Warning about a NaN there is a false positive in every
/// clause -- the port is not NaN, nothing downstream of it is NaN, and nobody
/// forgot to write anything (verified on a running two-instance model: the port
/// reads 5 and its consumer 10, with no NaN in the results).
///
/// The engine has TWO spellings of "input port" and this needs both. The second
/// is NOT subsumed by the first -- checked by running the suite with only the
/// first, which brings all five stdlib findings back:
///
/// 1. `can_be_module_input` -- XMILE `access="input"`, the declaration a modeller
///    writes on a reusable sub-model of their own. This is the general rule, and
///    the one that matters: the `NAN`-port idiom is one we author and ship in
///    clause 2's templates, so it is the shape a modeller copies from us.
/// 2. [`source_model_is_stdlib`] -- our five SMOOTH/DELAY/TREND templates declare
///    `initial_value` as `<eqn>NAN</eqn>` but carry `Compat::default()`, because
///    they detect binding with the `isModuleInput(initial_value)` builtin in the
///    consuming equation instead of with `access="input"`. `db::sync` splices
///    every template into every project, so without this clause every model ever
///    compiled reports five findings it did not earn. It is the shared predicate
///    (GH #988), not a third spelling of the stdlib test.
///
/// Collapsing the two would mean marking the templates' ports `access="input"`,
/// which changes `can_be_module_input` on shipped stdlib variables and therefore
/// module instantiation itself -- far past what a diagnostic should move.
///
/// The cost, accepted: an input port that NO caller binds does fall back to its
/// own equation, and a NaN one really is NaN. That case now goes unwarned.
/// Recovering it needs per-instantiation binding analysis, and the rule this
/// diagnostic states is about a formula nobody wrote -- an input port's equation
/// is not where its value comes from.
fn equation_is_a_module_input_fallback(
    db: &dyn Db,
    model: SourceModel,
    var: SourceVariable,
) -> bool {
    var.can_be_module_input(db) || source_model_is_stdlib(db, model)
}

/// Emit one Warning-severity [`simlin_base::common::ErrorCode::UnfilledEquation`]
/// diagnostic per variable in `model` whose equation is nothing but the NaN
/// literal (`crate::variable::unfilled_arms`).
///
/// What the shape means and why it earns a diagnostic is on the `ErrorCode`
/// variant and, one level down, on `simlin_base::float`'s module docs. What follows is
/// only what is specific to emitting it HERE.
///
/// Engine-side rather than reader-side on purpose: `compat::open_vensim` returns
/// a bare `Result<Project>` with no warnings channel, while this accumulator
/// already reaches every consumer (the CLI, MCP, the FFI, pysimlin). Emitting
/// here also covers a hand-authored XMILE `<eqn>NAN</eqn>`, which is correct --
/// the variable has no usable equation however it got that way.
///
/// Module input ports are skipped -- see [`equation_is_a_module_input_fallback`],
/// which is load-bearing rather than tidy.
///
/// Warning, not Error: the model still compiles and the rest of it is worth
/// simulating. `FormattedErrors::push` counts `Error` severity only, so this
/// cannot raise `has_model_errors` / `has_variable_errors` and cannot turn a
/// passing CLI run or `get_errors` check red.
///
/// Variables are visited in sorted-name order so accumulation is deterministic.
fn emit_unfilled_equation_warnings(db: &dyn Db, model: SourceModel, project: SourceProject) {
    use crate::variable::{UnfilledArms, may_have_unfilled_arms, unfilled_arms};
    use simlin_base::common::{ErrorCode, ErrorKind};

    let source_vars = model.variables(db);
    let mut var_names: Vec<&String> = source_vars.keys().collect();
    var_names.sort_unstable();

    let model_name = model.name(db);
    // A variable literally named `nan` makes the stored text `NAN` ambiguous --
    // see `may_have_unfilled_arms`. The map is canonically keyed, so this covers
    // every spelling (`NaN`, `NAN`, ...) that canonicalizes to the same name.
    let nan_names_a_variable = source_vars.contains_key("nan");
    for var_name in var_names {
        let svar = source_vars[var_name];
        if equation_is_a_module_input_fallback(db, model, svar) {
            continue;
        }
        // Cheap TEXT test FIRST, so an ordinary variable pays only this. The
        // classification below walks the equation's declared slots, and this
        // pass runs on the interactive path, so an arrayed variable must not pay
        // for a warning it cannot emit. Every finding names an arm or the
        // default, so a variable with no lone-NaN text among them has nothing to
        // report.
        if !may_have_unfilled_arms(svar.equation(db), nan_names_a_variable) {
            continue;
        }
        let Some(ast) = parsed_equation_ast(db, project, svar) else {
            continue;
        };
        let Some(unfilled) = unfilled_arms(&ast) else {
            continue;
        };
        // A stock's `equation` is its INITIAL VALUE, not a formula re-evaluated
        // each step, so "has no equation" reads oddly for a stock that has
        // flows. The NaN claim below is unchanged either way -- a NaN initial
        // poisons the integration for the whole run.
        let (noun, missing) = if svar.kind(db) == SourceVariableKind::Stock {
            ("stock", "no initial value")
        } else {
            ("variable", "no equation")
        };
        let subject = match &unfilled {
            UnfilledArms::Whole => format!("{noun} '{var_name}' has {missing}"),
            UnfilledArms::Partial { elements, default } => {
                let mut arms: Vec<String> = elements.iter().map(|e| format!("'{e}'")).collect();
                if *default {
                    arms.push("every element with no equation of its own".to_string());
                }
                format!(
                    "array {noun} '{var_name}' has {missing} for {}",
                    arms.join(", ")
                )
            }
        };
        // The NaN claim is deliberately scoped to ARITHMETIC. NaN is not
        // absorbing through comparisons -- `IF x > 0 THEN 1 ELSE 0` reading a
        // NaN `x` returns a finite 0 -- so "every variable downstream is NaN"
        // would be false guidance for exactly the backward search this
        // diagnostic exists to shorten (see `simlin_base::float`).
        let msg = format!(
            "{subject}: a NaN literal stands where the formula belongs, so it simulates as NaN, \
             and that NaN spreads through arithmetic into whatever reads it. Vensim's Sketch \
             tool writes 'A FUNCTION OF(...)' for an equation that has not been written yet and \
             refuses to simulate a model containing one; our importer stores that placeholder as \
             this NaN literal."
        );
        Diagnostic {
            model: model_name.clone(),
            variable: Some(var_name.clone()),
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: DiagnosticError::Model(Error::new(
                ErrorKind::Model,
                ErrorCode::UnfilledEquation,
                Some(msg),
            )),
        }
        .accumulate(db);
    }
}

/// Format an f64 for an advisory message: up to 4 decimal places with
/// trailing zeros (and a bare trailing dot) trimmed, so an accumulated-sum
/// artifact like `0.7 + 0.2 + 0.4 = 1.2999999999999998` reads as "1.3"
/// instead of the shortest-round-trip tail. Falls back to the full `{}` form
/// when 4 decimals would materially distort the value (relative error above
/// 1e-3, e.g. a tiny transit like 1e-5 must not display as "0"). Display
/// only -- the untrimmed value never feeds back into computation.
fn fmt_diag_value(v: f64) -> String {
    let fixed = format!("{v:.4}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    match trimmed.parse::<f64>() {
        Ok(r) if (r - v).abs() <= 1e-3 * v.abs() => trimmed.to_string(),
        _ => format!("{v}"),
    }
}

/// The warning for sim specs whose declared save step is not a whole number
/// of time steps, saying what the saved rows are instead (the rule is
/// `results::Specs`'s); `None` for specs with no save step, one on the step
/// grid, or a time step no run can be made with (another diagnostic's
/// concern).
fn save_step_warning(specs: &simlin_base::datamodel::SimSpecs) -> Option<DiagnosticError> {
    let value = |dt: &simlin_base::datamodel::Dt| match dt {
        simlin_base::datamodel::Dt::Dt(v) => *v,
        simlin_base::datamodel::Dt::Reciprocal(v) => 1.0 / *v,
    };
    let dt = value(&specs.dt);
    let declared = value(specs.save_step.as_ref()?);
    if !(dt > 0.0 && dt.is_finite() && declared.is_finite())
        || simlin_base::results::save_step_is_on_the_step_grid(dt, declared)
    {
        return None;
    }
    let rows = if declared < dt {
        "every step is saved".to_string()
    } else {
        "each saved row is the first step at or after its save time, up to one time step late"
            .to_string()
    };
    Some(DiagnosticError::Model(Error::new(
        simlin_base::common::ErrorKind::Model,
        simlin_base::common::ErrorCode::SaveStepOffTheStepGrid,
        Some(format!(
            "the save step {declared} is not a whole number of time steps of {dt}: {rows}"
        )),
    )))
}

/// Validate each explicit module variable in `model`: the model it names and
/// the wiring of its inputs.
///
/// A module reference is `{ src, dst }` where `dst` is the module-qualified
/// `{module}·{port}` form naming an input of the target model and `src` is a
/// variable in the enclosing model. `build_module_inputs` SILENTLY DROPS a
/// reference whose `dst` does not match an existing child input -- the port then
/// reads its default and the simulation is quietly wrong, with no error -- so a
/// mis-wired input is reported here, as a Warning (partial-result philosophy: it
/// should not block the rest of the model).
///
/// A module whose non-empty `model_name` names no project model (a reference to
/// a deleted model) is an Error (`BadModelName`): the project cannot compile
/// without that model, and assembly -- the only other place that notices -- runs
/// on a compile, never on this diagnostic pass, so this is where the refusal is
/// explained. An EMPTY `model_name` is skipped: it is the normal freshly-drawn
/// state, and a module the modeller has not pointed anywhere yet is not a
/// defect to report on every keystroke.
///
/// Wiring is validated conservatively to avoid false positives:
/// - empty placeholder endpoints (the new-row UI pattern) are skipped;
/// - a `src` is checked only when it is a bare ident (no `·`) and not an engine
///   synthetic (`$⁚…`) -- a qualified cross-module output or temporary is left
///   to the equation checker.
#[salsa::tracked]
pub fn model_module_wiring_diagnostics(db: &dyn Db, model: SourceModel, project: SourceProject) {
    let source_vars = model.variables(db);
    let project_models = project.models(db);
    let model_name = model.name(db);

    let mut module_names: Vec<&String> = source_vars
        .iter()
        .filter(|(_, sv)| sv.kind(db) == SourceVariableKind::Module)
        .map(|(name, _)| name)
        .collect();
    module_names.sort_unstable();

    let emit = |code: simlin_base::common::ErrorCode, message: String| {
        Diagnostic {
            model: model_name.clone(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: DiagnosticError::Model(Error::new(
                simlin_base::common::ErrorKind::Model,
                code,
                Some(message),
            )),
        }
        .accumulate(db);
    };

    for module_name in module_names {
        let svar = &source_vars[module_name];
        let child_canonical = simlin_base::canonicalize(svar.model_name(db));
        let Some(child_model) = project_models.get(child_canonical.as_ref()) else {
            if !child_canonical.is_empty() {
                Diagnostic {
                    model: model_name.clone(),
                    variable: Some(module_name.clone()),
                    owner: None,
                    severity: DiagnosticSeverity::Error,
                    error: DiagnosticError::Model(Error::new(
                        simlin_base::common::ErrorKind::Model,
                        simlin_base::common::ErrorCode::BadModelName,
                        Some(format!(
                            "module '{module_name}' references model '{}', which is not in the project",
                            svar.model_name(db)
                        )),
                    )),
                }
                .accumulate(db);
            }
            continue;
        };
        let child_vars = child_model.variables(db);
        let prefix = crate::db::module_input_prefix(module_name);

        for reference in svar.module_refs(db).iter() {
            let dst = simlin_base::canonicalize(&reference.dst);
            let port = if dst.is_empty() {
                None
            } else {
                crate::db::port_of(&prefix, &dst)
            };
            if !dst.is_empty() && !port.is_some_and(|port| child_vars.contains_key(port)) {
                emit(
                    simlin_base::common::ErrorCode::BadModuleInputDst,
                    format!(
                        "module '{module_name}' input wiring target '{}' does not name an input of model '{}'",
                        reference.dst, child_canonical
                    ),
                );
            }

            let src = simlin_base::canonicalize(&reference.src);
            // A reference to one of this instance's own ports whose `src` is
            // inside the instance's namespace binds no port
            // (`db::assemble::bound_port`): the port keeps its default and
            // the reference is dead. XMILE 1.0 section 4.7.1 places every
            // connection at the lowest common ancestor of the submodel
            // hierarchy, which is where a `src` spelled through an instance
            // arises (`from="Sub.y"`); whether a connect from an instance to
            // that same instance has a defined meaning is unverified (the
            // section does not say), so it is reported, never silently
            // dropped. A `src` inside the namespace with a `dst` outside it
            // is a connection between two instances recorded on the source
            // instance, and the `dst` arm above is its report.
            if port.is_some() && src.starts_with(prefix.as_str()) {
                emit(
                    simlin_base::common::ErrorCode::BadModuleInputSrc,
                    format!(
                        "module '{module_name}' input source '{}' is inside the module's own \
                         namespace, so the wiring binds no input of model '{}': an input's \
                         source must be a variable of model '{model_name}'",
                        reference.src, child_canonical
                    ),
                );
            }
            if !src.is_empty()
                && !src.contains('\u{00B7}')
                && !src.starts_with("$\u{205A}")
                && !source_vars.contains_key(src.as_ref())
            {
                emit(
                    simlin_base::common::ErrorCode::BadModuleInputSrc,
                    format!(
                        "module '{module_name}' input source '{}' does not name a variable in model '{model_name}'",
                        reference.src
                    ),
                );
            }
        }
    }
}

/// The `CircularDependency` diagnostic for a model that can REACH a module
/// cycle, or `None` when its reachable subgraph is acyclic.
///
/// Driving a reaching model's per-model passes would take `compile_var_fragment`
/// into the recursive `compute_layout` query (through `model_shape`), which salsa turns into an
/// unrecoverable dependency-graph cycle panic (GH #806). Both diagnostic
/// collectors must therefore consult this FIRST and report the cycle instead of
/// running the passes -- and both must scope it to REACHABILITY, so an
/// unrelated draft cycle elsewhere in the project does not suppress a valid
/// model's own diagnostics.
///
/// It is one function rather than the same six lines in each collector because
/// the two disagreeing is precisely how this went wrong: the whole-project
/// collector had the gate and the per-model one did not, so the identical
/// project panicked or reported cleanly depending on which `pub` entry point
/// the caller happened to pick.
fn module_cycle_diagnostic(
    db: &dyn Db,
    project: SourceProject,
    model_name: &str,
) -> Option<Diagnostic> {
    project_module_graph(db, project)
        .cycle_error_from(model_name)
        .map(|(code, message)| Diagnostic {
            model: model_name.to_string(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Error,
            error: DiagnosticError::Model(Error::new(
                simlin_base::common::ErrorKind::Model,
                code,
                Some(message),
            )),
        })
}

/// Collect every `Diagnostic` accumulated during `model_all_diagnostics` for a
/// single model.
///
/// A model that reaches a module cycle reports that cycle and nothing else; see
/// [`module_cycle_diagnostic`] for why the passes must not run at all.
///
/// Identical rows collapse after attribution, first occurrence kept, compared
/// by full equality: the initial and flow phases of one fragment refusing the
/// same construct, or the per-element helpers of one apply-to-all parent
/// refusing it at the same span of the parent's equation, are one defect, not
/// one per phase or per element. A row that differs in any field -- another
/// variable, span, reason or severity -- is a distinct source and survives.
///
/// The rows about units are this engine's own unit pass's, which no host shows
/// ([`collect_diagnostics_but_units`]).
pub fn collect_model_diagnostics(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    overlay: LtmOverlay,
) -> Vec<Diagnostic> {
    collect_model(db, model, project, overlay, true)
}

fn collect_model(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    overlay: LtmOverlay,
    units: bool,
) -> Vec<Diagnostic> {
    if let Some(diagnostic) = module_cycle_diagnostic(db, project, model.name(db)) {
        return vec![diagnostic];
    }
    let mut all = model_all_diagnostics::accumulated::<Diagnostic>(db, model, project, overlay);
    if units {
        use crate::db::units::check_model_units;
        all.extend(check_model_units::accumulated::<Diagnostic>(
            db, model, project,
        ));
    }
    let mut seen: std::collections::HashSet<&Diagnostic> = std::collections::HashSet::new();
    all.into_iter()
        .filter(|diagnostic| units || !matches!(diagnostic.error, DiagnosticError::Unit(_)))
        .filter(|diagnostic| seen.insert(diagnostic))
        .cloned()
        .collect()
}

/// Collect all diagnostics for every model in a synced project.
///
/// Project-level failures are emitted here, directly from their memoized
/// derivation, rather than accumulated by whichever tracked query happens to
/// derive them. There is exactly one of each per project, so a per-model
/// accumulator drain would report N copies -- and a value accumulated inside a
/// memo body silently disappears once salsa's accumulator DFS prunes the
/// subtree it lives in (see `db::macro_registry`, and the module-level note
/// above `unit_warning_fixture` in `db/diagnostic_tests.rs`).
pub fn collect_all_diagnostics(
    db: &SimlinDb,
    project: SourceProject,
    overlay: LtmOverlay,
) -> Vec<Diagnostic> {
    collect_project(db, project, overlay, true)
}

/// [`collect_all_diagnostics`] but for what is about units, which simlin-compiler
/// checks for every host (`crate::simulation::units::check`): the unit pass
/// does not run.
pub fn collect_diagnostics_but_units(
    db: &SimlinDb,
    project: SourceProject,
    overlay: LtmOverlay,
) -> Vec<Diagnostic> {
    collect_project(db, project, overlay, false)
}

fn collect_project(
    db: &SimlinDb,
    project: SourceProject,
    overlay: LtmOverlay,
    units: bool,
) -> Vec<Diagnostic> {
    let mut all = Vec::new();

    // A unit declaration that failed to parse belongs to the project's `units`
    // list, not to any model. Read from the memoized derivation rather than
    // drained from the accumulator, for the reasons on `UnitsContextResult`.
    let declared = units.then(|| project_units_context_result(db, project));
    for (unit_name, eq_errors) in declared.into_iter().flat_map(|c| &c.definition_errors) {
        for eq_err in eq_errors {
            all.push(Diagnostic {
                model: String::new(),
                variable: Some(unit_name.clone()),
                owner: None,
                severity: DiagnosticSeverity::Error,
                error: DiagnosticError::Unit(UnitError::DefinitionError(eq_err.clone())),
            });
        }
    }

    // An invalid macro set (recursion cycle / duplicate macro name / macro-model
    // collision) is a single project-level fact, carried as a memoized value on
    // `project_macro_registry` and read here rather than accumulated there.
    // Emitted before the per-model passes so the ordering is deterministic.
    if let Some((code, message)) = crate::db::macro_registry::project_macro_registry(db, project)
        .build_error
        .as_ref()
    {
        all.push(Diagnostic {
            model: String::new(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Error,
            error: DiagnosticError::Model(Error::new(
                simlin_base::common::ErrorKind::Model,
                *code,
                Some(message.clone()),
            )),
        });
    }

    // The project's sim specs belong to no model, like the two facts above.
    if let Some(warning) = save_step_warning(project.sim_specs(db)) {
        all.push(Diagnostic {
            model: String::new(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Warning,
            error: warning,
        });
    }

    // Models whose names canonicalize alike are a project-level fact too: one
    // row per group, under no model, since the models it names are not all
    // reachable through `models`.
    for (canonical, spellings) in project_duplicate_models(db, project) {
        all.push(Diagnostic {
            model: String::new(),
            variable: None,
            owner: None,
            severity: DiagnosticSeverity::Error,
            error: DiagnosticError::Model(Error::new(
                simlin_base::common::ErrorKind::Model,
                simlin_base::common::ErrorCode::DuplicateVariable,
                Some(simlin_base::common::duplicate_model_message(
                    canonical, spellings,
                )),
            )),
        });
    }

    // Sorted (GH #999): `models` is a HashMap, whose per-instance order would
    // reorder the per-model diagnostic BLOCKS run to run on any multi-model
    // project.
    let mut sorted_models: Vec<_> = project.models(db).iter().collect();
    sorted_models.sort_unstable_by_key(|(name, _)| name.as_str());
    for (_name, source_model) in sorted_models {
        // The module-cycle gate lives in `collect_model_diagnostics` (see
        // `module_cycle_diagnostic`): a model that reaches a cycle reports the
        // cycle instead of running its passes, and a model that reaches none is
        // processed normally -- so an unrelated draft cycle elsewhere in the
        // project does not hide a valid model's diagnostics (GH #806). This
        // loop carries no copy of that gate: two copies is how the per-model
        // entry point once came to be missing it.
        all.extend(collect_model(db, *source_model, project, overlay, units));
    }
    all
}
