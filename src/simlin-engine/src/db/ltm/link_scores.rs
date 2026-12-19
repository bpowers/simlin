// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Link-score emission for LTM synthetic variables.
//!
//! These helpers were lifted verbatim out of `model_ltm_variables`'s body
//! (they were top-level `fn` items nested in the function, capturing nothing
//! from the enclosing scope). They decide a causal edge's link-score
//! dimensions and emit the per-edge / per-shape / through-aggregate
//! `LtmSyntheticVar`s; `model_ltm_variables` (in the parent module) calls
//! them as `link_scores::*`.

use std::collections::{HashMap, HashSet};

use simlin_base::common::{Canonical, Ident, IdentSet};

use crate::db::{
    Db, LtmArm, LtmEquation, LtmLinkId, LtmSyntheticVar, RefShape, SourceModel, SourceProject,
    SourceVariable, lowered_variable_by_name, model_variable_by_name, project_dimensions_context,
};
use crate::variable::SourceVariableKind;

use crate::ltm_augment::DepElementPin;

use super::LtmWarnings;
use super::compile::{ShapedLinkScore, shaped_link_score};
use super::endpoint_dimensions;
use super::loops::{
    ReadSliceRow, ReadSliceRowParts, cartesian_subscripts, read_slice_row_parts, read_slice_rows,
};
use super::parse::{ltm_equation_dimensions, retarget_ltm_equation_dims};

/// The arrayed deps of one target equation that a per-element link-score
/// partial can element-pin, each with its DECLARED dimensions.
///
/// The declared dimensions are what the pin is projected over (GH #974), so
/// they are resolved once per target equation here and reused for every target
/// element by [`crate::ltm_augment::dep_element_pins`]. A dep is a candidate
/// when it is a non-module arrayed model variable and `keep` admits it (the
/// per-element emitter excludes the live source, whose pinning is the wrap's
/// job); whether it can actually be pinned AT a given element is the
/// projection's answer, not this filter's.
///
/// `tables` carries the equation's `LOOKUP` TABLE holders, which are NOT in
/// `deps` and must still be pinned (GH #984). A graphical-function holder is
/// deliberately absent from the dependency set -- `classify_dependencies` puts
/// it in `referenced_tables` and keeps it out of `all` (GH #606) so a table
/// reference creates no runlist-ordering or causal edge -- and pinning is a
/// COMPILABILITY obligation, not an attribution one: `tbl[region]` reaching a
/// scalar fragment with its dimension-name index intact does not lower
/// (`DimensionInScalarContext`), so the whole link score is dropped. Widening
/// only the PIN candidates keeps the two obligations separate: the holder gets
/// its index pinned while still earning no causal edge and no score.
///
/// The table HEAD is never frozen, but NOT because this set stays narrow --
/// that causal claim was here and is false. The head is protected structurally,
/// by `wrap_non_matching_in_previous`'s `LOOKUP` arm: it routes argument 0 to
/// `freeze_lookup_table_indices`, which rewrites INDICES and leaves the ident
/// alone REGARDLESS of `other_deps`. Verified by widening the wrap's dep set
/// with `referenced_tables` and re-running: series bit-identical, whole suite
/// green. (Freezing it would indeed fail -- a table-only variable has no value
/// slot, so `LOOKUP(PREVIOUS(tbl), x)` is `DoesNotExist` -- but nothing here is
/// what prevents it.) Keeping the sets apart is an ATTRIBUTION decision, stated
/// above: a table cannot vary, so it must earn no edge. Recorded precisely
/// because the false version told the next reader that a future widening of the
/// dep set would be dangerous, when it is merely wrong for a different reason.
///
/// What this does NOT establish: that a table argument is always pinnable this
/// way. Every one of C-LEARN's 413 occurrences is the IDENTITY shape -- the
/// holder's declared axis IS the dimension the index spells, and the target
/// iterates it -- so the projection is the identity and no dimension mapping is
/// consulted. That is a measured property of one corpus, not of the language: a
/// model reading a table declared over a DIFFERENT axis than the target iterates
/// needs a mapped element correspondence, and it gets the executed one
/// (`DimensionsContext::executed_read_correspondence`, GH #997) whichever
/// dimension the index names. A pair with no declared correspondence and no
/// shared element name lands in `dep_element_pins`' incomplete arm and keeps
/// the loud drop.
fn pinnable_arrayed_deps(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    deps: &IdentSet<Ident<Canonical>>,
    tables: &std::collections::BTreeSet<Ident<Canonical>>,
    keep: impl Fn(&Ident<Canonical>) -> bool,
) -> Vec<(Ident<Canonical>, Vec<simlin_base::dimensions::Dimension>)> {
    let mut pinnable: Vec<(Ident<Canonical>, Vec<simlin_base::dimensions::Dimension>)> = deps
        .iter()
        .chain(tables.iter())
        .cloned()
        .collect::<IdentSet<_>>()
        .iter()
        .filter(|d| keep(d))
        .filter_map(|d| {
            let dims = endpoint_dimensions(db, model, project, d.as_str())?;
            (!dims.is_empty()).then(|| (d.clone(), dims))
        })
        .collect();
    // `deps` is a `HashSet`, and the pin table it feeds is consumed as a map,
    // so ordering is unobservable in the emitted text -- sorted anyway so a
    // debug dump of this vector is reproducible run to run.
    pinnable.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    pinnable
}

/// The target element as a POSITIONAL tuple over `to_dims`: one bare element
/// name per axis, in axis order, duplicates and all.
///
/// This -- not a map keyed by dimension name -- is what the pin projection
/// consumes, because a target may repeat a dimension (`target[D,D]`) and the two
/// axes then read different coordinates. Empty when the tuple's arity does not
/// match, which the projection reads as "no axis resolves".
fn target_element_parts(
    to_dims: &[simlin_base::dimensions::Dimension],
    element: &str,
) -> Vec<String> {
    let parts: Vec<String> = element.split(',').map(|p| p.trim().to_string()).collect();
    if parts.len() == to_dims.len() {
        parts
    } else {
        Vec::new()
    }
}

/// The projection data one target element supplies: target dimension
/// (canonical) -> (that element's coordinate on the dimension, its index within
/// the dimension's element list).
///
/// Keyed by NAME, so a target that repeats a dimension is not representable
/// here: the second axis overwrites the first. Its one remaining consumer
/// (`per_element_row_for_target`, whose `AxisRead::Iterated` interface is
/// name-keyed too) is guarded by `emit_per_element_link_scores` declining a
/// repeated-dimension target outright. The pin projection does NOT use this --
/// see [`target_element_parts`].
///
/// `element` is a comma-joined BARE element tuple over `to_dims`, and
/// `dim_element_lists` is `to_dims`' element lists (already computed by every
/// caller for `cartesian_subscripts`). A part that names no element of its
/// dimension leaves that dimension out of the map, which the row derivations
/// read as "not projectable" -- the conservative direction.
fn target_elem_by_dim_for(
    to_dims: &[simlin_base::dimensions::Dimension],
    dim_element_lists: &[Vec<String>],
    element: &str,
) -> HashMap<String, (String, usize)> {
    let parts: Vec<&str> = element.split(',').collect();
    if parts.len() != to_dims.len() {
        return HashMap::new();
    }
    let mut by_dim: HashMap<String, (String, usize)> = HashMap::with_capacity(to_dims.len());
    for ((dim, elems), part) in to_dims.iter().zip(dim_element_lists).zip(&parts) {
        if let Some(idx) = elems.iter().position(|e| e == part) {
            // FIRST occurrence wins: a dimension-NAME index resolves to the first
            // active axis with that name (`compiler::subscript`'s `ActiveDimRef`
            // is `active_dims.position(..)`), so if this map is ever asked about
            // a repeated dimension it should answer the way the compiler does.
            // `emit_per_element_link_scores` declines such a target outright, so
            // this is the fallback behind that guard rather than the guarantee.
            by_dim
                .entry(dim.name().to_string())
                .or_insert_with(|| ((*part).to_string(), idx));
        }
    }
    by_dim
}

/// The occurrence-stream slot each target element maps to when the
/// ceteris-paribus wrap walks one slot's expression at a time.
///
/// `build_arrayed_link_score_equation` wraps each `Ast::Arrayed` slot
/// separately, so the per-element slots are numbered in canonical
/// element-key-sorted order (the SiteId slot prefix
/// [`crate::ltm_augment::OccurrenceLookup::for_slot`] strips) with the default
/// equation the slot AFTER the last element; a scalar / `ApplyToAll` target is a
/// single slot `0`. Shared by every per-element link-score emitter
/// (`try_scalar_to_arrayed_link_scores`, `emit_per_element_link_scores`,
/// `emit_agg_to_target_link_scores`) so the slot map and `OccurrenceLookup::for_slot`
/// cannot disagree.
///
/// The `as u16` slot conversions below are in range by the LTM front door
/// (`db::ltm_ir::ast_site_width_rejection`), which refuses a target needing more
/// slots than `MAX_SITE_CHILDREN` can tell apart -- counting the trailing
/// default slot this type computes unconditionally, whether or not the target
/// declares a default equation.
struct ArrayedSlotMap {
    /// `None` for a scalar / `ApplyToAll` target (one slot `0`); otherwise the
    /// canonical-element-key -> slot map plus the default slot (`keys.len()`,
    /// the slot after the last explicit element).
    slots: Option<(HashMap<String, u16>, u16)>,
}

impl ArrayedSlotMap {
    fn new<E>(ast: &simlin_base::ast::Ast<E>) -> Self {
        use simlin_base::ast::Ast;
        let slots = if let Ast::Arrayed(_, per_elem, _, _) = ast {
            let mut keys: Vec<&simlin_base::common::CanonicalElementName> =
                per_elem.keys().collect();
            keys.sort();
            let map = keys
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str().to_string(), i as u16))
                .collect();
            Some((map, keys.len() as u16))
        } else {
            None
        };
        ArrayedSlotMap { slots }
    }

    /// The slot for `element` (raw/unqualified -- the `per_elem` key form): its
    /// own slot for an explicit `Ast::Arrayed` element, the default slot for an
    /// unlisted one, or `0` for a scalar / `ApplyToAll` target.
    fn slot_for(&self, element: &str) -> u16 {
        match &self.slots {
            None => 0,
            Some((map, default_slot)) => {
                let ce = simlin_base::common::CanonicalElementName::from_raw(element);
                map.get(ce.as_str()).copied().unwrap_or(*default_slot)
            }
        }
    }
}

/// The declared dimension names of `dims` in the project's datamodel casing
/// -- the names `parse_ltm_equation` feeds into `Equation::ApplyToAll`, which
/// `get_dimensions` resolves by exact string match against the project's
/// datamodel dimensions. A dimension the datamodel does not declare keeps its
/// canonical name.
pub(super) fn datamodel_dim_names(
    dims: &[simlin_base::dimensions::Dimension],
    dm_dims: &[simlin_base::datamodel::Dimension],
) -> Vec<String> {
    dims.iter()
        .map(|d| {
            let canonical = d.name();
            dm_dims
                .iter()
                .find(|dm| simlin_base::common::canonicalize(dm.name()).as_ref() == canonical)
                .map(|dm| dm.name().to_string())
                .unwrap_or_else(|| canonical.to_string())
        })
        .collect()
}

/// Whether `(from, to)` is a stock's structural inflow/outflow edge -- the one
/// Bare edge the wiring's pairing (`db::BareSpelling::StockFlow`) applies to.
fn is_structural_flow_to_stock(db: &dyn Db, model: SourceModel, from: &str, to: &str) -> bool {
    model.variables(db).get(to).is_some_and(|var| {
        var.kind(db) == crate::variable::SourceVariableKind::Stock
            && var
                .inflows(db)
                .iter()
                .chain(var.outflows(db).iter())
                .any(|flow| simlin_base::common::canonicalize(flow).as_ref() == from)
    })
}

/// Determine the dimensions a link score should carry.
///
/// Returns the target's dimension names when the edge is
/// same-dimension A2A or scalar-to-arrayed. Returns empty for
/// scalar edges, module-involved links (modules are scalar nodes),
/// and arrayed-to-scalar edges (cross-dimensional; handled by
/// `try_cross_dimensional_link_scores` which generates N separate
/// scalar variables).
///
/// `model` is consulted (via `model_edge_shapes`) only by the
/// mapped-dimension compatibility arm, which requires the edge to have a
/// `Bare`-classified reference site -- the exact condition under which the
/// element graph expands the edge as the mapped DIAGONAL rather than the
/// conservative cross-product (see the GH #527 comment in the body).
///
/// The returned names use the original datamodel casing (e.g.,
/// "Region" not "region") because `parse_ltm_equation` feeds them
/// into `Equation::ApplyToAll`, which `get_dimensions` resolves by
/// exact string match against the project's datamodel dimensions.
pub(super) fn link_score_dimensions(
    db: &dyn Db,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    dm_dims: &[simlin_base::datamodel::Dimension],
) -> Vec<String> {
    // A module is a scalar node in the causal graph; a helper has the shape
    // its storage has.
    let Some(to_dims) = endpoint_dimensions(db, model, project, to) else {
        return vec![];
    };
    if to_dims.is_empty() {
        return vec![];
    }
    let to_dims = &to_dims;

    let from_dims = endpoint_dimensions(db, model, project, from).unwrap_or_default();

    // Scalar source -> arrayed target. A scalar FLOW feeds every element of
    // its arrayed stock, and its flow-to-stock score is one arrayed variable
    // over the stock's dimensions (the flow broadcast into each element's net
    // flow): the element graph emits `flow -> stock[e]` for every element and
    // discovery's `expand_a2a_link_offsets` attaches a scalar source to every
    // target-element slot, so the arrayed score is the shape both read. Every
    // other scalar-source edge is NOT handled here: the main link-score loop
    // routes it to `try_scalar_to_arrayed_link_scores` (one scalar link score
    // per target element) before `emit_per_shape_link_scores` is reached, and
    // returning empty is the safe fallback if that routing is ever bypassed
    // (e.g. the target failed to lower): a scalar Bare link score
    // (`{from}→{to}`, no dims) parses to the useless-but-harmless edge
    // `(from, to)`.
    if from_dims.is_empty() {
        return if is_structural_flow_to_stock(db, model, from, to) {
            datamodel_dim_names(to_dims, dm_dims)
        } else {
            vec![]
        };
    }

    // Same-dimension A2A: both have identical dimension(s).
    // Partial-collapse: source has more dimensions than target, but all
    //   target dimensions are present in the source (e.g., source[D1,D2]
    //   -> target[D1]). The link score gets the target's (shared) dims.
    //
    // NOTE: When from_dims == to_dims and the dependency is CrossElement
    // (e.g., `share[R] = population[R] / SUM(population[*])`), this
    // creates only N diagonal link scores (one per element). Off-diagonal
    // link scores (e.g., population[boston] -> share[nyc]) are not
    // generated; the wildcard reducer already aggregates the
    // cross-element contribution into the diagonal A2A link score, and
    // build_element_level_loops uses those diagonal values when
    // emitting scalar Loops for the surviving cross-element circuits.
    //
    // Check whether this edge should use the target's dimensions for
    // the link score. This covers:
    // - Same-dimension A2A: from_dims == to_dims
    // - Partial-collapse: to_dims ⊆ from_dims (e.g., [D1,D2]→[D1])
    // - Broadcast: from_dims ⊆ to_dims (e.g., [D1]→[D1,D2])
    // - Mapped dimensions (GH #527): a differently-named pair related by
    //   a declared dimension mapping counts as corresponding, the same
    //   element correspondence the element graph's diagonal projection
    //   uses. Without this the mapped Bare A2A edge got a SCALAR link
    //   score whose equation referenced arrayed variables in scalar
    //   context (a compile failure, silently stubbed to 0) while the
    //   loop-score equations subscript the Bare name per slot -- the
    //   arrayed form both compiles (the equation's references resolve
    //   through the same mapping the model's own equations use) and
    //   resolves those per-slot references.
    //
    // In all these cases, the link score inherits the target's
    // dimensions so per-element values are computed via A2A expansion.
    let dim_ctx = project_dimensions_context(db, project);
    // The pairing is `db::analysis::bare_axis_pairing` -- the same one
    // `expand_same_element` emits the element edges from -- so "score arrayed
    // over the target's dims" holds exactly where the element edges are the
    // pairing's rows: a positionally paired axis (a shared name, or two indexed
    // axes of one size) always, a MAPPED pair only when the edge has a
    // `Bare`-classified site (PR #761 review, r3389029131). A `Bare` A2A score
    // is one arrayed variable with one slot per target element, and
    // `ltm_finding::expand_a2a_link_offsets` attaches each element edge of the
    // pairing to that slot; a `DynamicIndex` or `Wildcard` site's edges are the
    // conservative cross-product instead, and retargeting one of those to the
    // target's dims would shape per-slot DIAGONAL partials that the
    // off-diagonal loop links then read by target-element subscript -- silent
    // wrong-slot values. Denied the retarget, such an edge takes the GH #758
    // loud skip in `emit_per_shape_link_scores` (no link-score variable, loop
    // scores through the edge dropped, one Warning). A mixed edge (a Bare site
    // AND a DynamicIndex site on the same `(from, to)`) keeps the arrayed score
    // -- the Bare site needs it -- while its cross-product links still read
    // diagonal slots; that is the pre-existing mixed-shape conservatism family.
    // Absent-edge lookups (a `(from, to)` not in the causal graph, which the
    // emitters never produce) fail the gate, which errs toward the
    // conservative scalar.
    //
    // The pairing is positional and one-to-one (`match_axes_partial`), so a
    // target that repeats a dimension is covered axis by axis rather than by
    // name -- `cube[D1,D1] = pop[D1,D1]` pairs both occurrences and keeps its
    // arrayed score over `[D1,D1]`, the shape the compiler reads cell by cell.
    let edge_has_bare_site = crate::db::model_edge_shapes(db, model, project)
        .edge_shapes
        .get(&(from.to_string(), to.to_string()))
        .is_some_and(|shapes| shapes.contains(&RefShape::Bare));
    // A flow feeds its stock through the wiring's pairing (the full context,
    // a mapping onto a parent dimension included -- the element edges and
    // discovery's from-node projection pair it the same way); every other
    // edge is an equation read under pass 0's relations.
    let spelling = if is_structural_flow_to_stock(db, model, from, to) {
        crate::db::analysis::BareSpelling::StockFlow
    } else {
        crate::db::analysis::BareSpelling::Equation
    };
    let pairing = crate::db::analysis::bare_axis_pairing(&from_dims, to_dims, dim_ctx, spelling);
    let paired_pos = |axis: &crate::db::analysis::BareAxis| match axis {
        crate::db::analysis::BareAxis::Positional(pos) => Some(*pos),
        crate::db::analysis::BareAxis::Mapped { pos, .. } if edge_has_bare_site => Some(*pos),
        crate::db::analysis::BareAxis::Mapped { .. } | crate::db::analysis::BareAxis::Collapsed => {
            None
        }
    };
    // Same dims, a partial collapse (every target axis supplied) or a
    // broadcast (every source axis placed): in all three the link score
    // inherits the target's dimensions so per-element values are computed
    // via A2A expansion.
    let every_target_axis_supplied =
        (0..to_dims.len()).all(|pos| pairing.iter().any(|axis| paired_pos(axis) == Some(pos)));
    let every_source_axis_placed = pairing.iter().all(|axis| paired_pos(axis).is_some());
    let dims_compatible =
        from_dims == *to_dims || every_target_axis_supplied || every_source_axis_placed;

    if dims_compatible {
        // Map canonical dimension names back to their original
        // datamodel names for correct equation parsing.
        datamodel_dim_names(to_dims, dm_dims)
    } else {
        // Cross-dimensional (arrayed-to-scalar, or mismatched
        // dimensions). These edges are handled by
        // try_cross_dimensional_link_scores which generates N
        // separate scalar variables instead of one arrayed variable.
        // Return empty here so the normal A2A path is skipped.
        vec![]
    }
}

/// Generate per-element link score variables for a reducer edge, or
/// return `None` if the edge is not a reduce.
///
/// Two shapes are handled:
///   * **Full reduce** -- an arrayed source feeds a *scalar* target
///     through an array-reducing builtin (`total = SUM(pop[*])`). Each
///     source element gets its own scalar link score
///     `$⁚ltm⁚link_score⁚pop[e]→total` measuring how much varying that
///     single element affects the scalar target while holding all other
///     elements at `PREVIOUS`.
///   * **Partial reduce** -- an arrayed source feeds an *arrayed-result*
///     reducer whose dims are a strict subset of the source's dims
///     (`agg[D1] = SUM(matrix[D1,*])` collapses only `D2`). For each
///     `(d1, d2)` pair the relevant target is only `agg[d1]`, so the
///     link score is the per-`(d1, d2)` scalar variable
///     `$⁚ltm⁚link_score⁚matrix[d1,d2]→agg[d1]` (both axes ride in the
///     source subscript; only the surviving axis in the target
///     subscript). The ceteris-paribus partial holds the rest of the
///     `matrix[d1,*]` slice at `PREVIOUS`. All emitted vars are scalar
///     (`dimensions = vec![]`), consistent with the full-reduce naming
///     -- `parse_link_offsets` keeps element-level-on-both-sides names
///     as a single passthrough edge, so no parser change is needed.
///
/// **Row derivation (GH #765 / shape-expressiveness T3, invariant I4)**:
/// when `to` IS a variable-backed aggregate node reading `from` and the
/// shared [`crate::ltm_agg::variable_backed_reduce_agg`] gate admits it,
/// the rows / slots / co-reduced sets come from `read_slice_rows` over
/// `from`'s read slice -- `Pinned` axes fixed to their literal element,
/// subset-`Reduced` axes enumerated over the subset only -- so the divisor
/// is the true read count and unread rows get NO score, matching the
/// element edges `emit_agg_routed_edges` derives from the same slice.
/// Since GH #783 that match is structural, not coincidental: both surfaces
/// walk the ONE `read_slice_row_parts` derivation (`read_slice_rows` is its
/// comma-joined + co-reduced projection), so a change to the slice vocabulary
/// updates both in lockstep (invariant I4). For
/// an all-`Iterated`/full-extent slice the read rows ARE the cartesian
/// rows (byte-identical to the pre-T3 derivation). An ITERATED-DIM
/// PROJECTION FEEDER edge into a variable-backed reduce (GH #767 / T5:
/// `frac -> growth` for `growth[D1] = SUM(matrix[D1,*] * frac[D1])`,
/// whose dims EQUAL the owner's so the partial-reduce shape check below
/// would decline it) is routed FIRST, by the feeder's own slice, to
/// per-`(row, slot)` changed-last scores ([`iterated_feeder_row_scores`]).
/// The full `from_dims` cartesian product below remains only for edges
/// with NO variable-backed agg at all: the not-hoisted conservative family
/// (dynamic-index reducers, declined mappings, and the slice combinations
/// the I1 acceptance declines -- differing co-sources, non-projection
/// feeders like the GH #743 family's Pinned-axis residue). (The GH #764
/// broadcast/permuted result shapes mint SYNTHETIC aggs at enumeration, so
/// their edges route through the two-half agg emitters and never reach this
/// function.)
///
/// The BROADCAST-REDUCE shape (GH #777): an ARRAYED-owner scalar-result
/// Pinned/subset slice (`share[Region] = SUM(pop[nyc,*])` -- a
/// variable-backed agg with no `Iterated` axis whose single scalar value
/// broadcasts over `to`'s dims). The dedicated branch near the top of this
/// function ([`emit_broadcast_reduce_link_scores`]) emits the
/// per-(read-row, full-target-element) scalar scores
/// (`pop[nyc,p]→share[nyc]`, `pop[nyc,p]→share[boston]`, ...): each read
/// row feeds every target slot with the same value, so the row is fixed by
/// the slice and the slot ranges over `to`'s entire element set, in
/// lockstep with `emit_agg_routed_edges`' broadcast fan-out. It fires
/// BEFORE the partial-reduce `result_axis_names` containment check, so the
/// RELATED-dim spelling (`share[Region]`) and the DISJOINT-dim spelling
/// (`share[D9]`, `D9` not a source dim) are scored identically. (Pre-T3
/// this shape emitted full-cartesian per-`(row, slot)` garbage; pre-fix it
/// took a loud GH #758 skip -- both are retired.)
///
/// Returns `None` for scalar-to-scalar, same-dimension A2A, broadcast
/// (`from_dims ⊆ to_dims`), mismatched dimensions, module-involved
/// edges, and any edge where the reducer cannot be classified. Returns
/// `Some(vec![])` for SIZE edges (constant reducer, no scores) and the
/// remaining loud declines (the GH #780 projection-feeder doom and the
/// GH #778/#785 duplicated-dim skip).
#[allow(clippy::too_many_arguments)] // threads salsa keys + emission context
pub(super) fn try_cross_dimensional_link_scores(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    agg_nodes: &crate::ltm_agg::AggNodesResult,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    warnings: &mut LtmWarnings,
) -> Option<Vec<LtmSyntheticVar>> {
    // Only applies when the source is arrayed.
    let from_dims = endpoint_dimensions(db, model, project, from)?;
    if from_dims.is_empty() {
        return None;
    }
    let from_dims = &from_dims;

    let to_dims = &endpoint_dimensions(db, model, project, to)?;

    // GH #910: every reducer branch below builds its partial in the reducer's
    // own (pre-graphical-function) units. When the reducer's owner is an
    // implicit WITH-LOOKUP variable its compiled value is `gf(reducer)`, so
    // the partial must be fed through the owner's table -- otherwise the
    // score can carry the opposite sign to the polarity
    // `compose_with_lookup_polarity` composes.
    //
    // The owner (and hence its wrap) is resolved LAZILY: reconstructing a
    // variable is an untracked parse+lower, and most arrayed-source edges
    // reaching this function return before any reducer branch fires (the
    // `result_axis_names` dim-containment check below rejects same-dim A2A,
    // broadcast, and mismatched-dim edges outright). One corner still pays for
    // nothing: the T5 arm evaluates `owner_gf_ref()` as a call argument, so a
    // projection-feeder edge whose `iterated_feeder_row_scores` declines (stale
    // slice) forces the reconstruct and then falls through -- possibly to the
    // `result_axis_names` early return. Restructuring the `&&` chain to defer it
    // would be more obscure than the one reconstruct it saves on a rare shape.
    let to_var_cell: std::cell::OnceCell<Option<std::sync::Arc<crate::variable::Variable>>> =
        std::cell::OnceCell::new();
    let to_var_of = || {
        to_var_cell
            .get_or_init(|| lowered_variable_by_name(db, model, project, to))
            .as_deref()
    };
    let owner_wrap_cell: std::cell::OnceCell<crate::ltm_augment::WithLookupWrap> =
        std::cell::OnceCell::new();
    let owner_wrap = || {
        owner_wrap_cell.get_or_init(|| {
            to_var_of()
                .map(crate::ltm_augment::with_lookup_reducer_owner_wrap)
                .unwrap_or(crate::ltm_augment::WithLookupWrap::NoGf)
        })
    };
    let owner_gf_ref = || match owner_wrap() {
        crate::ltm_augment::WithLookupWrap::Wrap(r) => Some(r.as_str()),
        _ => None,
    };

    // T5 (GH #767): an ITERATED-DIM PROJECTION FEEDER edge into a
    // variable-backed reduce -- `frac → growth` for
    // `growth[D1] = SUM(matrix[D1,*] * frac[D1])`. The feeder's dims EQUAL
    // the owner's, so the partial-reduce shape derivation below would
    // decline the edge before the agg branch is reached; route it by its
    // own read slice first (per-row changed-last scores, 1:1
    // rows-to-slots), replacing the pre-T5 Bare changed-last conservative
    // score for this shape. Gated on the SAME `variable_backed_reduce_agg`
    // decision the element graph and the loop builder consult, so the
    // emitted per-`(row, slot)` names are exactly the hops the per-circuit
    // loops reference. A `None` from the row derivation (stale slice
    // invariant) falls through to the pre-T5 paths.
    if let Some(vb_agg) = agg_nodes
        .aggs_in_var(to)
        .find(|a| !a.is_synthetic && a.name == to && a.reads_var(from))
        && vb_agg.source_is_projection_feeder(from)
        && crate::ltm_agg::variable_backed_reduce_agg(agg_nodes, from, to, to_dims).is_some()
        && let Some(feeder_vars) = iterated_feeder_row_scores(
            db,
            project,
            from,
            from_dims,
            vb_agg,
            warnings,
            owner_gf_ref(),
        )
    {
        // `Some(vec![])` can be the GH #780 loud doom: the edge was
        // recorded in `unscoreable_edges` (here `vb_agg.name == to`) and
        // returning it keeps the dispatcher from minting a wrong-shaped
        // stand-in -- same contract as the other loud declines below.
        return Some(feeder_vars);
    }

    // BROADCAST REDUCE (GH #777): a VARIABLE-BACKED agg whose slice has NO
    // `Iterated` axis (Pinned and/or subset-`Reduced` only) but whose owner
    // `to` is ARRAYED -- `share[Region] = SUM(pop[nyc,*])`. The reducer
    // collapses to ONE scalar value that broadcasts over every `to[e]`, so
    // each read row (`pop[nyc,p]`, `pop[nyc,q]`) feeds every target element:
    // emit `{from}[{row}]→{to}[{e}]` for the cartesian product of read rows
    // and the FULL target element set, each scored by the per-row reducer
    // partial with the target reference pinned to `e` (the same builder the
    // aligned partial-reduce arm uses, with `result_element = e` and the
    // co-reduced slice the ALL read rows -- every row contributes to every
    // slot). The read rows are independent of `to`'s dims, so the RELATED-dim
    // spelling (`share[Region]`, `Region` a source dim) and the DISJOINT-dim
    // spelling (`share[D9]`, `D9` not a source dim) are handled identically
    // -- this branch fires BEFORE the partial-reduce `result_axis_names`
    // containment check that would early-return `None` for the disjoint
    // spelling. Gated on the SAME `variable_backed_reduce_agg` decision the
    // element graph's broadcast fan-out (`emit_agg_routed_edges`) and the
    // loop builder consult, so the emitted per-(row, e) names are exactly the
    // hops the per-circuit loops reference. This replaces the pre-fix GH #758
    // loud skip (its `emit_unscoreable_broadcast_reduce_edge_warning` is
    // deleted), which itself replaced the pre-T3 full-cartesian garbage.
    if !to_dims.is_empty()
        && let Some(vb_agg) = agg_nodes
            .aggs_in_var(to)
            .find(|a| !a.is_synthetic && a.name == to && a.reads_var(from))
        && vb_agg.result_dims.is_empty()
        && crate::ltm_agg::variable_backed_reduce_agg(agg_nodes, from, to, to_dims).is_some()
    {
        return emit_broadcast_reduce_link_scores(
            db,
            source_vars,
            from,
            to,
            from_dims,
            to_dims,
            vb_agg,
            model,
            project,
            owner_gf_ref(),
        );
    }

    // Determine whether this edge is a full reduce (scalar target) or a
    // partial reduce (arrayed result over a strict subset of the
    // source's axes). The "result axis" names are the target's dims for
    // a partial reduce (empty for a full reduce); the implied reduced
    // axes are `from_dims` minus the result axes -- we never need the
    // reduced-axis names explicitly because the co-reduced source slice
    // is derived directly from the source element tuples.
    let result_axis_names: Vec<String> = if to_dims.is_empty() {
        vec![]
    } else {
        // Partial reduce requires every target dim to be a source dim
        // and strictly fewer target dims than source dims (so at least
        // one axis collapses). Same-dim A2A, broadcast, and mismatched
        // dims all fall through to `None` (handled by other paths).
        let from_names: Vec<&str> = from_dims.iter().map(|d| d.name()).collect();
        let to_names: Vec<&str> = to_dims.iter().map(|d| d.name()).collect();
        if to_names.len() >= from_names.len() || !to_names.iter().all(|tn| from_names.contains(tn))
        {
            return None;
        }
        to_names.iter().map(|s| s.to_string()).collect()
    };

    // The source is a reducer argument. When `to` IS a variable-backed
    // aggregate reading `from`, classify the node's stored reducer, which
    // spells every bare arrayed source per the enclosing iteration
    // (`AggNode::reducer`), so the body partial below pins a bare feeder per
    // row exactly as it does the iterated spelling; an un-hoisted target has
    // no node and is classified off its own equation.
    let vb_agg = agg_nodes
        .aggs_in_var(to)
        .find(|a| !a.is_synthetic && a.name == to && a.reads_var(from));
    let classified = match vb_agg {
        Some(agg) => crate::ltm_augment::classify_reducer_in_builtin(&agg.reducer, from, true)?,
        None => crate::ltm_augment::classify_reducer(to_var_of()?, from)?,
    };

    if classified.kind == crate::ltm_augment::ReducerKind::Constant {
        // SIZE is constant; link score is always 0. Skip entirely.
        return Some(vec![]);
    }

    // The body-aware partial context (GH #744): without it the linear
    // shortcut would score each row as the bare source element, ignoring
    // any coefficient the reducer body applies to the source
    // (`SUM(pop[*] * (1 - weight[*]))` w.r.t. `weight` has the
    // sign-flipping coefficient `-pop[e]`).
    let (arrayed_dep_dims, model_deps) =
        reducer_body_ctx_parts(db, source_vars, model, project, &classified.body);
    let row_dim_names: Vec<String> = from_dims.iter().map(|d| d.name().to_string()).collect();
    // The live source's accepted slice, when `to` IS a variable-backed agg
    // reading `from`: lets the body partial resolve a mismatched-arity
    // feeder dep's index at the slice's ITERATED axis position -- sound and
    // LOAD-BEARING for a repeated-dim co-source like `matrix[D1,D1]` read as
    // `SUM(matrix[*, D1] * frac[D1])` (slice `[Reduced, Iterated]`,
    // `result_dims = [D1]`: still minted, the GH #767 live shape), where a
    // by-name lookup is ambiguous (see `resolve_mismatched_index_position`).
    // Only the DOUBLY-Iterated case (two Iterated axes over the same dim,
    // result_dims repeated) is declined at agg minting (GH #778/#785,
    // `result_dims_has_repeated_dim`) and so never reaches here. The
    // un-hoisted cartesian family has no agg and keeps `None` (unique
    // by-name resolution with the ambiguity bail).
    let live_read_slice = vb_agg.map(|a| a.source_read_slice(from));
    let body_ctx = crate::ltm_augment::ReducerBodyCtx {
        body: &classified.body,
        live_source: from,
        arrayed_dep_dims: &arrayed_dep_dims,
        model_deps: &model_deps,
        row_dim_names: &row_dim_names,
        dims_ctx: Some(project_dimensions_context(db, project)),
        live_read_slice,
    };

    // Compute the cartesian product of all source dimensions to get
    // per-element subscripts. For a single dimension, this is just the
    // element names. For multi-dimensional sources (e.g., x[Region,Age]),
    // this produces tuples like "nyc,adult", "nyc,child", etc.
    let dim_element_lists: Vec<Vec<String>> = from_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();

    // The T3 read-slice derivation (see the rustdoc). The
    // ARRAYED-owner broadcast slice (scalar `result_dims`, arrayed `to`) is
    // already handled by the broadcast-reduce branch near the top of this
    // function, so the agg reaching here is either an aligned partial reduce
    // (Iterated-armed `read_slice_rows` path) or, on a SCALAR owner, the
    // scalar-result slice admission. A `vb_agg` whose gate decision declines
    // (the trivial full-extent slice) falls through to the cartesian
    // derivation. (The GH #764 non-aligned shapes do not appear here: they
    // mint synthetic aggs, so no variable-backed agg exists for them.)
    // The ARRAYED-owner scalar-result Pinned/subset broadcast slice
    // (`share[Region] = SUM(pop[nyc,*])`) does NOT reach here: it is handled
    // by the broadcast-reduce branch near the top of this function (which
    // returns before the `result_axis_names` derivation). A `vb_agg` the gate
    // declines (the trivial full-extent slice), or one whose `read_slice_rows`
    // declines (a stale arity/remap invariant, or a source whose declared
    // dims repeat a result axis -- the live GH #767 `matrix[D1,D1]` shape),
    // falls through to the conservative cartesian landing below rather than
    // emitting mis-slotted scores (the GH #778/#785 loud skip is strictly
    // safer there than a cartesian whose projection is ambiguous). Mirrors
    // `emit_source_to_agg_link_scores`' fallback.
    if let Some(vb_agg) = agg_nodes
        .aggs_in_var(to)
        .find(|a| !a.is_synthetic && a.name == to && a.reads_var(from))
        && crate::ltm_agg::variable_backed_reduce_agg(agg_nodes, from, to, to_dims).is_some()
        && let Some(rows) = read_slice_rows(
            vb_agg.source_read_slice(from),
            &dim_element_lists,
            project_dimensions_context(db, project),
        )
    {
        let mut cross_vars = Vec::with_capacity(rows.len());
        for ReadSliceRow {
            row,
            slot,
            coreduced,
        } in &rows
        {
            // Equation text uses qualified `dim·element` references
            // (direct LoadPrev, no helper auxes); names keep the
            // bare element form (the user-facing / discovery-parsed
            // identity) -- both exactly as the cartesian branches
            // below.
            let qualified_row = crate::ltm_augment::qualify_element_csv(row, from_dims);
            let qualified_coreduced: Vec<String> = coreduced
                .iter()
                .map(|e| crate::ltm_augment::qualify_element_csv(e, from_dims))
                .collect();
            let (var_name, equation) = if slot.is_empty() {
                // Scalar result slot: the scalar-owner admission
                // (`total = SUM(pop[nyc,*])`) -- the bare `to` name
                // IS the slot.
                (
                    format!(
                        "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}",
                        from, row, to
                    ),
                    crate::ltm_augment::generate_element_to_scalar_equation(
                        from,
                        to,
                        &qualified_row,
                        &qualified_coreduced,
                        &classified.kind,
                        classified.name,
                        classified.is_bare,
                        Some(&body_ctx),
                        owner_gf_ref(),
                    ),
                )
            } else {
                // Aligned partial reduce: the slot names a complete
                // `to` element (gate invariant), in `to`-dim order.
                (
                    format!(
                        "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
                        from, row, to, slot
                    ),
                    crate::ltm_augment::generate_element_to_reduced_equation(
                        from,
                        to,
                        &qualified_row,
                        &crate::ltm_augment::qualify_element_csv(slot, to_dims),
                        &qualified_coreduced,
                        &classified.kind,
                        classified.name,
                        classified.is_bare,
                        Some(&body_ctx),
                        owner_gf_ref(),
                    ),
                )
            };
            cross_vars.push(LtmSyntheticVar {
                name: var_name,
                equation: LtmEquation::scalar(equation),
                dimensions: vec![], // scalar -- one variable per read row
                // bracketed name -> routed direct by `assemble_module`.
                compile_directly: false,
            });
        }
        return Some(cross_vars);
    }

    // GH #778/#785: a DEGENERATE SQUARE-SOURCE reducer (`from`'s dims repeat a
    // dimension that survives as a result axis -- `cube[D1,D1,*] -> x[D1]`)
    // reaches HERE post-decline: no agg is minted for it
    // (`result_dims_has_repeated_dim`), so the agg branch above did not handle
    // it, and it falls into the conservative cartesian partial-reduce branch
    // below. That branch projects each source tuple onto the result axes
    // through a `from_pos` name->position map, which collapses the duplicated
    // dim to ONE position (last-match) -- an ambiguous projection: for the
    // iterated-diagonal spelling (`x[D1] = SUM(cube[D1,D1,*])`) it would
    // additionally emit confident per-`(row, result)` scores for OFF-DIAGONAL
    // source rows the executed A2A simulation never reads, and for the
    // repeated-dim-owner (`x[D1,D1] = ...`) and whole-extent-broadcast
    // (`SUM(cube[*,*,*])`) spellings the per-element attribution is equally
    // undisambiguable even though the simulation reads every row. The element
    // graph routes this same edge as the conservative full cross-product (a
    // sound superset), so closing the score side with the GH #758 loud skip
    // keeps edges and scores in lockstep: no link-score variable, the edge
    // recorded unscoreable so loops through it are dropped, one clear
    // diagnostic instead of plausible-looking wrong numbers.
    //
    // Placed AFTER the agg branch deliberately: a repeated-dim SOURCE whose
    // result is NOT a duplicated dim (`growth[D1] = SUM(matrix[*, D1] * ...)`
    // over `matrix[D1,D1]`, slice `[Reduced, Iterated]`, `result_dims = [D1]`)
    // IS hoisted and correctly scored by the agg branch (GH #767) -- it returns
    // before reaching here, so this skip fires ONLY for the genuinely
    // un-hoisted square shape whose duplicated dim survives as a result axis.
    if !result_axis_names.is_empty() {
        let from_names: Vec<&str> = from_dims.iter().map(|d| d.name()).collect();
        let result_axis_is_duplicated = result_axis_names
            .iter()
            .any(|n| from_names.iter().filter(|fn_| **fn_ == n.as_str()).count() > 1);
        if result_axis_is_duplicated {
            if warnings
                .unscoreable_edges
                .insert((from.to_string(), to.to_string()))
            {
                emit_unscoreable_duplicated_dim_source_warning(warnings, from, to);
            }
            return Some(vec![]);
        }
    }

    // GH #791: the I1-DECLINED STRICT-SLICE family. We are at the legacy
    // cartesian derivation because no usable variable-backed agg was minted for
    // this edge (the agg branch above did not fire). The cartesian projection
    // ranges over the FULL `from` extent by declared dimension positions, which
    // is sound ONLY when the reducer reads the full extent of `from`. When
    // `to`'s reducer reads a STRICT slice of `from` -- a `Pinned` element or a
    // subset-`Reduced` axis, as in the multi-source mismatched-co-source shape
    // `share[Region] = SUM(pop[nyc,*] * w[*])` (`pop`'s slice
    // `[Pinned(nyc), Reduced]` declines the I1 acceptance, so no agg is minted)
    // -- the projection invents scores for `from`'s UNREAD rows
    // (`pop[boston,*]`) and mis-divides the read rows. Closed with the GH
    // #758/#780 loud skip: no link-score variable, the edge recorded so loops
    // through it drop. The verdict re-derives `from`'s read slice via the SAME
    // per-axis classifier the hoisting path uses for Scalar/A2A owners (so the
    // two agree axis-for-axis there). The shared helper ALSO declines the
    // GH #792 per-element-owner family, which can only reach this cartesian
    // arm through an EXCEPT default expression (`classify_reducer` needs a
    // single expression); declining it here keeps that spelling consistent
    // with the per-shape fallthrough below. A NOT-DESCRIBABLE read (the
    // dynamic-index `SUM(pop[idx,*])` carve-out and declined mappings) keeps
    // the conservative cartesian -- its documented intended behavior -- as
    // does a genuine full-extent read on a Scalar/A2A owner (the aligned
    // `SUM(matrix[D1,*])` diagonal a feeder decline can strand here).
    if decline_unhoisted_reducer_edge(db, model, project, from, to, warnings) {
        return Some(vec![]);
    }

    // GH #910 backstop, deliberately placed AFTER the GH #791/#792 decline: a
    // with-lookup owner carrying PER-ELEMENT tables has no single expressible
    // `LOOKUP` argument for the row-scoped cartesian partials below, so the edge
    // must be declined rather than scored unwrapped (whose sign can contradict
    // the composed polarity). But per-element tables imply a per-element-EQUATION
    // (`Ast::Arrayed`) owner, which is exactly the GH #792 un-hoistable-reducer
    // family, and THAT is the cause a modeler could act on -- removing the gf
    // would not make the edge scoreable. `decline_unhoisted_reducer_edge` gets
    // the first word so the diagnostic names that cause. See
    // [`decline_with_lookup_reducer_edge`] for why this arm has no known live
    // input today.
    if matches!(
        owner_wrap(),
        crate::ltm_augment::WithLookupWrap::PerElementUndecidable
    ) {
        decline_with_lookup_reducer_edge(warnings, from, to);
        return Some(vec![]);
    }

    let source_elements = cartesian_subscripts(&dim_element_lists);

    if result_axis_names.is_empty() {
        // Full reduce: one scalar link score per source element.
        // Equation text uses the qualified `dim·element` form so its
        // PREVIOUS(source[elem]) references compile to direct LoadPrevs
        // instead of synthesizing one helper aux per occurrence; the
        // variable NAME keeps the bare element form (it is the
        // user-facing / discovery-parsed identity).
        let qualified_elements: Vec<String> = source_elements
            .iter()
            .map(|e| crate::ltm_augment::qualify_element_csv(e, from_dims))
            .collect();
        let mut cross_vars = Vec::with_capacity(source_elements.len());
        for (element, qualified_element) in source_elements.iter().zip(&qualified_elements) {
            let var_name = format!(
                "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}",
                from, element, to
            );
            let equation = crate::ltm_augment::generate_element_to_scalar_equation(
                from,
                to,
                qualified_element,
                &qualified_elements,
                &classified.kind,
                classified.name,
                classified.is_bare,
                Some(&body_ctx),
                owner_gf_ref(),
            );
            cross_vars.push(LtmSyntheticVar {
                name: var_name,
                equation: LtmEquation::scalar(equation),
                dimensions: vec![], // scalar -- one variable per element
                // bracketed name -> routed direct by `assemble_module`'s
                // element-subscript check; the flag is irrelevant here.
                compile_directly: false,
            });
        }
        return Some(cross_vars);
    }

    // Partial reduce: project each source element tuple onto the
    // surviving axes (in target-dim order) to get the result element,
    // then group source elements by result element so each group is the
    // `matrix[d1,*]` slice the reducer combines for that row. The MEAN
    // divisor and the nonlinear expansion both operate over that slice
    // only (other rows are irrelevant to `agg[d1]`).
    let from_pos: HashMap<&str, usize> = from_dims
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name(), i))
        .collect();
    // For each surviving target dim, the index into a split source
    // element tuple where that dim's element name lives. Built from the
    // membership check above, so every name resolves.
    let result_positions: Vec<usize> = result_axis_names
        .iter()
        .map(|n| from_pos[n.as_str()])
        .collect();
    let project_to_result = |source_elem: &str| -> String {
        let parts: Vec<&str> = source_elem.split(',').collect();
        result_positions
            .iter()
            .map(|&p| parts[p])
            .collect::<Vec<_>>()
            .join(",")
    };

    // result_element -> the source element tuples that share it, in
    // row-major source order (deterministic).
    let mut slices: HashMap<String, Vec<String>> = HashMap::new();
    for se in &source_elements {
        slices
            .entry(project_to_result(se))
            .or_default()
            .push(se.clone());
    }

    let mut cross_vars = Vec::with_capacity(source_elements.len());
    for source_elem in &source_elements {
        let result_elem = project_to_result(source_elem);
        let coreduced = &slices[&result_elem];
        let var_name = format!(
            "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
            from, source_elem, to, result_elem
        );
        // Equation text uses qualified `dim·element` references (direct
        // LoadPrev, no helper auxes); the name keeps the bare form.
        let qualified_coreduced: Vec<String> = coreduced
            .iter()
            .map(|e| crate::ltm_augment::qualify_element_csv(e, from_dims))
            .collect();
        let equation = crate::ltm_augment::generate_element_to_reduced_equation(
            from,
            to,
            &crate::ltm_augment::qualify_element_csv(source_elem, from_dims),
            &crate::ltm_augment::qualify_element_csv(&result_elem, to_dims),
            &qualified_coreduced,
            &classified.kind,
            classified.name,
            classified.is_bare,
            Some(&body_ctx),
            owner_gf_ref(),
        );
        cross_vars.push(LtmSyntheticVar {
            name: var_name,
            equation: LtmEquation::scalar(equation),
            dimensions: vec![], // scalar -- one variable per (reduced-elem, result-elem)
            // bracketed name -> routed direct by `assemble_module`.
            compile_directly: false,
        });
    }
    Some(cross_vars)
}

/// Per-target-element link scores for a MODULE source feeding an ARRAYED
/// reader -- the module twin of [`try_scalar_to_arrayed_link_scores`], and the
/// fix for GH #716.
///
/// A module is a scalar node in the causal graph, so a `module → arrayed` edge
/// looks like the scalar→arrayed shape and ought to take the same
/// per-target-element emission. It could not: every `try_*` emitter starts at
/// `source_vars.get(from)?`, and an IMPLICIT instance
/// (`$⁚growth⁚0⁚smth1⁚north`, minted by per-element expansion) is not a
/// `SourceVariable` at all. So the edge fell through to
/// `emit_per_shape_link_scores` → `module_link_score_equation`, which builds one
/// partial for the whole arrayed target and `scalarize`s it to the FIRST
/// element's arm. Two things went wrong at once:
///
/// * every instance but the first got the wrong element's partial -- the south
///   instance's score held the NORTH instance live and froze its own at
///   `PREVIOUS`, so the numerator was entirely lagged and referenced the wrong
///   module. That is a wrong answer, not merely a missing one;
/// * the arm kept its arrayed dependencies as bare whole-array references,
///   which lower to a whole-array `PREVIOUS` that codegen rejects -- so the
///   fragment failed, the score read a constant 0, and the wrong answer was
///   masked by the failure.
///
/// Which elements to emit for comes from the reference-site IR rather than from
/// the instance's name. A per-element expansion mints one instance per element
/// and each is read by exactly one slot, so the sites carry one
/// `target_element`; a genuinely scalar module output read from an
/// `Ast::ApplyToAll` body is read identically by every slot and its sites carry
/// none. Deriving it from the sites covers both without asking what kind of
/// module this is, and keeps the emission in lockstep with the element graph,
/// which reads the same field.
///
/// The score's NAME is keyed on the module (the causal node), while the
/// equation holds the `module·port` composite live (the readable scalar) --
/// matching what `module_link_score_equation` already did, minus the
/// scalarization. Element on the `to` side, per
/// [`try_scalar_to_arrayed_link_scores`]'s convention, because the discovery
/// parser needs it there.
///
/// `None` means "not this shape, carry on"; `Some(vec![])` is the GH #780 loud
/// decline (warning accumulated, edge recorded, caller must NOT fall through).
#[allow(clippy::too_many_arguments)]
/// The declared-dims table for the GH #995 array-freeze materializer: every
/// dep of one target slot that is a dimensioned MODEL variable, keyed by
/// canonical name. Deliberately unfiltered (unlike `pinnable_arrayed_deps`,
/// whose projection test would drop exactly the deps a slice freeze needs to
/// name axes for); a dep with no entry -- an implicit or synthetic name --
/// simply cannot materialize and keeps its loud decline.
fn freeze_dep_dims(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    deps: &IdentSet<Ident<Canonical>>,
) -> HashMap<String, Vec<simlin_base::dimensions::Dimension>> {
    deps.iter()
        .filter_map(|dep| {
            let dims = endpoint_dimensions(db, model, project, dep.as_str())?;
            (!dims.is_empty()).then(|| (dep.as_str().to_string(), dims))
        })
        .collect()
}

pub(super) fn try_implicit_scalar_to_arrayed_link_scores(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    warnings: &mut LtmWarnings,
) -> Option<Vec<LtmSyntheticVar>> {
    // Target must be an arrayed, non-module variable.
    let to_dims = endpoint_dimensions(db, model, project, to)?;
    if to_dims.is_empty() {
        return None;
    }

    // What this edge holds LIVE in the partial, and the guard that decides
    // whether this emitter owns the edge at all.
    //
    // A MODULE is read through a `module·port` composite (the bare module name
    // is a multi-slot block, not a readable scalar); a synthesized helper AUX is
    // read by its own name. Both are minted per element by the same expansion
    // and both are absent from `source_vars`, which is exactly why the sibling
    // emitters -- all of which open with `source_vars.get(from)?` -- cannot
    // reach either.
    let module_output =
        || crate::db::module_output_ref_in_document_order(db, model, project, from, to);
    // Whether the source is a MODULE decides more than the default live
    // reference: a module is read through a `module·port` composite and an
    // `Ast::Arrayed` target may read a DIFFERENT port in each slot, so the live
    // reference has to be resolved per element (below). A helper aux has one
    // name and no such choice.
    let mut source_is_module = true;
    let output_ref: String = match source_vars.get(from) {
        // An explicit `Variable::Module`.
        Some(sv) if sv.kind(db) == SourceVariableKind::Module => module_output()?,
        // An ordinary source variable: the scalar/cross-dimensional emitters own
        // it, and reaching here would double-emit.
        Some(_) => return None,
        None => {
            if crate::db::model_causal_edges(db, model, project)
                .dynamic_modules
                .contains_key(from)
            {
                module_output()?
            } else {
                let meta = crate::db::model_implicit_var_info(db, model, project).get(from)?;
                // A structural (apply-to-all) capture helper is a genuine array,
                // not an element-bound scalar: it is read per element and
                // the per-element pin belongs on the reference, not here. Pinned
                // by `an_arrayed_capture_helper_is_not_treated_as_element_bound`.
                if !meta.dimensions.is_empty() {
                    return None;
                }
                source_is_module = false;
                from.to_string()
            }
        }
    };

    // A re-visit of an already-doomed edge: the per-element generator would
    // re-doom deterministically and duplicate the warning.
    if warnings
        .unscoreable_edges
        .contains(&(from.to_string(), to.to_string()))
    {
        return Some(vec![]);
    }

    let to_var = lowered_variable_by_name(db, model, project, to)?;
    let ast = to_var.ast()?;
    use simlin_base::ast::Ast;
    let target_ast_dims: &[simlin_base::dimensions::Dimension] = match ast {
        Ast::Scalar(_) => &[],
        Ast::ApplyToAll(dims, _) | Ast::Arrayed(dims, _, _, _) => dims,
    };

    let dim_element_lists: Vec<Vec<String>> = to_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    // Which target elements read this source -- see the doc above.
    //
    // `all` rather than `any`: a MIXED sites list (some slots naming an element,
    // some not) means at least one reference is not element-attributable, and
    // narrowing to only the attributable ones would silently drop the rest. The
    // full element set is the conservative answer there. The cartesian product
    // is computed only on that branch, since the narrowing case is the common
    // one and it is proportional to the target's element count.
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let sites = ir.sites.get(&(from.to_string(), to.to_string()));
    let elements: Vec<String> = match sites {
        Some(sites) if !sites.is_empty() && sites.iter().all(|s| s.target_element.is_some()) => {
            let mut v: Vec<String> = sites
                .iter()
                .filter_map(|s| s.target_element.clone())
                .collect();
            v.sort();
            v.dedup();
            v
        }
        _ => cartesian_subscripts(&dim_element_lists),
    };

    let dim_ctx = project_dimensions_context(db, project);
    let slot_refs = crate::ltm_augment::WithLookupSlotRefs::new(&to_var, target_ast_dims);
    let to_occurrences: &[crate::db::ltm_ir::OccurrenceSite] =
        ir.occurrences.get(to).map(Vec::as_slice).unwrap_or(&[]);
    let slot_map = ArrayedSlotMap::new(ast);
    let slot_occurrences = crate::ltm_augment::SlotOccurrences::new(to_occurrences);

    let mut vars = Vec::with_capacity(elements.len());
    for element in &elements {
        let name = format!(
            "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}[{}]",
            from, to, element
        );
        // This element's own equation and dependency set -- the same split
        // `try_scalar_to_arrayed_link_scores` makes, for the same reason: an
        // `ApplyToAll` target shares one body across slots while an `Arrayed`
        // one has a distinct body per slot. After per-element expansion a
        // module-bearing `ApplyToAll` has BECOME `Arrayed`, so this is the arm
        // that runs for an implicit instance.
        let canonical_elem = simlin_base::common::CanonicalElementName::from_raw(element);
        let (elem_eqn, elem_deps, elem_tables) = match ast {
            Ast::ApplyToAll(_, expr) => {
                let class = crate::variable::classify_dependencies(ast, target_ast_dims, None);
                (
                    Some(simlin_base::ast::expr2_to_expr0(expr)),
                    class.names(),
                    class.referenced_tables,
                )
            }
            Ast::Arrayed(_, per_elem, default_expr, _) => {
                match per_elem.get(&canonical_elem).or(default_expr.as_ref()) {
                    Some(expr) => {
                        let class = crate::variable::classify_dependencies(
                            &Ast::Scalar(expr.clone()),
                            target_ast_dims,
                            None,
                        );
                        (
                            Some(simlin_base::ast::expr2_to_expr0(expr)),
                            class.names(),
                            class.referenced_tables,
                        )
                    }
                    // A hole at this element: no sensitivity, score 0.
                    None => (None, IdentSet::default(), Default::default()),
                }
            }
            Ast::Scalar(_) => unreachable!("target is arrayed"),
        };
        let pinnable =
            pinnable_arrayed_deps(db, model, project, &elem_deps, &elem_tables, |_| true);

        let equation = if let Some(elem_eqn) = elem_eqn.as_ref() {
            let slot = slot_map.slot_for(element);
            let gf_table_ref = slot_refs.for_element(&canonical_elem);
            let occ = slot_occurrences.for_slot(slot);
            let deps_to_sub = crate::ltm_augment::dep_element_pins(
                &pinnable,
                &to_dims,
                &target_element_parts(&to_dims, element),
                dim_ctx,
            );
            // THIS slot's port, not the edge's first one. An `Ast::Arrayed`
            // target may read a different output of the same instance in each
            // slot (`x[a] = m·pos`, `x[b] = m·neg`), and
            // `module_output_ref_in_document_order` answers a per-EDGE question.
            // Reusing its answer for every element builds `x[b]`'s partial with
            // `m·pos` live: the port that slot actually reads is then FROZEN in
            // the numerator while the guard and the sign come from a port the
            // element never reads -- a plausible-looking wrong number rather
            // than a missing one. Falls back to the edge-wide reference when the
            // slot records no module-output occurrence, which is the shape a
            // non-module source and an `ApplyToAll` target both take.
            let live_ref: &str = if source_is_module {
                to_occurrences
                    .iter()
                    .filter(|o| o.site_id.0.first() == Some(&slot))
                    .find_map(|o| match &o.reference {
                        crate::db::ltm_ir::OccurrenceRef::ModuleOutput {
                            module,
                            composite,
                            ..
                        } if module == from => Some(composite.as_str()),
                        _ => None,
                    })
                    .unwrap_or(output_ref.as_str())
            } else {
                output_ref.as_str()
            };
            let dep_dims = freeze_dep_dims(db, model, project, &elem_deps);
            let mut raw_freeze_helpers = Vec::new();
            let eqn_result = crate::ltm_augment::generate_scalar_to_element_equation(
                // The LIVE source is the readable `module·port` scalar, not the
                // module node the score is named for.
                live_ref,
                to,
                &crate::ltm_augment::qualify_element_csv(element, &to_dims),
                elem_eqn,
                &HashMap::new(),
                &elem_deps,
                &deps_to_sub,
                None,
                &[],
                Some(dim_ctx),
                gf_table_ref.as_deref(),
                &occ,
                Some(&dep_dims),
                &mut raw_freeze_helpers,
            );
            vars.extend(
                raw_freeze_helpers
                    .into_iter()
                    .map(super::compile::freeze_helper_var),
            );
            match eqn_result {
                Ok(eqn) => eqn,
                Err(err) => {
                    emit_ltm_partial_equation_warning(warnings, &name, &err);
                    warnings
                        .unscoreable_edges
                        .insert((from.to_string(), to.to_string()));
                    return Some(vec![]);
                }
            }
        } else {
            "0".to_string()
        };

        // Same completeness guard the sibling emitter applies: a surviving
        // dimension-name index cannot lower in a scalar fragment, and would
        // otherwise produce a score that compiles while a capture helper
        // beneath it reads constant 0. The arm is parsed once; the guard reads
        // the tree the fragment compiles.
        let arm = LtmArm::new(equation);
        if let Some(offender) = arm
            .expr
            .as_deref()
            .and_then(|expr| crate::ltm_augment::unresolvable_dimension_index(expr, dim_ctx))
        {
            let err =
                crate::ltm_augment::PartialEquationError::unprojectable_dep(&offender, element);
            emit_ltm_partial_equation_warning(warnings, &name, &err);
            warnings
                .unscoreable_edges
                .insert((from.to_string(), to.to_string()));
            return Some(vec![]);
        }

        vars.push(LtmSyntheticVar {
            name,
            equation: LtmEquation::Scalar(arm),
            dimensions: vec![],
            compile_directly: false,
        });
    }
    Some(vars)
}

/// Emit the per-(read-row, full-target-element) link scores for an
/// ARRAYED-owner scalar-result BROADCAST reduce (GH #777):
/// `share[Region] = SUM(pop[nyc,*])`. The reducer reads a Pinned/subset
/// slice (`pop[nyc,*]`) with NO `Iterated` axis, collapsing it to ONE scalar
/// value that broadcasts over every `share[e]`. Every target slot reads the
/// SAME slice, so for each read row (`pop[nyc,p]`, `pop[nyc,q]`) and each
/// FULL target element `e` we emit the scalar variable
/// `$⁚ltm⁚link_score⁚{from}[{row}]→{to}[{e}]` -- the EXISTING per-(row, slot)
/// grammar `loop_link_score_ref` and discovery's `parse_link_offsets`
/// already resolve.
///
/// The equation is the per-row reducer partial with the target reference
/// pinned to `e`: [`crate::ltm_augment::generate_element_to_reduced_equation`]
/// with `result_element = e` and the co-reduced slice the FULL set of read
/// rows (every read row contributes to every target slot, so the divisor /
/// nonlinear expansion is over the whole slice). For an A2A target the body
/// is identical per slot; only the target reference (`share[e]`) and the
/// per-row source reference differ -- the same builder the aligned
/// partial-reduce arm uses, just with `e` ranging over `to`'s entire element
/// set rather than the source's projection.
///
/// The read rows are independent of `to`'s dims, so the RELATED-dim spelling
/// (`share[Region]`, `Region` a source dim) and the DISJOINT-dim spelling
/// (`share[D9]`, `D9` not a source dim) emit identically. SIZE (constant
/// reducer) skips with `Some(vec![])`. A `read_slice_rows` decline returns
/// `None` (the `?`), propagating out of `try_cross_dimensional_link_scores`'
/// broadcast branch so the dispatcher's later landings apply -- defense only:
/// the decline is unreachable for a slice the gate admits here (a
/// Pinned/Reduced-only slice has no `Iterated` remap to fail, and arity is
/// invariant I2), so the broadcast edges and scores cannot actually diverge.
#[allow(clippy::too_many_arguments)] // threads salsa keys + emission context
fn emit_broadcast_reduce_link_scores(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    from: &str,
    to: &str,
    from_dims: &[simlin_base::dimensions::Dimension],
    to_dims: &[simlin_base::dimensions::Dimension],
    vb_agg: &crate::ltm_agg::AggNode,
    model: SourceModel,
    project: SourceProject,
    // The implicit WITH-LOOKUP wrap for the reducer's owner (GH #910),
    // resolved by the caller.
    owner_gf_ref: Option<&str>,
) -> Option<Vec<LtmSyntheticVar>> {
    // The node's stored reducer, every bare arrayed source spelled
    // (`AggNode::reducer`), is the reducer the owner's equation IS.
    let classified = crate::ltm_augment::classify_reducer_in_builtin(&vb_agg.reducer, from, true)?;
    if classified.kind == crate::ltm_augment::ReducerKind::Constant {
        // SIZE is constant; link score is always 0. Skip entirely.
        return Some(vec![]);
    }

    // The body-aware partial context (GH #744): the reducer body may apply a
    // coefficient to the source (`SUM(pop[nyc,*] * w[nyc,*])`), which the
    // changed-first partial must account for. Mirrors
    // `try_cross_dimensional_link_scores`' setup.
    let (arrayed_dep_dims, model_deps) =
        reducer_body_ctx_parts(db, source_vars, model, project, &classified.body);
    let row_dim_names: Vec<String> = from_dims.iter().map(|d| d.name().to_string()).collect();
    let body_ctx = crate::ltm_augment::ReducerBodyCtx {
        body: &classified.body,
        live_source: from,
        arrayed_dep_dims: &arrayed_dep_dims,
        model_deps: &model_deps,
        row_dim_names: &row_dim_names,
        dims_ctx: Some(project_dimensions_context(db, project)),
        live_read_slice: Some(vb_agg.source_read_slice(from)),
    };

    // The read rows the slice covers (`pop[nyc,p]`, `pop[nyc,q]`). With no
    // `Iterated` axis every row's `slot` is empty; the co-reduced set is the
    // whole row list. Derive them from the SAME `read_slice_rows` the element
    // graph uses, so the per-(row, e) names match the broadcast edges exactly.
    let dim_element_lists: Vec<Vec<String>> = from_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let rows = read_slice_rows(
        vb_agg.source_read_slice(from),
        &dim_element_lists,
        project_dimensions_context(db, project),
    )?;
    // Every read row contributes to every target slot -- the co-reduced slice
    // is the full row list (qualified once).
    let all_rows: Vec<String> = rows.iter().map(|r| r.row.clone()).collect();
    let qualified_all_rows: Vec<String> = all_rows
        .iter()
        .map(|r| crate::ltm_augment::qualify_element_csv(r, from_dims))
        .collect();

    let to_dim_element_lists: Vec<Vec<String>> = to_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let target_elements = cartesian_subscripts(&to_dim_element_lists);

    let mut cross_vars = Vec::with_capacity(rows.len() * target_elements.len());
    for ReadSliceRow { row, .. } in &rows {
        let qualified_row = crate::ltm_augment::qualify_element_csv(row, from_dims);
        for element in &target_elements {
            let var_name = format!(
                "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
                from, row, to, element
            );
            let equation = crate::ltm_augment::generate_element_to_reduced_equation(
                from,
                to,
                &qualified_row,
                &crate::ltm_augment::qualify_element_csv(element, to_dims),
                &qualified_all_rows,
                &classified.kind,
                classified.name,
                classified.is_bare,
                Some(&body_ctx),
                owner_gf_ref,
            );
            cross_vars.push(LtmSyntheticVar {
                name: var_name,
                equation: LtmEquation::scalar(equation),
                dimensions: vec![], // scalar -- one variable per (read-row, target-element)
                // bracketed name -> routed direct by `assemble_module`.
                compile_directly: false,
            });
        }
    }
    Some(cross_vars)
}

/// Generate per-target-element link score variables for a
/// scalar-source -> arrayed-target edge, or return `None` if the edge
/// is not of that shape.
///
/// The mirror of [`try_cross_dimensional_link_scores`]: where that one
/// fires for (arrayed source, scalar target) reducers and emits one
/// scalar `LtmSyntheticVar` per *source* element named
/// `$⁚ltm⁚link_score⁚{from}[{elem}]→{to}`, this one fires for (scalar
/// source, arrayed target) edges and emits one scalar `LtmSyntheticVar`
/// per *target* element named `$⁚ltm⁚link_score⁚{from}→{to}[{elem}]`,
/// `dimensions: vec![]`.
///
/// Why not a single Bare-A2A var with `dimensions = [target_dims]`:
/// that form is undiscoverable. `parse_link_offsets`'s
/// `expand_a2a_link_offsets` subscripts *both* `from` and `to` over
/// `target_dims`, inventing a `from[elem]` node -- but `from` is scalar,
/// so the invented node doesn't match the unsubscripted `from` node
/// that other edges (e.g. an arrayed->scalar reducer feeding `from`)
/// produce, and a loop through `from` is unreachable in the search
/// graph. The per-target-element scalar name parses via the `[`-in-`to`
/// single-passthrough branch to the edge `(from, to[elem])` with no
/// parser change, and `generate_loop_score_equation` references the
/// per-element scalar variable directly.
///
/// The per-element equation is the partial of `to[elem]`'s equation
/// w.r.t. `from` live (everything else PREVIOUS), wrapped in the
/// standard link-score guard form with the target reference pinned to
/// `elem`. For an `Equation::ApplyToAll` target the body is the same
/// for every element (with the element pinned on the `to` side and on
/// the target's arrayed deps); for an `Equation::Arrayed` target it is
/// that element's own slot expression (which already carries explicit
/// subscripts). See [`crate::ltm_augment::generate_scalar_to_element_equation`].
///
/// Returns `None` for scalar-to-scalar, A2A (same-dimension),
/// arrayed-to-scalar, module-involved, and any edge where the target
/// has no usable AST (so per-element equations can't be derived) -- in
/// those cases the caller falls back to its existing emission path.
/// Returns `Some(vec![])` (GH #780) when a per-element partial dooms with a
/// `PartialEquationError`: the warning is accumulated and the edge recorded
/// in `unscoreable_edges` so dependent loop scores drop, and the caller must
/// NOT fall back to `emit_per_shape_link_scores`.
///
/// **Scalar-feeder-of-a-variable-backed-reduce (GH #790)**: when `to` IS a
/// variable-backed reduce reading `from` as a SCALAR FEEDER
/// (`growth[D1] = SUM(matrix[D1,*] * scale)`), the per-target-element
/// derivation below would emit `scale → growth[a]` / `[b]` partials that
/// reference the lagged wildcard slice (`SUM(PREVIOUS(matrix[d1·a,*]) *
/// scale)`, a GH #541-class uncompilable fragment) and degrade every loop
/// through the feeder to a warned constant-0 stub. Such an edge is routed
/// FIRST to the SAME changed-last scalar-feeder convention the synthetic-agg
/// arm uses for the SUBEXPRESSION spelling -- ONE Bare A2A score
/// `$⁚ltm⁚link_score⁚scale→growth` over the agg's `result_dims` (or over the
/// OWNER's dims for the GH #777 broadcast slice, whose `result_dims` are
/// empty -- `share[D9] = SUM(matrix[a,*] * scale)` -- since the single
/// scalar reducer value feeds every `to[e]` identically),
/// [`crate::ltm_augment::generate_scalar_feeder_to_agg_equation`] -- so the
/// two spellings of the same dataflow score identically. Gated on the shared
/// [`crate::ltm_agg::scalar_feeder_of_variable_backed_agg`] decision, so the
/// emitted name is exactly the hop the per-slot loops reference.
#[allow(clippy::too_many_arguments)] // threads salsa keys + agg nodes + emission context
pub(super) fn try_scalar_to_arrayed_link_scores(
    db: &dyn Db,
    agg_nodes: &crate::ltm_agg::AggNodesResult,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    dm_dims: &[simlin_base::datamodel::Dimension],
    warnings: &mut LtmWarnings,
) -> Option<Vec<LtmSyntheticVar>> {
    // Source must be an EXPLICIT scalar variable. A synthesized helper can be
    // scalar storage too, but an element-bound one (a per-element capture or
    // hoisted argument of an apply-to-all body) has an edge into ONE target
    // element, where a genuine scalar source feeds every element -- which is
    // what this emitter scores. `try_implicit_scalar_to_arrayed_link_scores`
    // owns the helper edge: one shape answer is not one emitter.
    if model_variable_by_name(db, model, from.to_string()).is_none()
        || !endpoint_dimensions(db, model, project, from)?.is_empty()
    {
        return None;
    }

    // Target must be an arrayed, non-module variable.
    let to_dims = endpoint_dimensions(db, model, project, to)?;
    if to_dims.is_empty() {
        return None;
    }

    // GH #790: a scalar feeder of a variable-backed whole-RHS reduce. The
    // per-target-element machinery below cannot express this shape (its
    // partial freezes the reducer's wildcard slice as a lagged whole-array
    // read that fails fragment compile). Route it to the changed-last
    // scalar-feeder convention -- ONE Bare A2A score dimensioned over the
    // agg's `result_dims` -- identical to the synthetic-agg arm's handling of
    // the subexpression spelling.
    if let Some(agg) =
        crate::ltm_agg::scalar_feeder_of_variable_backed_agg(agg_nodes, from, to, &to_dims)
    {
        let name = format!(
            "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}",
            from, agg.name
        );
        // GH #910: the changed-last numerator subtracts a FULL re-evaluation
        // of the reducer (pre-gf units) from the owner's compiled value, so a
        // with-lookup owner must feed that evaluation through its table. The
        // per-element-table decline below has no live input here (the
        // `scalar_feeder_of_variable_backed_agg` gate implies a Scalar/A2A
        // owner, which carries at most one table); see the fn doc.
        let owner_wrap = lowered_variable_by_name(db, model, project, to)
            .as_ref()
            .map(|v| crate::ltm_augment::with_lookup_reducer_owner_wrap(v));
        if let Some(crate::ltm_augment::WithLookupWrap::PerElementUndecidable) = owner_wrap {
            decline_with_lookup_reducer_edge(warnings, from, to);
            return Some(vec![]);
        }
        let owner_gf_ref: Option<&str> = match &owner_wrap {
            Some(crate::ltm_augment::WithLookupWrap::Wrap(r)) => Some(r.as_str()),
            _ => None,
        };
        let text = crate::ltm_augment::generate_scalar_feeder_to_agg_equation(
            from,
            &agg.name,
            &agg.reducer_expr0(),
            owner_gf_ref,
        );
        // The score is ALWAYS arrayed here (`to_dims` is non-empty in
        // this function). Two sub-shapes:
        //  - ALIGNED reduce (`result_dims` == the owner's dims): the
        //    score is A2A over `result_dims`.
        //  - BROADCAST reduce (GH #777: `result_dims` empty, owner
        //    arrayed -- `share[D9] = SUM(matrix[a,*] * scale)`): the
        //    single scalar reducer value feeds every `to[e]`
        //    identically, so the score is A2A over the OWNER's dims.
        //    Emitting `Equation::Scalar` here would reference the
        //    bare multi-slot owner in a scalar fragment -- an
        //    assembly failure whose loops stub to warned constant 0
        //    (the exact GH #790 defect, one shape over).
        // The changed-last text is ApplyToAll-compatible in both:
        // the bare owner reference element-resolves inside its own
        // A2A context, and the frozen reducer body is either
        // iterated over `result_dims` (aligned) or scalar-valued
        // (broadcast -- a Pinned/subset slice broadcasts cleanly).
        let equation_dims: Vec<String> = if agg.result_dims.is_empty() {
            // Map the owner's canonical dim names back to their
            // datamodel casing for correct equation parsing (the
            // same mapping `link_score_dimensions` applies).
            datamodel_dim_names(&to_dims, dm_dims)
        } else {
            agg.result_dims.clone()
        };
        return Some(vec![LtmSyntheticVar {
            name,
            equation: LtmEquation::apply_to_all(equation_dims.clone(), text),
            dimensions: equation_dims,
            // The non-empty `dimensions` route this through the A2A
            // arm of `compile_ltm_synthetic_fragment`, which compiles
            // `equation` verbatim -- but set the direct flag anyway:
            // the (from, to)-keyed salsa path would re-derive a
            // DIFFERENT (changed-first, Bare-shaped) equation than
            // this var carries, so falling into it under any future
            // dims-handling change would be a silent divergence.
            compile_directly: true,
        }]);
    }

    // A re-visit of an already-recorded doomed edge (the pinned pass dedups
    // only edges that EMITTED a var, so a doomed edge is re-visited): the
    // per-element generator would re-doom deterministically and duplicate
    // the warning (it fires inside `build_var`, before the recording).
    // Early-return the loud-decline shape instead -- the #758
    // warn-once-per-edge convention.
    if warnings
        .unscoreable_edges
        .contains(&(from.to_string(), to.to_string()))
    {
        return Some(vec![]);
    }

    let to_var = lowered_variable_by_name(db, model, project, to)?;
    // Without a lowered AST we can't derive per-element equations.
    // Decline and let the caller's existing path handle the (degenerate)
    // failed-to-lower target.
    let ast = to_var.ast()?;

    // The per-element equation text and dependency-set source differ
    // by AST variant:
    //   - ApplyToAll: one shared body; deps from the whole AST.
    //   - Arrayed:    per-element slot text (or the default slot);
    //                 deps from that slot's expression.
    // In both cases dependency classification is given the target's
    // AST dimensions so explicit element-name subscripts (e.g. `[NYC]`)
    // are recognized as dimension references, not variables.
    use simlin_base::ast::Ast;
    let target_ast_dims: &[simlin_base::dimensions::Dimension] = match ast {
        Ast::Scalar(_) => &[],
        Ast::ApplyToAll(dims, _) | Ast::Arrayed(dims, _, _, _) => dims,
    };

    // Which target deps must be pinned to the element in the per-element
    // scalar equation: the arrayed deps, each over its OWN declared dimensions.
    // (Scalar deps stay bare; the target self-reference is pinned implicitly
    // via the subscripted `to[elem]` in the guard form built by
    // `generate_scalar_to_element_equation`.)
    // `tables` is threaded alongside `deps` because a LOOKUP table holder is
    // absent from the dep set by construction but still needs its index pinned
    // -- see `pinnable_arrayed_deps`.
    let pinnable_deps =
        |deps: &IdentSet<Ident<Canonical>>,
         tables: &std::collections::BTreeSet<Ident<Canonical>>| {
            pinnable_arrayed_deps(db, model, project, deps, tables, |_| true)
        };

    let dim_element_lists: Vec<Vec<String>> = to_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let dim_ctx = project_dimensions_context(db, project);
    let elements = cartesian_subscripts(&dim_element_lists);
    // GH #910: resolved once for the whole target -- see `WithLookupSlotRefs`.
    let slot_refs = crate::ltm_augment::WithLookupSlotRefs::new(&to_var, target_ast_dims);

    // The target's per-occurrence access-shape IR the ceteris-paribus wrap
    // consumes (the single classifier family). `from` is a scalar model
    // `Variable` that can appear bare inside a reducer of `to`'s equation, so
    // the wrap's GH #517 reducer-freeze arm must see the real stream to recurse
    // (matching the shaped per-shape path) instead of freezing the reducer whole
    // -- an empty stream silently zeroed such a score.
    let ref_sites = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let to_occurrences: &[crate::db::ltm_ir::OccurrenceSite] = ref_sites
        .occurrences
        .get(to)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let slot_map = ArrayedSlotMap::new(ast);
    // Group the target's occurrences by slot ONCE (see `SlotOccurrences`):
    // the per-element loops below index it per slot instead of rescanning
    // the whole stream, which was quadratic in the element count.
    let slot_occurrences = crate::ltm_augment::SlotOccurrences::new(to_occurrences);

    // Build one `LtmSyntheticVar` for `element` from its equation AST and that
    // equation's dependency set. The element name is the only part of the
    // generated equation/name that varies between elements.
    // Returns `None` (after surfacing a `Warning`) when the per-element
    // ceteris-paribus partial cannot be built (GH #311) -- that element's link
    // score is skipped rather than emitted with a silently non-ceteris-paribus
    // equation. A `None` `elem_eqn` is the legitimate no-slot case (a target
    // hole), scored 0, and is distinct from a failure.
    let mut build_var =
        |element: &str,
         elem_eqn: Option<&simlin_base::ast::Expr0>,
         elem_deps: &IdentSet<Ident<Canonical>>,
         pinnable: &[(Ident<Canonical>, Vec<simlin_base::dimensions::Dimension>)],
         freeze_out: &mut Vec<LtmSyntheticVar>|
         -> Option<LtmSyntheticVar> {
            let name = format!(
                "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}[{}]",
                from, to, element
            );
            // Test-only seam (GH #780): honour a forced-`PartialEquationError`
            // edge here too, so the direct (non-salsa) per-element generator
            // call site is covered by the same override the shaped query uses.
            #[cfg(test)]
            if super::compile::force_partial_equation_error(from, to) {
                let err = crate::ltm_augment::PartialEquationError::new(
                    "<test-forced per-element partial-equation failure (GH #780)>",
                );
                emit_ltm_partial_equation_warning(warnings, &name, &err);
                return None;
            }
            let equation = if let Some(elem_eqn) = elem_eqn {
                // GH #910: `elem_eqn` is the target's RAW element equation, but an
                // implicit WITH-LOOKUP target's compiled value is `gf(elem_eqn)`.
                // Wrap the per-element partial in THIS element's own table (the
                // per-element-equation case) or the shared one, so the numerator
                // and the `Δto[e]` denominator live on the same scale. A gf-less
                // element (empty placeholder table) keeps its raw partial, exactly
                // as `apply_implicit_with_lookup` leaves its value unwrapped.
                let gf_table_ref = slot_refs.for_element(
                    &simlin_base::common::CanonicalElementName::from_raw(element),
                );
                let occ = slot_occurrences.for_slot(slot_map.slot_for(element));
                // Each arrayed dep is pinned over ITS OWN declared dimensions,
                // projected off this target element (GH #974).
                let deps_to_sub = crate::ltm_augment::dep_element_pins(
                    pinnable,
                    &to_dims,
                    &target_element_parts(&to_dims, element),
                    dim_ctx,
                );
                let dep_dims = freeze_dep_dims(db, model, project, elem_deps);
                let mut raw_freeze_helpers = Vec::new();
                let eqn_result = crate::ltm_augment::generate_scalar_to_element_equation(
                    from,
                    to,
                    // Equation text uses the qualified `dim·element` form (direct
                    // LoadPrev, no helper auxes); the NAME below keeps the bare form.
                    &crate::ltm_augment::qualify_element_csv(element, &to_dims),
                    elem_eqn,
                    // A true scalar source has no hoisted reducers, so the wrap
                    // holds `from` live as an ident and the post-transform
                    // substitution is a no-op.
                    &std::collections::HashMap::new(),
                    elem_deps,
                    &deps_to_sub,
                    // A true scalar source: the bare `quote_ident(from)`
                    // denominator is correct, and there is no source subscript
                    // to pin in the partial body.
                    None,
                    &[],
                    Some(dim_ctx),
                    gf_table_ref.as_deref(),
                    &occ,
                    Some(&dep_dims),
                    &mut raw_freeze_helpers,
                );
                freeze_out.extend(
                    raw_freeze_helpers
                        .into_iter()
                        .map(super::compile::freeze_helper_var),
                );
                match eqn_result {
                    Ok(eqn) => eqn,
                    Err(err) => {
                        emit_ltm_partial_equation_warning(warnings, &name, &err);
                        return None;
                    }
                }
            } else {
                // A target hole: no per-element slot and no default. Zero is the
                // right link-score value (no sensitivity).
                "0".to_string()
            };
            // COMPLETENESS: a scalar per-element partial must select ONE element at
            // every subscript. An index left as a bare DIMENSION name denotes the
            // whole axis, so it cannot lower -- and when it sits inside a frozen
            // subtree `builtins_visitor` hoists it into a `PREVIOUS`-capture helper
            // that fails on its own WHILE THIS SCORE STILL COMPILES, because the
            // score only references the helper's slot. The result is not an absent
            // score but a present one reading part of its own equation as a constant
            // 0, under a warning worded for something else.
            //
            // "No score, warned" beats a wrong score, so decline the edge on the same
            // `PartialEquationError` contract the GH #311 parse failure and the
            // GH #743 unfreezable partial use: loops through it drop with a warning.
            //
            // Checked on the FINISHED arm -- parsed once, the tree the fragment
            // compiles -- not predicted from the pin table. A dep the table cannot
            // cover may still need no pin -- `source[idx]` resolves through its
            // own runtime index -- so declining whenever a dep is unpinnable
            // rejects edges that score correctly. Only a surviving dimension-name
            // index actually breaks.
            let arm = LtmArm::new(equation);
            if let Some(offender) = arm
                .expr
                .as_deref()
                .and_then(|expr| crate::ltm_augment::unresolvable_dimension_index(expr, dim_ctx))
            {
                let err =
                    crate::ltm_augment::PartialEquationError::unprojectable_dep(&offender, element);
                emit_ltm_partial_equation_warning(warnings, &name, &err);
                return None;
            }
            Some(LtmSyntheticVar {
                name,
                equation: LtmEquation::Scalar(arm),
                dimensions: vec![], // scalar -- one variable per target element
                // bracketed name -> routed direct by `assemble_module`.
                compile_directly: false,
            })
        };

    // GH #780: `build_var` returns `None` only on a true per-element
    // `PartialEquationError` (the no-slot case returns `Some("0")`). One
    // doomed element dooms the whole edge -- a loop hop through it resolves
    // (`loop_link_score_ref`) to that element's name, which was never
    // emitted, so the loop would otherwise stub to a warned constant 0.
    // Record the edge in `unscoreable_edges` (the per-element `Warning`
    // already fired in `build_var`) and return `Some(vec![])` so dependent
    // loop scores are DROPPED and the dispatcher does NOT fall through to a
    // wrong-shaped per-shape stand-in -- the same loud-skip contract the
    // disjoint and dim-incompatible classes follow.
    let mut cross_vars = Vec::with_capacity(elements.len());
    match ast {
        // ApplyToAll: one shared body for every element, so its text, its
        // dependency set, and the deps' declared dimensions are all
        // element-invariant -- compute them once, outside the loop. Only the
        // pin PROJECTION varies per element, and that is `build_var`'s job.
        Ast::ApplyToAll(_, expr) => {
            let elem_eqn = simlin_base::ast::expr2_to_expr0(expr);
            let elem_dep_class = crate::variable::classify_dependencies(ast, target_ast_dims, None);
            let elem_deps = elem_dep_class.names();
            let pinnable = pinnable_deps(&elem_deps, &elem_dep_class.referenced_tables);
            for element in &elements {
                match build_var(
                    element,
                    Some(&elem_eqn),
                    &elem_deps,
                    &pinnable,
                    &mut cross_vars,
                ) {
                    Some(v) => cross_vars.push(v),
                    None => {
                        warnings
                            .unscoreable_edges
                            .insert((from.to_string(), to.to_string()));
                        return Some(vec![]);
                    }
                }
            }
        }
        // Arrayed: each element has its own slot expression (or the default
        // slot), so the body and its dependency set genuinely differ per
        // element and must be recomputed inside the loop.
        Ast::Arrayed(_, per_elem, default_expr, _) => {
            for element in &elements {
                let canonical_elem = simlin_base::common::CanonicalElementName::from_raw(element);
                let slot = per_elem.get(&canonical_elem).or(default_expr.as_ref());
                #[allow(clippy::type_complexity)]
                let (elem_eqn, elem_deps, elem_tables): (
                    Option<simlin_base::ast::Expr0>,
                    IdentSet<Ident<Canonical>>,
                    std::collections::BTreeSet<Ident<Canonical>>,
                ) = match slot {
                    Some(expr) => {
                        let class = crate::variable::classify_dependencies(
                            &Ast::Scalar(expr.clone()),
                            target_ast_dims,
                            None,
                        );
                        (
                            Some(simlin_base::ast::expr2_to_expr0(expr)),
                            class.names(),
                            class.referenced_tables,
                        )
                    }
                    // No slot and no default: the target has a hole at
                    // this element. A zero equation is the right
                    // link-score value (no sensitivity), matching the
                    // historical placeholder behaviour for un-derivable
                    // partials.
                    None => (None, IdentSet::default(), Default::default()),
                };
                let pinnable = pinnable_deps(&elem_deps, &elem_tables);
                match build_var(
                    element,
                    elem_eqn.as_ref(),
                    &elem_deps,
                    &pinnable,
                    &mut cross_vars,
                ) {
                    Some(v) => cross_vars.push(v),
                    None => {
                        warnings
                            .unscoreable_edges
                            .insert((from.to_string(), to.to_string()));
                        return Some(vec![]);
                    }
                }
            }
        }
        Ast::Scalar(_) => unreachable!("target is arrayed"),
    }
    Some(cross_vars)
}

/// Accumulate the `Warning` for a `PerElement` edge whose target REPEATS a
/// dimension (`target[D,D]`).
///
/// The per-element row derivations address a target axis by its dimension NAME,
/// so two axes sharing one name are indistinguishable to them. Rather than emit
/// a partial that compiles and reads whichever axis the lookup resolved to, the
/// edge gets no link-score variable and loops through it are dropped -- the same
/// loud-skip contract the disjoint and dim-incompatible classes follow.
fn emit_repeated_target_dimension_warning(warnings: &mut LtmWarnings, from: &str, to: &str) {
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: {to} repeats a \
         dimension in its subscripts, and the per-element row derivation addresses a \
         target axis by dimension name, so it cannot tell the two axes apart; this edge \
         will have no link-score variable and feedback loops through it will not be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the AC3.4 `Warning` for a disjoint-dim arrayed -> arrayed
/// edge that has no scoreable per-element derivation: the target's
/// per-element equations reference the source via something other than
/// literal element subscripts -- a genuinely dynamic index (which target
/// slots depend on which source elements can't be decided at compile
/// time), or an un-hoisted reducer read (a statically-describable slice
/// for which no disjoint-dim emitter exists; note the GH #514
/// reclassification labels both site shapes `DynamicIndex`, so they are
/// indistinguishable here and the message names both). The edge gets *no*
/// link-score variable, and -- like the GH #758 dim-incompatible class --
/// the caller records it in `unscoreable_edges` so loop scores traversing
/// it are dropped (their product could only be a guaranteed-zero stub).
/// Sub-model *pathway* scores referencing the missing name still get the
/// fragment compiler's zero-contribution stub-dep fallback. Both are far
/// less misleading than the scalarized stand-in the pre-#510 path
/// produced.
pub(super) fn emit_unscoreable_disjoint_edge_warning(
    warnings: &mut LtmWarnings,
    from: &str,
    to: &str,
) {
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: {to} is a \
         per-element-equation arrayed variable whose equations reference {from} via a \
         dynamic index or an un-hoisted reducer read, neither of which has a \
         per-element derivation here; this edge will have no link-score variable and \
         feedback loops through it will not be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the GH #910 `Warning` for a reducer edge whose owning target is
/// an implicit WITH-LOOKUP variable with PER-ELEMENT graphical functions.
///
/// The reducer emitters build ONE scalar partial per source row, in the
/// reducer's own (pre-gf) units. Feeding it through the owner's gf needs a
/// single `LOOKUP` table argument, but a per-element-table owner applies a
/// DIFFERENT table per element, so no single argument is correct. Emitting
/// the unwrapped partial would produce a score whose sign can contradict the
/// link polarity that `ltm::polarity::compose_with_lookup_polarity` correctly
/// composes -- strictly worse than no score at all. Following the GH #758/#780
/// contract ([`emit_unscoreable_disjoint_edge_warning`]), the edge gets no
/// link-score variable and is recorded so loops through it are dropped rather
/// than stubbed to a warned constant 0.
///
/// # Reachability of the two call sites
///
/// Per-element tables require `Equation::Arrayed`, i.e. a per-element-EQUATION
/// (`Ast::Arrayed`) owner. That single fact decides both callers:
///
/// - `try_scalar_to_arrayed_link_scores`' scalar-feeder arm is **dead**: it is
///   gated on `scalar_feeder_of_variable_backed_agg`, and `enumerate_agg_nodes`
///   never mints a variable-backed agg for an `Ast::Arrayed` owner (it mints a
///   SYNTHETIC agg instead, whose `agg -> target` half is per-target-element and
///   therefore wraps with that element's own table -- pinned by
///   `test_with_lookup_per_element_gf_reducer_owner_scores_per_slot`). So the
///   owner there is Scalar or ApplyToAll and carries at most one table.
/// - `try_cross_dimensional_link_scores`' cartesian arm CAN see an
///   `Ast::Arrayed` owner: `classify_reducer` accepts one whose EXCEPT-**default**
///   expression is a reducer over `from`. But such an owner is also the GH #792
///   un-hoistable-reducer family, and `decline_unhoisted_reducer_edge` -- called
///   immediately before this arm -- claims it with the cause a modeler could act
///   on. This arm is the backstop for any per-element-table owner that verdict
///   does not claim.
///
/// The decline exists so a future change that re-admits either shape fails
/// loudly rather than silently inverting a score's sign.
fn decline_with_lookup_reducer_edge(warnings: &mut LtmWarnings, from: &str, to: &str) {
    if !warnings
        .unscoreable_edges
        .insert((from.to_string(), to.to_string()))
    {
        return;
    }
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: {to} applies a \
         per-element graphical function to its reducer's result (a WITH LOOKUP variable), \
         and the reducer's per-row partial cannot name a single element's table; this edge \
         will have no link-score variable and feedback loops through it will not be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the GH #758 `Warning` for an arrayed -> arrayed conservative
/// edge whose endpoint dimensions do not correspond (so
/// [`link_score_dimensions`] returned empty). The conservative per-shape
/// link score for such an edge has no compilable shape: the scalar form's
/// guard references the multi-slot target (and the partial body the arrayed
/// deps) in scalar context -- a fragment-compile failure stubbed to a
/// constant 0 -- while an arrayed (target-dims) form would compile but
/// mis-attribute: the element graph expands these edges as the conservative
/// CROSS-PRODUCT, so off-diagonal loop links would read the per-slot
/// DIAGONAL partial of the wrong slot (silent wrong numbers; the PR #761
/// Bare-site gate exists precisely to prevent that). The edge therefore
/// gets *no* link-score variable and the caller drops loop scores through
/// it -- one clear diagnostic instead of a cascade of per-fragment
/// warnings over guaranteed-zero stubs.
pub(super) fn emit_unscoreable_conservative_edge_warning(
    warnings: &mut LtmWarnings,
    from: &str,
    to: &str,
) {
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: both variables \
         are arrayed but their dimensions do not correspond -- an unmapped pair, or a \
         mapped one whose two reference spellings read different source elements, which \
         cannot share one per-target-element score slot -- so the conservative score has \
         no compilable shape; \
         this edge will have no link-score variable and feedback loops through it will \
         not be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the GH #778/#785 `Warning` for a declined DEGENERATE
/// SQUARE-SOURCE reducer edge: `from`'s declared dims repeat a dimension
/// that survives as a result axis, so the cartesian partial-reduce
/// projection cannot tell the two occurrences apart -- a result coordinate
/// is ambiguous between them. The skip covers every spelling of the
/// predicate: the iterated-diagonal read (`x[D1] = SUM(cube[D1,D1,*])`,
/// where the projection would additionally score off-diagonal rows the
/// executed simulation never reads), the repeated-dim OWNER
/// (`x[D1,D1] = SUM(cube[D1,D1,*])`, where the simulation reads the full
/// square but the projection is still ambiguous), and the whole-extent
/// broadcast (`x[D1] = SUM(cube[*,*,*])` over `cube[D1,D1,D2]`). The
/// hoistable spellings' minting is declined upstream
/// (`result_dims_has_repeated_dim`); this is the remaining cartesian-branch
/// landing, closed with the same loud-skip discipline as the other
/// unscoreable classes (no link-score variable, the edge recorded in
/// `unscoreable_edges` so loops through it are dropped).
pub(super) fn emit_unscoreable_duplicated_dim_source_warning(
    warnings: &mut LtmWarnings,
    from: &str,
    to: &str,
) {
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: {from}'s \
         declared dimensions repeat a dimension that also survives as a result \
         axis of the reducer reading it (a square-source shape like \
         {from}[D,D,...]), so a per-element score cannot disambiguate which \
         occurrence of the repeated dimension a result coordinate refers to; \
         this edge will have no link-score variable and feedback loops through \
         it will not be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the GH #791 `Warning` for an I1-declined NOT-hoisted reducer
/// whose read of `from` is a STRICT slice (a `Pinned` element or a
/// subset-`Reduced` axis), reached at the legacy cartesian partial-/full-reduce
/// derivation. The cartesian projection ranges over EVERY `from` element by its
/// declared dimension positions, so for a strict slice it both invents scores
/// for UNREAD rows (`pop[boston,*]` though the reducer reads only `pop[nyc,*]`)
/// and mis-divides the read rows (the un-pinnable mismatched-arity body dooms
/// the changed-first partial to the |dz/dz| = 1 fallback) -- a SILENT wrong
/// number on the link surface. Closed with the same loud-skip discipline as the
/// other unscoreable classes (no link-score variable, the edge recorded in
/// `unscoreable_edges` so loops through it are dropped). The drop is at EDGE
/// granularity, a deliberate conservatism: a per-site derivation exists in
/// principle for the mixed FixedIndex-site + strict-reducer-read shape, but
/// no current emitter implements it for the no-agg leg.
///
/// `slice` is the representative strict read carried by
/// [`crate::ltm_agg::UnhoistedSourceRead::StrictSlice`]; the message renders
/// it (`pop[nyc,*]`) so the user sees THEIR slice, not a canned example.
pub(super) fn emit_unscoreable_strict_slice_reduce_warning(
    warnings: &mut LtmWarnings,
    from: &str,
    to: &str,
    slice: &[crate::ltm_agg::AxisRead],
) {
    let rendered = crate::ltm_agg::render_read_slice_for_diagnostic(slice);
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: the reducer in \
         {to}'s equation reads only the strict slice {from}[{rendered}] (a pinned \
         element or a subdimension subset), but no variable-backed aggregate could be \
         minted for it (a multi-source reducer whose co-source slices disagree), and \
         the whole-edge cartesian derivation that remains here would score {from}'s \
         unread rows and mis-divide the read rows -- so the edge is declined instead: \
         it will have no link-score variable and feedback loops through it will not \
         be scored"
    );
    warnings.warn(None, msg);
}

/// Accumulate the GH #792 `Warning` for a PER-ELEMENT-EQUATION
/// (`Ast::Arrayed`) owner whose slot bodies read `from` inside a reducer that
/// was not hoisted into an aggregate. A per-element owner has no whole-edge
/// derivation that can represent per-slot reducer reads: the cartesian arm
/// needs a single dt-expression, and the Bare per-shape stand-in conflates
/// all slots (it simulated to a silent ~-0.0 for strict, dim-named, and
/// full-extent slot reads alike, with downstream loops consuming the silent
/// near-zero). Closed with the same loud-skip discipline as the other
/// unscoreable classes (no link-score variable, the edge recorded in
/// `unscoreable_edges` so loops through it are dropped).
///
/// `slice` is the first statically-describable read carried by
/// [`crate::ltm_agg::UnhoistedSourceRead::PerElementReducerRead`]; when
/// present the message renders it (`pop[nyc,*]`) so the user sees their own
/// slice; a dim-named or dynamic read has no describable slice to show.
pub(super) fn emit_unscoreable_per_element_reducer_warning(
    warnings: &mut LtmWarnings,
    from: &str,
    to: &str,
    slice: Option<&[crate::ltm_agg::AxisRead]>,
) {
    let example = slice
        .map(|s| {
            format!(
                " (e.g. the slice {from}[{}])",
                crate::ltm_agg::render_read_slice_for_diagnostic(s)
            )
        })
        .unwrap_or_default();
    let msg = format!(
        "LTM link score for edge {from} -> {to} could not be computed: {to} is defined \
         with per-element equations whose bodies read {from} inside a reducer{example} \
         that could not be hoisted into an aggregate (or as a bare argument, which a \
         hoisted aggregate describes as the whole array where the slot reads the row \
         its element pins), and no remaining derivation can represent the per-slot \
         reads (a single whole-edge stand-in score would misattribute them) -- so the \
         edge is declined instead: it will have no link-score variable and feedback \
         loops through it will not be scored"
    );
    warnings.warn(None, msg);
}

/// Consult the GH #791/#792 verdict (`unhoisted_reducer_source_read`,
/// salsa-cached on the interned `LtmLinkId`) for `(from, to)` and -- when it
/// is a declining verdict -- record the edge in `unscoreable_edges` and warn
/// once (the insert dedups pinned-pass / discovery re-visits). Returns `true`
/// iff the edge was declined, in which case the caller must emit NO link-score
/// variable for it.
///
/// One helper used by every dispatch point that might otherwise emit a
/// whole-edge score: the cartesian arm of `try_cross_dimensional_link_scores`,
/// the routed-agg branch of `emit_link_scores_for_edge` (GH #793), and its
/// final per-shape fallthrough. The shared verdicts are `StrictSlice` (the GH
/// #791 scalar/A2A strict family) and `PerElementReducerRead` (the GH #792
/// per-element-owner family, any reducer read). The classifier ignores reducer
/// reads already represented by a synthetic agg, so a declining verdict always
/// describes a genuinely un-hoisted residual read even when the edge also has
/// agg halves.
fn decline_unhoisted_reducer_edge(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    from: &str,
    to: &str,
    warnings: &mut LtmWarnings,
) -> bool {
    let link_id = LtmLinkId::new(db, from.to_string(), to.to_string());
    match crate::ltm_agg::unhoisted_reducer_source_read(db, link_id, model, project) {
        crate::ltm_agg::UnhoistedSourceRead::StrictSlice(slice) => {
            if warnings
                .unscoreable_edges
                .insert((from.to_string(), to.to_string()))
            {
                emit_unscoreable_strict_slice_reduce_warning(warnings, from, to, slice);
            }
            true
        }
        crate::ltm_agg::UnhoistedSourceRead::PerElementReducerRead(slice) => {
            if warnings
                .unscoreable_edges
                .insert((from.to_string(), to.to_string()))
            {
                emit_unscoreable_per_element_reducer_warning(warnings, from, to, slice.as_deref());
            }
            true
        }
        crate::ltm_agg::UnhoistedSourceRead::FullExtent
        | crate::ltm_agg::UnhoistedSourceRead::NotDescribable => false,
    }
}

/// Record a `Warning` for a ceteris-paribus partial-equation parse failure
/// (GH #311), naming the synthetic link-score variable and the original
/// (untransformed) equation text that could not be parsed.
///
/// The ceteris-paribus PREVIOUS-wrapping transform can only run on a parsed
/// AST. When the target's equation text fails to parse (a genuine parse
/// error, or an empty equation), the link score cannot be built correctly,
/// so the caller skips emitting the variable and calls this to make the
/// degradation visible. This is the "loud failure" sibling of
/// [`emit_unscoreable_disjoint_edge_warning`] -- and it is *not* redundant
/// with `model_ltm_fragment_diagnostics`: that pass only catches LTM
/// equations (synthetic vars and implicit helpers) that fail to *compile*,
/// whereas the silent-fallback bug this replaces produced an equation that
/// compiled cleanly while computing a constant `|Δz/Δz| = 1` magnitude.
fn emit_ltm_partial_equation_warning(
    warnings: &mut LtmWarnings,
    variable_name: &str,
    err: &crate::ltm_augment::PartialEquationError,
) {
    warnings.warn(
        Some(variable_name),
        ltm_partial_equation_warning_message(variable_name, err),
    );
}

/// The human-readable message body for a partial-equation failure -- a
/// GH #311 parse failure, a GH #743 unfreezable partial (neither
/// ceteris-paribus convention can be rendered as a compilable equation), and
/// the other `PartialEquationErrorKind`s.
/// Pure (functional core) so the diagnostic's wording -- which names the
/// offending variable and equation text and explains the silent-garbage
/// hazard the loud skip prevents -- is testable without driving a salsa
/// accumulator.
pub(crate) fn ltm_partial_equation_warning_message(
    variable_name: &str,
    err: &crate::ltm_augment::PartialEquationError,
) -> String {
    use crate::ltm_augment::PartialEquationErrorKind;
    let equation_text = &err.equation_text;
    match err.kind {
        PartialEquationErrorKind::Parse => format!(
            "LTM link-score variable '{variable_name}' could not be generated: the \
             ceteris-paribus partial requires parsing the target's equation, but \
             '{equation_text}' did not parse. The variable is skipped rather than \
             emitted with a non-ceteris-paribus equation (which would silently \
             score a constant magnitude of 1)."
        ),
        PartialEquationErrorKind::MissingTypedTarget => format!(
            "LTM link-score variable '{variable_name}' could not be generated: the \
             target '{equation_text}' has no lowered equation to differentiate -- \
             the compiler refused its equation (which is reported as that \
             variable's own error), so the project does not simulate. The \
             variable is skipped, and dependent loop scores dropped, rather than \
             emitted around a body the compiler rejected."
        ),
        PartialEquationErrorKind::UnfreezablePartial => format!(
            "LTM link-score variable '{variable_name}' could not be generated: the \
             ceteris-paribus partial of '{equation_text}' would freeze an array \
             slice inside PREVIOUS(), which cannot compile, and the changed-last \
             fallback could not be rendered either (its freeze would also lag an \
             array slice, or the source has no matching occurrence to freeze). The \
             variable is skipped rather than emitted with a silently-stubbed helper \
             (which would poison the score with a plausible-looking wrong constant \
             -- GH #743)."
        ),
        PartialEquationErrorKind::UnprojectableDep => format!(
            "LTM link-score variable '{variable_name}' could not be generated: the \
             arrayed dependency '{equation_text}' (dep@element) cannot be projected \
             onto that target element, so the per-element partial has no correct \
             subscript for it. The variable is skipped -- and dependent loop scores \
             dropped -- rather than emitted with the dep's dimension-name subscript \
             left in a scalar fragment, which compiles to a helper that reads a \
             constant 0 while the score itself still compiles (a wrong number, not \
             an absent one). The reachable cause is a dep whose axis has no \
             DECLARED correspondence to any dimension the target iterates -- two \
             dimensions sharing element names, which the simulation resolves by \
             name while the pin's axis allocation needs a name match or a \
             declared mapping."
        ),
        PartialEquationErrorKind::RankLikePartial => format!(
            "LTM link-score variable '{variable_name}' could not be generated: the \
             target's equation '{equation_text}' applies an array-producing \
             builtin (VECTOR SORT ORDER, RANK, ALLOCATE, or VECTOR ELM MAP), \
             whose array result a per-element scalar partial cannot hold -- and \
             for the order-statistic builtins the scalarization would also pin \
             the ranked array down to a single element, whose order statistic is \
             meaningless (a 1-element rank is always 0). The edge is declined -- \
             and dependent loop scores dropped -- rather than scored with a \
             plausible-looking constant; where the same target has a compiling \
             whole-array (A2A-shaped) score, that score carries the edge's \
             attribution instead (GH #995)."
        ),
    }
}

/// Emit per-distinct-source-element link scores for a disjoint-dim
/// arrayed -> arrayed edge whose target is a per-element-equation
/// (`Ast::Arrayed`) variable (GH #510) -- or, since GH #769, an
/// `Ast::ApplyToAll` target whose reference sites are ALL `FixedIndex`
/// (`hub[D2] = pop[a1] * 0.05`: one shared slot body holding `pop[a1]`
/// live, emitted as an `Equation::ApplyToAll` over the target's dims; any
/// non-`FixedIndex` site returns `None` so those edges keep the GH #758
/// loud skip byte-identically). Returns `None` if the edge is not of
/// either shape.
///
/// The case: `from` is arrayed, `to` is arrayed with an `Ast::Arrayed`
/// AST, `from`'s dims and `to`'s dims share *no* dimension name (so the
/// same-dim A2A / partial-collapse / broadcast / partial-reduce paths all
/// declined), and `to`'s per-element equations reference `from` only via
/// literal element subscripts (`source[m]`) of a dimension disjoint from
/// `to`'s dims. For each *distinct* referenced source element `m` we emit
/// one `LtmSyntheticVar` named `$⁚ltm⁚link_score⁚{from}[{m}]→{to}`, an
/// `Equation::Arrayed` over `to`'s dims whose partial holds `from[m]` live
/// in the slots whose equation references `from[m]` and is the trivial-zero
/// guard form (`from[m]` frozen at `PREVIOUS`) elsewhere -- exactly what
/// `build_arrayed_link_score_equation` produces for a `FixedIndex` source
/// into an `Ast::Arrayed` target (reached here via the salsa-cached
/// `shaped_link_score`).
///
/// Returns:
///  - `Some(vec)` with one var per distinct referenced source element when
///    every reference is a literal element subscript;
///  - `Some(vec![])` when the target references `from` via a non-literal
///    index (a `DynamicIndex` site -- or, defensively, a `Wildcard`/`Bare`
///    site that can't be a literal-element reference into a disjoint-dim
///    target): a `Warning` is accumulated (once -- the edge is recorded in
///    `unscoreable_edges`, which both dedups the warning and makes
///    `model_ltm_variables` drop loop scores traversing the edge, the same
///    GH #758 treatment the dim-incompatible per-shape class gets) and no
///    link score is emitted, and the caller must *not* fall through to
///    `emit_per_shape_link_scores`;
///  - `None` when the edge isn't an arrayed -> disjoint-dim-`Ast::Arrayed`
///    edge at all -- the caller's existing emission path handles it.
///
/// We reuse the Phase-1 reference-site IR (`model_ltm_reference_sites`)
/// for `(from, to)` rather than re-walking the target's AST: each site's
/// `shape` is `FixedIndex(elems)` for `from[m]`, and `target_element`
/// records which `to` slot it sits in (unused here -- the per-slot partial
/// re-derives that from the slot equation).
pub(super) fn try_disjoint_dim_arrayed_link_scores(
    db: &dyn Db,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    warnings: &mut LtmWarnings,
) -> Option<Vec<LtmSyntheticVar>> {
    // Both ends must be arrayed, non-module variables.
    let from_dims = endpoint_dimensions(db, model, project, from)?;
    if from_dims.is_empty() {
        return None;
    }
    let to_dims = endpoint_dimensions(db, model, project, to)?;
    if to_dims.is_empty() {
        return None;
    }
    // Disjoint: no shared dimension name. (Same-dim A2A, partial-collapse,
    // broadcast, and partial-reduce edges share at least one dim and are
    // handled by `link_score_dimensions` / `try_cross_dimensional_link_scores`.)
    let shares_a_dim = from_dims
        .iter()
        .any(|fd| to_dims.iter().any(|td| td.name() == fd.name()));
    if shares_a_dim {
        return None;
    }
    // The target must be a per-element-equation (`Ast::Arrayed`) variable,
    // OR -- GH #769 -- an `Ast::ApplyToAll` one whose sites are ALL
    // `FixedIndex` (gated below): every A2A slot then reads the same
    // literal `from[m]`, so a per-element construction (one shared slot
    // body holding `from[m]` live) is well-defined with no
    // wrong-slot-diagonal hazard. A whole-array disjoint-dim reference
    // into an A2A target would be a dimension error (a D3-shaped value
    // can't broadcast onto D1xD2), which is why only the literal-index
    // sub-case is recoverable; a scalar source into an arrayed target is
    // `try_scalar_to_arrayed`'s job.
    let to_var = lowered_variable_by_name(db, model, project, to)?;
    let to_ast_is_arrayed = matches!(to_var.ast(), Some(simlin_base::ast::Ast::Arrayed(..)));
    let to_ast_is_a2a = matches!(to_var.ast(), Some(simlin_base::ast::Ast::ApplyToAll(..)));
    if !to_ast_is_arrayed && !to_ast_is_a2a {
        return None;
    }
    // Consult the reference-site IR. A `FixedIndex(elems)` site is a
    // `from[m]` reference; anything else (a dynamic index, or -- defensively
    // -- a `Wildcard`/`Bare`/`PerElement`, which can't be a valid
    // literal-element reference into a disjoint-dim target) makes the edge
    // unscoreable.
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let sites = ir.sites.get(&(from.to_string(), to.to_string()))?;
    if sites.is_empty() {
        return None;
    }
    // GH #769: the ApplyToAll-target widening is FixedIndex-ONLY. Any other
    // site shape returns `None` so the edge keeps today's degradation
    // byte-identically (the GH #758 loud skip in
    // `emit_per_shape_link_scores` -- one Warning, no link-score variable,
    // loop scores through the edge dropped).
    if to_ast_is_a2a
        && sites
            .iter()
            .any(|s| !matches!(s.shape, RefShape::FixedIndex(_)))
    {
        return None;
    }
    // Distinct referenced source elements, in first-occurrence order.
    let mut elem_keys: Vec<String> = Vec::new();
    for site in sites {
        match &site.shape {
            RefShape::FixedIndex(es) => {
                // The comma-joined form is the `[m]` (or `[m,k]`) the var
                // name carries and `shape_aware_source_ref` renders.
                let key = es.join(",");
                if !elem_keys.contains(&key) {
                    elem_keys.push(key);
                }
            }
            RefShape::Bare
            | RefShape::Wildcard
            | RefShape::DynamicIndex
            | RefShape::PerElement { .. } => {
                // Record the edge so loop scores through it are dropped
                // (GH #758 unification); the insert also dedups the warning
                // when the pinned-loop pass re-visits the edge (whose
                // `emitted_edges` set only tracks edges that emitted a var).
                if warnings
                    .unscoreable_edges
                    .insert((from.to_string(), to.to_string()))
                {
                    emit_unscoreable_disjoint_edge_warning(warnings, from, to);
                }
                return Some(vec![]);
            }
        }
    }

    // One link-score variable per distinct referenced source element. The
    // equation comes from the salsa-cached shaped path, which routes the
    // `Ast::Arrayed` target through `build_arrayed_link_score_equation`
    // (an `Equation::Arrayed` over `to`'s dims, already tagged with `to`'s
    // datamodel dim names -- so `dimensions` mirrors them and the
    // `retarget` is a no-op). The `[m]` in the name routes the var
    // directly in `assemble_module`'s bracket check, so `compile_directly`
    // is irrelevant but set `false` for consistency with the other
    // bracketed cross-dimensional vars.
    let mut vars = Vec::with_capacity(elem_keys.len());
    for key in &elem_keys {
        let shape = RefShape::FixedIndex(key.split(',').map(|s| s.to_string()).collect());
        let link_id = LtmLinkId::new(db, from.to_string(), to.to_string());
        match shaped_link_score(db, link_id, shape.clone(), model, project).clone() {
            ShapedLinkScore::Unscoreable(warning) => {
                // GH #780: a `PartialEquationError` for one element of this
                // disjoint-dim edge dooms the whole edge -- the partial that
                // failed is shared structure, and a loop hop through the
                // edge resolves to one element-named score. Record it, with
                // the query's warning once per edge (the insert gates it, as
                // in `emit_per_shape_link_scores`, so a pinned-loop re-visit
                // stays silent), so dependent loop scores drop, and return
                // `Some(vec![])` so the dispatcher does NOT fall through to
                // `emit_per_shape_link_scores` and mint a wrong-shaped
                // stand-in (mirroring the dynamic-index disjoint skip at the
                // top of this fn).
                if warnings
                    .unscoreable_edges
                    .insert((from.to_string(), to.to_string()))
                {
                    warnings.diagnostics.push(*warning);
                }
                return Some(vec![]);
            }
            ShapedLinkScore::NoVariable => continue,
            ShapedLinkScore::Scored { var: lsv, helpers } => {
                let mut lsv = *lsv;
                // `lsv.name` is already `link_score_var_name(from, to, &shape)`
                // from the shaped path -- no need to re-derive it here.
                let dims = ltm_equation_dimensions(&lsv.equation).to_vec();
                lsv.dimensions = dims.clone();
                lsv.equation = retarget_ltm_equation_dims(lsv.equation, &dims);
                lsv.compile_directly = false;
                vars.extend(helpers);
                vars.push(lsv);
            }
        }
    }
    Some(vars)
}

/// Emit per-shape link scores for a single (from, to) edge.
///
/// The emission is shape-driven (Phase 3): one `LtmSyntheticVar` per
/// `(from, to, shape)` tuple, named by `link_score_var_name`. The shape
/// set comes from `model_ltm_reference_sites` (the distinct `shape`
/// fields of `(from, to)`'s classified sites); module links and edges
/// with no AST reference have no IR entry and fall back to a single Bare
/// emission so the legacy behavior is preserved at structural boundaries.
///
/// `fallback_shape` is the shape to use when the IR has no entry for the
/// edge (e.g. a module edge, or an implicit synthesized reference that
/// doesn't appear in the target's AST). Callers pass `RefShape::Bare` to
/// preserve the legacy single-shape behavior.
///
/// `skip_reducer_shapes` is set when the caller has already handled the
/// `from` reference's reducer occurrences by routing them through an
/// aggregate node (Phase 5) -- i.e. when the routed-agg set for `(from,
/// to)` is non-empty. Only the `Wildcard` shape is suppressed in that
/// case: a `Wildcard` reference to `from` in `to` is the hoisted
/// reducer's argument (`SUM(pop[*])`, classified `ThroughAgg` in the
/// IR), already scored by the `source → agg` / `agg → target` halves,
/// so re-scoring it here would double-count. Every *other* shape is kept
/// -- including `DynamicIndex` (a direct `pop[idx]` alongside a hoisted
/// `SUM(pop[*])`, classified `Direct`) **and `Bare`** (a bare arrayed
/// reducer arg like `SUM(pop)`, classified `ThroughAgg` for the element
/// graph but still given its own `Bare`-named link score here -- this is
/// exactly the pre-IR behavior, where `enumerate_shapes` returned every
/// shape of `from` in `to` and `skip_reducer_shapes` dropped only
/// `Wildcard`). Equivalently: feed every distinct site `shape` to the
/// per-shape pass, removing `Wildcard` iff the routed-agg set is
/// non-empty -- which is what the element-graph routing and the
/// link-score routing "agree" on (the same `ClassifiedSite::routing`
/// data), differing only in that the link scorer additionally keeps
/// non-`Wildcard` shapes from `ThroughAgg` sites.
///
/// `Wildcard`/`DynamicIndex` shapes that reach this function share the
/// canonical `link_score_var_name` form with `Bare`, so we dedup by the
/// resulting name and keep the first occurrence -- the AST walk records
/// `Bare` before any subscripted reference, so the canonical-Bare link
/// score wins the slot when both a bare and a subscripted reference exist.
///
/// `unscoreable_edges` collects the (from, to) edges the GH #758 gate
/// declines to score (arrayed endpoints whose dimensions don't correspond
/// -- see [`emit_unscoreable_conservative_edge_warning`]); the caller
/// (`model_ltm_variables`) drops loop scores traversing them. The warning
/// is accumulated only on first insertion, so an edge re-visited by the
/// pinned-loop pass doesn't warn twice.
#[allow(clippy::too_many_arguments)] // helper threads through emission context
pub(super) fn emit_per_shape_link_scores(
    db: &dyn Db,
    from: &str,
    to: &str,
    fallback_shape: RefShape,
    model: SourceModel,
    project: SourceProject,
    dm_dims: &[simlin_base::datamodel::Dimension],
    skip_reducer_shapes: bool,
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) {
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    // T6 (GH #525): `Direct`-routed `PerElement` sites take the dedicated
    // per-(row, full-target-element) emitter -- their names carry BOTH a
    // from-side row and a to-side element subscript, which the shaped
    // per-(from, to, shape) path cannot express. They are removed from the
    // per-shape list below; a `ThroughAgg`-routed `PerElement` site (the
    // ALIASED routing family: routing is per-edge `in_reducer &&
    // routed_aggs`, so a mixed subscript inside a DECLINED reducer routes
    // through a sibling hoisted agg) emits nothing here -- the agg halves
    // carry that hop's scores. In EXHAUSTIVE mode this is byte-identical to
    // pre-T6: the loop-link caller emits an agg-routed hop's scores via its
    // agg branches and never reaches this per-shape pass for the edge, so
    // no Bare-named score existed for the shape's pre-T6 `DynamicIndex`
    // spelling either (pinned by
    // `aliased_through_agg_per_element_site_emits_only_agg_halves`). In
    // DISCOVERY mode (which iterates causal edges and DOES reach this pass)
    // the pre-T6 `DynamicIndex` shape minted an extra Bare-named
    // conservative score alongside the agg halves -- a duplicate direct
    // pathway in the search graph for a hop the agg halves already carry;
    // that double-attribution retires with the shape (same pin, discovery
    // half).
    let mut per_element_sites: Vec<(Vec<crate::ltm_agg::AxisRead>, Option<String>)> = Vec::new();
    if let Some(sites) = ir.sites.get(&(from.to_string(), to.to_string())) {
        for s in sites {
            if let RefShape::PerElement { axes } = &s.shape
                && matches!(s.routing, crate::db::ltm_ir::SiteRouting::Direct)
            {
                let entry = (axes.clone(), s.target_element.clone());
                if !per_element_sites.contains(&entry) {
                    per_element_sites.push(entry);
                }
            }
        }
    }
    // Everything this call pushes belongs to the one `(from, to)` edge, so
    // a GH #780 doom anywhere below discards back to this snapshot -- no
    // already-emitted sibling-shape var may survive for an edge whose loops
    // are dropped (it would be an orphan score for hops the drop machinery
    // hides; the disjoint/scalar-to-arrayed siblings discard everything,
    // and this pass must match).
    let vars_start = vars.len();
    if !per_element_sites.is_empty()
        && emit_per_element_link_scores(
            db,
            from,
            to,
            &per_element_sites,
            model,
            project,
            vars,
            warnings,
        )
    {
        // The per-element emitter doomed (and recorded) the edge: skip the
        // shaped loop too -- its Bare/FixedIndex siblings would be orphan
        // scores on a dropped edge.
        vars.truncate(vars_start);
        return;
    }
    // The distinct `shape` fields of `(from, to)`'s classified sites,
    // in AST-walk order of first occurrence (equivalent to the per-edge
    // shape set the AST walker produced before the IR).
    let mut shapes: Vec<RefShape> = ir
        .sites
        .get(&(from.to_string(), to.to_string()))
        .map(|sites| {
            let mut v: Vec<RefShape> = Vec::new();
            for s in sites {
                if !v.contains(&s.shape) {
                    v.push(s.shape.clone());
                }
            }
            v
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![fallback_shape]);
    if skip_reducer_shapes {
        shapes.retain(|s| !matches!(s, RefShape::Wildcard));
    }
    // `PerElement` shapes were handled above (Direct) or belong to the agg
    // halves (ThroughAgg); either way they never enter the shaped loop.
    shapes.retain(|s| !matches!(s, RefShape::PerElement { .. }));
    // Distinct `RefShape`s can map to the same synthetic name (a
    // conservative-slice / direct-dynamic-index `Wildcard`/`DynamicIndex`
    // ref shares the canonical Bare name now that the per-shape suffix is
    // retired); keep only the first shape that produces each name.
    let mut emitted_names: HashSet<String> = HashSet::new();
    shapes.retain(|shape| {
        emitted_names.insert(crate::ltm_augment::link_score_var_name(from, to, shape))
    });
    if shapes.is_empty() {
        // Every shape was a suppressed reducer-arg Wildcard (the agg halves
        // carry the edge's scores) or a PerElement handled above: nothing
        // left for the shaped loop.
        return;
    }
    let computed_index = shapes.contains(&RefShape::DynamicIndex);

    emit_shaped_link_scores(
        db, from, to, shapes, vars_start, model, project, dm_dims, vars, warnings,
    );
    // An edge declined above has said why it has no score; one scored
    // through a computed index says the score is not exact.
    if computed_index
        && !warnings
            .unscoreable_edges
            .contains(&(from.to_string(), to.to_string()))
    {
        // A helper hoisted out of a variable's equation reads for it: the
        // warning names the variable, once.
        let reader = crate::db::model_implicit_var_info(db, model, project)
            .get(to)
            .map(|helper| helper.parent_source_var.ident(db).to_string())
            .unwrap_or_else(|| to.to_string());
        warnings.warn_of_a_computed_index(from, &reader);
    }
}

/// Emit one link-score variable per shape of `shapes` for the `(from, to)`
/// edge, through the per-shape query (`shaped_link_score`), with the
/// companions each score reads registered beside it.
///
/// The two callers decide the shape set: [`emit_per_shape_link_scores`]
/// reads it off the edge's classified reference sites, and the structural
/// flow-to-stock branch of [`emit_link_scores_for_edge`] passes `Bare` alone.
/// `vars_start` is `vars`' length before anything for this edge was pushed:
/// a GH #780 doom discards back to it, so no already-emitted sibling var
/// survives for an edge whose loops are dropped.
#[allow(clippy::too_many_arguments)] // threads the emission context
fn emit_shaped_link_scores(
    db: &dyn Db,
    from: &str,
    to: &str,
    shapes: Vec<RefShape>,
    vars_start: usize,
    model: SourceModel,
    project: SourceProject,
    dm_dims: &[simlin_base::datamodel::Dimension],
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) {
    let target_dims = link_score_dimensions(db, from, to, model, project, dm_dims);

    // GH #758: when BOTH endpoints are arrayed non-module variables but
    // `link_score_dimensions` found no correspondence (`target_dims`
    // empty), every per-shape equation this loop would emit is
    // broken-by-construction -- `retarget_ltm_equation_dims` collapses it
    // to a SCALAR equation whose guard form references the multi-slot
    // target (and whose partial body references the arrayed deps) in
    // scalar context, so the fragment never compiles and the score is
    // silently stubbed to 0 while every loop score through the edge
    // fail-warns in a cascade. The arrayed alternative is forbidden by the
    // PR #761 Bare-site gate (the element edges are the conservative
    // cross-product, so per-slot diagonal partials would be read at wrong
    // slots). Degrade loudly instead: one Warning naming the edge, no
    // link-score variable, and (via `unscoreable_edges`) no loop scores
    // through it. The families that land here: the sliced reducers the
    // correspondence declines (an UNDECLARED pair with disjoint element
    // names, a cardinality mismatch, a many-to-one map, or a `MappedRead`
    // axis -- GH #997; a DECLARED mapping is hoisted in either direction
    // since GH #757, an explicit element map included since #997), and an
    // arrayed pair `bare_axis_pairing` cannot relate at all. So do disjoint-dim
    // ApplyToAll-target references whose sites
    // are not all FixedIndex (the GH #769 widening recovers the
    // FixedIndex-only ones) and incompatible-dim dynamic-index reducers --
    // all previously warned zero-stubs.
    let arrayed_non_module = |name: &str| -> bool {
        endpoint_dimensions(db, model, project, name).is_some_and(|dims| !dims.is_empty())
    };
    if target_dims.is_empty() && arrayed_non_module(from) && arrayed_non_module(to) {
        if warnings
            .unscoreable_edges
            .insert((from.to_string(), to.to_string()))
        {
            emit_unscoreable_conservative_edge_warning(warnings, from, to);
        }
        // Discard any per-element vars pushed above for this now-unscoreable
        // edge (the same no-orphan-scores rule as the doom arms below; a
        // PerElement-bearing edge landing in this gate is likely
        // unreachable, but the invariant is cheap to keep).
        vars.truncate(vars_start);
        return;
    }

    for shape in shapes {
        let link_id = LtmLinkId::new(db, from.to_string(), to.to_string());
        match shaped_link_score(db, link_id, shape.clone(), model, project).clone() {
            ShapedLinkScore::Unscoreable(warning) => {
                // GH #780: a `PartialEquationError` for this shape makes the
                // whole `(from, to)` edge unscoreable. The query returned
                // the one loud `Warning` as a fact; record the edge so loop
                // scores traversing it are DROPPED (the #758 contract)
                // instead of referencing the never-emitted link-score name
                // and degrading to warned constant-0 stubs. Recording at
                // EDGE (not per-shape-name) granularity is the soundest
                // implementable rule: a loop hop through this edge resolves
                // (`loop_link_score_ref`) to ONE shape's name, and if that
                // is the doomed shape the loop would stub; dropping the loop
                // is conservative but never silently wrong, matching the
                // dim-incompatible and broadcast-reduce unscoreable classes.
                // Since any doomed shape dooms the edge, `break` once we see
                // one (the remaining shapes' warnings would be redundant
                // noise about the same already-recorded edge); the insert
                // gates the warning so a re-visit by the pinned-loop pass
                // stays silent. Discard any earlier shape's already-pushed
                // var for this edge (`vars_start`): the edge's loops are
                // dropped, so a surviving sibling-shape score would be an
                // orphan -- matching the disjoint / scalar-to-arrayed
                // siblings, which discard everything on doom.
                if warnings
                    .unscoreable_edges
                    .insert((from.to_string(), to.to_string()))
                {
                    warnings.diagnostics.push(*warning);
                }
                vars.truncate(vars_start);
                break;
            }
            ShapedLinkScore::NoVariable => {
                // Benign structural skip (unreconstructible target /
                // composite-less module link); not an unscoreable edge.
                continue;
            }
            ShapedLinkScore::Scored { var: lsv, helpers } => {
                let mut lsv = *lsv;
                // Set the canonical name and dimensions per Phase 3 Task 4/5.
                lsv.name = crate::ltm_augment::link_score_var_name(from, to, &shape);
                vars.extend(helpers);
                // Every shape takes the target's dimensions: for FixedIndex
                // each per-element link score is scalar when the target is
                // scalar and arrayed when the target is arrayed; Bare (and
                // the rare conservative-slice Wildcard/DynamicIndex) inherit
                // the target's dims via the same compatibility rule.
                // link_score_dimensions already implements this for every
                // case, so one assignment suffices.
                lsv.dimensions = target_dims.clone();
                // Keep the equation's dimensionality in lockstep with the
                // `dimensions` field that layout sizing keys off of. The
                // shaped fn returns a `Scalar`/`ApplyToAll` equation tagged
                // with the *target's own* dimension names, which equal
                // `target_dims` for every compatible-dimension edge; for the
                // (rare) incompatible-dimension arrayed-target edge,
                // link_score_dimensions returns empty, so we collapse the
                // equation to scalar here -- matching the pre-existing
                // behavior where such edges produced a scalar link score.
                lsv.equation = retarget_ltm_equation_dims(lsv.equation, &target_dims);
                // A non-`Bare` shape carries a partial that the (from, to)-
                // keyed salsa compilation path (`compile_ltm_var_fragment` ->
                // `shaped_link_score(.., Bare)`) cannot
                // reproduce: a
                // `Wildcard`/`DynamicIndex` reference into a scalar target
                // would have its whole subscript wrapped in `PREVIOUS()` and
                // the ceteris-paribus numerator zeroed. Force `assemble_module`
                // to compile this var's equation verbatim. (For `Bare`, the
                // salsa-cached path is correct and keeps incrementality;
                // `FixedIndex` carries an element subscript on the name and is
                // already routed directly by the bracket check, but flagging
                // it too is harmless.)
                lsv.compile_directly = !matches!(shape, RefShape::Bare);
                vars.push(lsv);
            }
        }
    }
}

/// Emit the per-(row, FULL-target-element) scalar link scores for the
/// `Direct` `PerElement` reference sites of one `(from, to)` edge (GH #525,
/// T6 of the shape-expressiveness design).
///
/// For every site (a distinct per-axis access vector, e.g.
/// `[Iterated(region), Pinned(young)]` for `pop[Region, young]`) and every
/// FULL target element `e`, the row is a *function of `e`*: project `e`
/// onto the `Iterated` axes (slot-remapped for a positionally-mapped pair)
/// and fill the `Pinned` axes with their literals
/// ([`crate::ltm_augment::per_element_row_for_target`], the single row
/// derivation shared with the equation builder). The variable is the
/// scalar `$⁚ltm⁚link_score⁚{from}[{row}]→{to}[{e}]` -- the EXISTING
/// per-(row, slot) grammar `try_cross_dimensional_link_scores`'s
/// partial-reduce arm established, which `loop_link_score_ref` and
/// discovery's `parse_link_offsets` already resolve; `e` is always the
/// full target element (never a partial to-subscript, which no resolver
/// matches). When the `Iterated` dims equal `to`'s dims this is 1:1
/// rows-to-slots; in the BROADCAST case (`Iterated` dims a strict subset
/// of `to`'s, `aux[D1,D2] = arr[D1,lit] * ...`) one row feeds every `e` it
/// projects from, mirroring `agg_name_for_target`'s projection.
///
/// The equation is the per-target-element changed-first partial built by
/// [`crate::ltm_augment::generate_per_element_link_equation`]: the live
/// reference rewritten to the real `{from}[{row}]` subscript, every other
/// source occurrence pinned-and-frozen, other arrayed deps element-pinned.
/// A site recorded inside an `Ast::Arrayed` slot (`target_element` is
/// `Some`) emits only for that element; A2A sites emit for every `e`.
///
/// A row that fails to derive (a mid-edit mapping inconsistency) or an
/// equation builder failure degrades LOUDLY (GH #780): one
/// [`emit_ltm_partial_equation_warning`] naming the first doomed
/// `(row, e)`, the `(from, to)` edge recorded in `unscoreable_edges`
/// (dropping dependent loop scores), NO per-(row, e) variable emitted for
/// the edge (the collect-local vars are discarded), and `true` returned so
/// the caller skips/discards its own emission for the edge. Edge-level
/// recording for the same reason as `iterated_feeder_row_scores`: the drop
/// machinery matches stripped `(from, to)` pairs, so per-(row, e)
/// granularity is not implementable, and a partial emission would leave
/// the doomed instances' loops as warned constant-0 stubs.
#[allow(clippy::too_many_arguments)] // threads salsa keys + emission context
fn emit_per_element_link_scores(
    db: &dyn Db,
    from: &str,
    to: &str,
    sites: &[(Vec<crate::ltm_agg::AxisRead>, Option<String>)],
    model: SourceModel,
    project: SourceProject,
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) -> bool {
    use simlin_base::ast::Ast;
    use simlin_base::common::{Canonical, Ident};

    /// One target element's equation parts: (body text, full dep set, the
    /// arrayed deps to element-pin with their declared dimensions).
    type ElemEqnParts = (
        simlin_base::ast::Expr0,
        IdentSet<Ident<Canonical>>,
        Vec<(Ident<Canonical>, Vec<simlin_base::dimensions::Dimension>)>,
    );

    let Some(from_dims) = endpoint_dimensions(db, model, project, from) else {
        return false;
    };
    let from_dims = &from_dims;
    let Some(to_dims) = endpoint_dimensions(db, model, project, to) else {
        return false;
    };
    if from_dims.is_empty() || to_dims.is_empty() {
        // A `PerElement` site requires an arrayed source and an iterated
        // target equation; scalar endpoints mean a stale classification.
        return false;
    }
    let Some(to_var) = lowered_variable_by_name(db, model, project, to) else {
        return false;
    };
    let Some(ast) = to_var.ast() else {
        return false;
    };
    let target_ast_dims: &[simlin_base::dimensions::Dimension] = match ast {
        Ast::Scalar(_) => &[],
        Ast::ApplyToAll(dims, _) | Ast::Arrayed(dims, _, _, _) => dims,
    };
    let target_iterated_dims: Vec<String> = target_ast_dims
        .iter()
        .map(|d| d.name().to_string())
        .collect();
    // GH #910: resolved once for the whole target -- see `WithLookupSlotRefs`.
    let slot_refs = crate::ltm_augment::WithLookupSlotRefs::new(&to_var, target_ast_dims);
    let dim_ctx = project_dimensions_context(db, project);

    // The target's per-occurrence access-shape IR the ceteris-paribus wrap
    // consumes (the single classifier family).
    let ref_sites = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let to_occurrences: &[crate::db::ltm_ir::OccurrenceSite] = ref_sites
        .occurrences
        .get(to)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let slot_map = ArrayedSlotMap::new(ast);
    // Group the target's occurrences by slot ONCE (see `SlotOccurrences`):
    // the per-element loops below index it per slot instead of rescanning
    // the whole stream, which was quadratic in the element count.
    let slot_occurrences = crate::ltm_augment::SlotOccurrences::new(to_occurrences);

    // Arrayed deps get element-pinned in the scalar per-element equation, each
    // over its OWN declared dimensions (mirroring
    // `try_scalar_to_arrayed_link_scores`); the source itself is excluded --
    // its occurrences are pinned per-row by the wrap's own row lowering.
    let pinnable_deps =
        |deps: &IdentSet<Ident<Canonical>>,
         tables: &std::collections::BTreeSet<Ident<Canonical>>| {
            pinnable_arrayed_deps(db, model, project, deps, tables, |d| d.as_str() != from)
        };

    let to_dim_element_lists: Vec<Vec<String>> = to_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let elements = cartesian_subscripts(&to_dim_element_lists);

    // Per target element: the body text + dep sets (shared for A2A,
    // per-slot for Arrayed -- mirroring `try_scalar_to_arrayed_link_scores`).
    let a2a_parts: Option<ElemEqnParts> = if let Ast::ApplyToAll(_, expr) = ast {
        let eqn = simlin_base::ast::expr2_to_expr0(expr);
        let class = crate::variable::classify_dependencies(ast, target_ast_dims, None);
        let deps = class.names();
        let pinnable = pinnable_deps(&deps, &class.referenced_tables);
        Some((eqn, deps, pinnable))
    } else {
        None
    };

    // A target that REPEATS a dimension (`target[D,D]`) is not projectable by
    // this emitter, so decline the edge rather than emit a wrong row. Every row
    // derivation it reaches -- `per_element_row_for_target` and
    // `pin_dimension_name_indices` -- is asked its question as a dimension NAME
    // (that is what an `AxisRead::Iterated` and a dimension-name index carry), and
    // two axes sharing one name have two different coordinates. The simulation
    // resolves such an index to the FIRST matching axis; a partial that guesses
    // otherwise compiles and reads the other row, which is the failure this whole
    // area keeps producing (P2-1, and GH #986 before it). The SCALAR-source and
    // AGG emitters do not go through those derivations -- they project
    // positionally via `dep_element_pins` -- and are unaffected
    // (`repeated_target_dimension_reads_the_first_axis`).
    if to_dims.len()
        != to_dims
            .iter()
            .map(|d| d.canonical_name())
            .collect::<IdentSet<_>>()
            .len()
    {
        if warnings
            .unscoreable_edges
            .insert((from.to_string(), to.to_string()))
        {
            emit_repeated_target_dimension_warning(warnings, from, to);
        }
        return true;
    }

    // Name-level dedup: two sites can in principle derive the same
    // (row, e) name; first emission wins (matching the per-shape pass's
    // name-dedup convention). Vars collect locally and commit only if no
    // (row, e) dooms (GH #780; see the fn doc).
    let mut emitted: HashSet<String> = HashSet::new();
    let mut edge_vars: Vec<LtmSyntheticVar> = Vec::new();

    for element in &elements {
        // The projection data `e` supplies: target dim (canonical) ->
        // (element name, index within that dim's element list).
        if element.split(',').count() != to_dims.len() {
            continue;
        }
        let target_elem_by_dim = target_elem_by_dim_for(&to_dims, &to_dim_element_lists, element);
        let qualified_element = crate::ltm_augment::qualify_element_csv(element, &to_dims);
        // GH #910: the partials below re-evaluate this element's RAW equation
        // while the guard form ratios them against `Δto[e]` -- which is
        // gf-applied. Feed each through this element's own table (`None` for a
        // gf-less element, matching `apply_implicit_with_lookup`).
        let gf_table_ref = slot_refs.for_element(
            &simlin_base::common::CanonicalElementName::from_raw(element),
        );

        // Per-slot body text / deps for an `Ast::Arrayed` target.
        let slot_parts: Option<ElemEqnParts> = match ast {
            Ast::Arrayed(_, per_elem, default_expr, _) => {
                let canonical_elem = simlin_base::common::CanonicalElementName::from_raw(element);
                let slot = per_elem.get(&canonical_elem).or(default_expr.as_ref());
                match slot {
                    Some(expr) => {
                        let eqn = simlin_base::ast::expr2_to_expr0(expr);
                        let class = crate::variable::classify_dependencies(
                            &Ast::Scalar(expr.clone()),
                            target_ast_dims,
                            None,
                        );
                        let deps = class.names();
                        let pinnable = pinnable_deps(&deps, &class.referenced_tables);
                        Some((eqn, deps, pinnable))
                    }
                    // No slot, no default: a hole -- this element has no
                    // equation, so the site cannot occur in it; skip.
                    None => None,
                }
            }
            _ => None,
        };
        let Some((body_eqn, deps, pinnable)) = a2a_parts.as_ref().or(slot_parts.as_ref()) else {
            continue;
        };
        // Each arrayed dep pinned over ITS OWN declared dimensions, projected
        // off this target element (GH #974).
        let to_sub = crate::ltm_augment::dep_element_pins(
            pinnable,
            &to_dims,
            &target_element_parts(&to_dims, element),
            dim_ctx,
        );

        for (axes, site_target_element) in sites {
            // A site inside an `Ast::Arrayed` slot contributes only to its
            // own element's score.
            if let Some(te) = site_target_element
                && te != element
            {
                continue;
            }
            let Some(row_parts) =
                crate::ltm_augment::per_element_row_for_target(axes, &target_elem_by_dim, dim_ctx)
            else {
                // A mid-edit mapping inconsistency: the classified site's
                // row is underivable for this element. Loud edge doom
                // (GH #780; see the fn doc).
                let name = format!(
                    "$\u{205A}ltm\u{205A}link_score\u{205A}{from}[?]\u{2192}{to}[{element}]"
                );
                // Warn only on first recording (#758 convention): a
                // pinned-pass re-visit re-dooms deterministically and must
                // stay silent.
                if warnings
                    .unscoreable_edges
                    .insert((from.to_string(), to.to_string()))
                {
                    emit_ltm_partial_equation_warning(
                        warnings,
                        &name,
                        &crate::ltm_augment::PartialEquationError::new(
                            &simlin_base::ast::print_eqn(body_eqn),
                        ),
                    );
                }
                return true;
            };
            let row = row_parts.join(",");
            let name = format!(
                "$\u{205A}ltm\u{205A}link_score\u{205A}{from}[{row}]\u{2192}{to}[{element}]"
            );
            if !emitted.insert(name.clone()) {
                continue;
            }
            let occ = slot_occurrences.for_slot(slot_map.slot_for(element));
            match crate::ltm_augment::generate_per_element_link_equation(
                from,
                to,
                axes,
                &row_parts,
                &qualified_element,
                body_eqn,
                deps,
                &to_sub,
                from_dims,
                &target_elem_by_dim,
                &to_dims,
                &target_element_parts(&to_dims, element),
                &target_iterated_dims,
                dim_ctx,
                gf_table_ref.as_deref(),
                &occ,
            ) {
                Ok(equation) => {
                    // Same completeness check as the scalar-to-element emitter
                    // (see its COMPLETENESS comment): a surviving dimension-name
                    // index cannot lower, and it becomes a `PREVIOUS`-capture
                    // helper that dies while THIS score still compiles.
                    let arm = LtmArm::new(equation);
                    if let Some(offender) = arm.expr.as_deref().and_then(|expr| {
                        crate::ltm_augment::unresolvable_dimension_index(expr, dim_ctx)
                    }) {
                        let err = crate::ltm_augment::PartialEquationError::unprojectable_dep(
                            &offender, element,
                        );
                        if warnings
                            .unscoreable_edges
                            .insert((from.to_string(), to.to_string()))
                        {
                            emit_ltm_partial_equation_warning(warnings, &name, &err);
                        }
                        return true;
                    }
                    edge_vars.push(LtmSyntheticVar {
                        name,
                        equation: LtmEquation::Scalar(arm),
                        dimensions: vec![], // scalar -- one variable per (row, element)
                        // bracketed name -> routed direct by `assemble_module`.
                        compile_directly: false,
                    })
                }
                Err(err) => {
                    // One doomed (row, e) dooms the edge (GH #780; fn doc);
                    // warn only on first recording (#758 convention).
                    if warnings
                        .unscoreable_edges
                        .insert((from.to_string(), to.to_string()))
                    {
                        emit_ltm_partial_equation_warning(warnings, &name, &err);
                    }
                    return true;
                }
            }
        }
    }
    vars.extend(edge_vars);
    false
}

/// Build the owned inputs for a [`crate::ltm_augment::ReducerBodyCtx`]:
/// for every model variable a reducer body references, its membership in
/// the freeze set (`model_deps`) and -- when arrayed -- its declared
/// dimension count (`arrayed_dep_dims`, the row-pinning gate). Identifiers
/// in the body that are not model variables (dimension/element names in
/// subscripts) are excluded, so the body partial leaves them live; the clock
/// is not an identifier at all but a builtin, frozen by
/// `ltm_augment::is_time_dependent_builtin`'s rule (GH #1016), matching
/// `build_partial_equation_shaped`'s convention.
fn reducer_body_ctx_parts(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    model: SourceModel,
    project: SourceProject,
    body: &simlin_base::ast::Expr0,
) -> (HashMap<String, usize>, HashSet<String>) {
    let mut arrayed_dep_dims: HashMap<String, usize> = HashMap::new();
    let mut model_deps: HashSet<String> = HashSet::new();
    for ident in crate::ltm_augment::expr_reference_idents(body) {
        if source_vars.contains_key(&ident) {
            model_deps.insert(ident.clone());
            if let Some(dims) = endpoint_dimensions(db, model, project, &ident)
                && !dims.is_empty()
            {
                arrayed_dep_dims.insert(ident, dims.len());
            }
        }
    }
    (arrayed_dep_dims, model_deps)
}

/// Emit the per-`(row, slot)` link scores for an ITERATED-DIM PROJECTION
/// FEEDER `from` of a hoisted reducer (GH #767 / T5 of the
/// shape-expressiveness design): `frac` in
/// `growth[D1] = SUM(matrix[D1,*] * frac[D1])`. The rows come from
/// `read_slice_rows` over the FEEDER'S OWN all-`Iterated` slice -- 1:1
/// with the agg's result slots by the I1 acceptance -- and each row's
/// equation is the per-slot changed-last partial
/// ([`crate::ltm_augment::generate_iterated_feeder_to_agg_equation`]).
/// Names follow the existing per-`(row, slot)` grammar
/// (`$⁚ltm⁚link_score⁚{from}[{row}]→{agg}[{slot}]`), which
/// `loop_link_score_ref` and discovery's `parse_link_offsets` already
/// resolve.
///
/// Shared by the synthetic half (`emit_source_to_agg_link_scores`, where
/// `agg` is a `$⁚ltm⁚agg⁚{n}` aux) and the variable-backed branch of
/// `try_cross_dimensional_link_scores` (where `agg.name == to`). `None`
/// when `read_slice_rows` declines (a stale slice invariant) -- the caller
/// keeps its conservative fallback rather than emitting mis-slotted
/// scores.
///
/// A per-row generator failure (the GH #743 `UnfreezablePartial` machinery,
/// e.g. a feeder occurrence that cannot be frozen) dooms
/// the WHOLE `(from, agg)` edge (GH #780): one loud warning naming the
/// first doomed row, the edge recorded in `unscoreable_edges` (keyed
/// `(from, agg.name)` -- exactly how a loop's links spell the hop, which
/// `traverses_unscoreable` strips to), and `Some(vec![])` returned so NO
/// per-row score is emitted. Edge-level (not per-row) recording is forced
/// by the drop machinery's granularity: `traverses_unscoreable` matches
/// stripped `(from, to)` pairs, so loops through still-derivable rows
/// cannot be kept once any row's name is missing -- and a partial emission
/// would leave the doomed rows' loops as warned constant-0 stubs, the
/// exact #758-contract violation. Conservative, never silently wrong --
/// the same reasoning as the per-shape edge-granularity decision in
/// `emit_per_shape_link_scores`.
#[allow(clippy::too_many_arguments)] // threads salsa keys + emission context
fn iterated_feeder_row_scores(
    db: &dyn Db,
    project: SourceProject,
    from: &str,
    from_dims: &[simlin_base::dimensions::Dimension],
    agg: &crate::ltm_agg::AggNode,
    warnings: &mut LtmWarnings,
    // The implicit WITH-LOOKUP wrap for the agg's owner (GH #910). Always
    // `None` for a synthetic `$⁚ltm⁚agg⁚{n}` (a synthetic agg carries no gf);
    // `Some` only when `agg.name == to` and `to` is a with-lookup variable.
    owner_gf_ref: Option<&str>,
) -> Option<Vec<LtmSyntheticVar>> {
    let slice = agg.source_read_slice(from);
    let dim_element_lists: Vec<Vec<String>> = from_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let rows = read_slice_rows(
        slice,
        &dim_element_lists,
        project_dimensions_context(db, project),
    )?;
    // The slot axes' canonical dim names, in order -- the feeder's own axis
    // dims (acceptance guarantees they equal the canonical Iterated target
    // dims, unmapped).
    let iterated_dims: Vec<String> = slice
        .iter()
        .filter_map(|ax| match ax {
            crate::ltm_agg::AxisRead::Iterated { dim, .. } => Some(dim.clone()),
            _ => None,
        })
        .collect();
    let reducer_expr = agg.reducer_expr0();
    let mut vars = Vec::with_capacity(rows.len());
    for ReadSliceRow { row, slot, .. } in &rows {
        // Names keep the bare element form (the user-facing / discovery-
        // parsed identity); equation text uses the qualified `dim·element`
        // form (direct LoadPrev, no helper auxes) -- exactly as the other
        // per-row emitters.
        let name = format!(
            "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
            from, row, agg.name, slot
        );
        // The feeder's axes ARE the slot axes, so qualification against
        // `from_dims` is the slot's own qualification too.
        let qualified_slot = crate::ltm_augment::qualify_element_csv(slot, from_dims);
        let slot_parts: Vec<String> = qualified_slot.split(',').map(str::to_string).collect();
        match crate::ltm_augment::generate_iterated_feeder_to_agg_equation(
            from,
            &agg.name,
            &reducer_expr,
            &iterated_dims,
            &slot_parts,
            owner_gf_ref,
        ) {
            Ok(equation) => vars.push(LtmSyntheticVar {
                name,
                equation: LtmEquation::scalar(equation),
                dimensions: vec![], // scalar -- one variable per read row
                // bracketed name -> routed direct by `assemble_module`.
                compile_directly: false,
            }),
            Err(err) => {
                // GH #780: one doomed row dooms the whole edge (see the fn
                // doc). Record + warn-on-first-insert (#758 convention; a
                // pinned-pass re-visit stays silent), drop every row's score.
                if warnings
                    .unscoreable_edges
                    .insert((from.to_string(), agg.name.clone()))
                {
                    emit_ltm_partial_equation_warning(warnings, &name, &err);
                }
                return Some(vec![]);
            }
        }
    }
    Some(vars)
}

/// Emit the `source[<read row>] → agg` link-score half: one scalar
/// `$⁚ltm⁚link_score⁚{from}[<row>]→{agg}` (when the agg is scalar) or
/// `$⁚ltm⁚link_score⁚{from}[<row>]→{agg}[<slot>]` (when the agg is arrayed
/// over its `result_dims` -- the partial-reduce shape that mirrors
/// `try_cross_dimensional_link_scores`'s `{from}[{d1,d2}]→{to}[{d1}]`) per
/// source *read row* -- not every source element. For a whole-extent
/// reducer that's all of `from`'s elements; for a sliced reducer
/// (`SUM(pop[NYC,*])`, `read_slice = [Pinned(nyc), Reduced]`) it's only
/// the rows the slice reads (here, the `pop[nyc,*]` slice), so the unread
/// rows get *no* link score rather than a nonzero garbage one. Each row's
/// `coreduced` set (the rows mapping to the same agg slot -- the
/// `from`-slice combined for that slot) is the `all_elements` for the
/// MEAN divisor / nonlinear expansion. The agg's *own* equation is exactly
/// the reducer call (no surrounding arithmetic), but its argument may
/// apply a coefficient to `from`, so the SUM/MEAN row partial is built
/// from the reducer BODY via a `ReducerBodyCtx` (GH #744) rather than the
/// bare-source algebraic shortcut.
///
/// A *scalar* `from` is the GH #737 scalar-feeder case (`scale` in
/// `SUM(pop[*] * scale)`): there are no read rows, the element graph emits
/// `scale → agg` (or `scale → agg[<slot>]` per result slot for an arrayed
/// agg), and the loop builder's element-level path traverses that hop. One
/// Bare-named link score `$⁚ltm⁚link_score⁚{from}→{agg}` is emitted --
/// shaped over `result_dims` for an arrayed agg, so a loop visiting one
/// slot references it as `"{name}"[<slot>]` -- with the changed-last
/// equation from `generate_scalar_feeder_to_agg_equation` (the changed-first
/// partial would need a lagged whole-array read, which doesn't compile; see
/// that function's doc).
#[allow(clippy::too_many_arguments)] // threads salsa keys + emission context
pub(super) fn emit_source_to_agg_link_scores(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    from: &str,
    agg: &crate::ltm_agg::AggNode,
    model: SourceModel,
    project: SourceProject,
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) {
    let Some(from_dims) = endpoint_dimensions(db, model, project, from) else {
        return;
    };
    let from_dims = &from_dims;
    if from_dims.is_empty() {
        // An element-bound helper is scalar storage with an edge at ONE
        // element of its parent; the feeder score below is dimensioned over
        // the agg's result slots and would score every one of them. No
        // emitter scores a helper feeder (the same as every other arm).
        if model_variable_by_name(db, model, from.to_string()).is_none() {
            return;
        }
        // GH #737: a scalar feeder of the hoisted reducer. The per-read-row
        // machinery below is meaningless for a scalar source; emit the single
        // Bare-named score (dimensioned over `result_dims` when the agg is
        // arrayed) built on the changed-last attribution instead.
        let name = format!(
            "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}",
            from, agg.name
        );
        let text = crate::ltm_augment::generate_scalar_feeder_to_agg_equation(
            from,
            &agg.name,
            &agg.reducer_expr0(),
            // A synthetic `$⁚ltm⁚agg⁚{n}` aux carries no graphical function,
            // so there is no implicit WITH-LOOKUP application to compose
            // (GH #910). Every caller of this emitter filters to synthetic
            // aggs; a variable-backed agg's feeder halves are emitted by
            // `try_cross_dimensional_link_scores` / `try_scalar_to_arrayed_link_scores`,
            // which resolve the owner's wrap.
            None,
        );
        let equation = if agg.result_dims.is_empty() {
            LtmEquation::scalar(text)
        } else {
            // An arrayed agg's feeder score is per-slot: the agg's own
            // reducer is already ApplyToAll-compatible over `result_dims`
            // (it is the agg aux's own equation shape), and the bare
            // agg/feeder references resolve same-element / broadcast
            // respectively in A2A context.
            LtmEquation::apply_to_all(agg.result_dims.clone(), text)
        };
        vars.push(LtmSyntheticVar {
            name,
            equation,
            dimensions: agg.result_dims.clone(),
            // agg-named target -> routed direct by the synthetic-agg
            // check in compile_ltm_synthetic_fragment.
            compile_directly: false,
        });
        return;
    }
    // GH #767 (T5): an arrayed ITERATED-DIM projection feeder of the
    // hoisted reducer (`frac` in `1 + SUM(matrix[D1,*] * frac[D1])`). The
    // per-read-row changed-FIRST machinery below builds the body partial
    // around the LIVE source's co-reduced rows, which is the co-source's
    // attribution -- a feeder's per-slot delta spans the whole co-reduced
    // slice, so its half uses the per-row changed-last equations instead
    // (the arrayed generalization of the scalar-feeder convention above).
    // A `None` from the row derivation (stale slice invariant) falls
    // through to the per-read-row machinery's own conservative fallback.
    if agg.source_is_projection_feeder(from)
        && let Some(feeder_vars) = iterated_feeder_row_scores(
            db, project, from, from_dims, agg, warnings,
            // Synthetic agg: no graphical function to compose (GH #910).
            None,
        )
    {
        vars.extend(feeder_vars);
        return;
    }
    // The reducer kind / name / body come straight off the aggregate node
    // (GH #983): the classified builtin, never a print of `reducer_key`
    // re-parsed and re-lowered against a fresh scope. That round trip had two
    // fallible steps that returned early and silently zeroed the agg's loop
    // score, and it forced the emitter to rebuild the equation SHAPE by hand
    // (an arrayed agg reconstructed as an `ApplyToAll` over `result_dims`,
    // since `matrix[d1,*]` as a scalar equation is a type error). Reading the
    // classified builtin removes both hazards -- there is no shape to rebuild.
    let Some(classified) = crate::ltm_augment::classify_reducer_in_builtin(
        &agg.reducer,
        from,
        /* is_top_level = */ true,
    ) else {
        return;
    };
    if classified.kind == crate::ltm_augment::ReducerKind::Constant {
        return;
    }
    // The body-aware partial context (GH #744). The agg's own equation is
    // exactly the reducer call (`classified.is_bare` is true by
    // construction), but its ARGUMENT may apply a coefficient to `from`
    // (`SUM(pop[*] * (1 - weight[*]))` w.r.t. `weight` has the
    // sign-flipping coefficient `-pop[e]`); the body context lets the
    // Linear arm build the true changed-first row partial instead of
    // asserting ∂agg/∂from[e] = 1.
    let (arrayed_dep_dims, model_deps) =
        reducer_body_ctx_parts(db, source_vars, model, project, &classified.body);
    let row_dim_names: Vec<String> = from_dims.iter().map(|d| d.name().to_string()).collect();
    let body_ctx = crate::ltm_augment::ReducerBodyCtx {
        body: &classified.body,
        live_source: from,
        arrayed_dep_dims: &arrayed_dep_dims,
        model_deps: &model_deps,
        row_dim_names: &row_dim_names,
        dims_ctx: Some(project_dimensions_context(db, project)),
        // The live source's accepted slice: resolves a mismatched-arity
        // feeder dep's index at the Iterated axis position -- sound and
        // LOAD-BEARING for a repeated-dim co-source like `matrix[D1,D1]`
        // read as `SUM(matrix[*, D1] * frac[D1])` (slice `[Reduced,
        // Iterated]`, result_dims `[D1]`: still minted, the GH #767 live
        // shape); see `resolve_mismatched_index_position`. Only the
        // DOUBLY-Iterated case (result_dims repeated) is declined at agg
        // minting (GH #778/#785) and never reaches here.
        live_read_slice: Some(agg.source_read_slice(from)),
    };
    let dim_element_lists: Vec<Vec<String>> = from_dims
        .iter()
        .map(crate::ltm_augment::dimension_element_names)
        .collect();
    let dim_ctx = project_dimensions_context(db, project);
    if agg.array_valued_rank {
        let rank_read_slice = agg.source_read_slice(from);
        let rows: Vec<ReadSliceRowParts> =
            read_slice_row_parts(rank_read_slice, &dim_element_lists, dim_ctx).unwrap_or_else(
                || {
                    crate::ltm_agg::cartesian_element_parts(&dim_element_lists)
                        .into_iter()
                        .map(|row_parts| ReadSliceRowParts {
                            row_parts,
                            slot_parts: Vec::new(),
                        })
                        .collect()
                },
            );

        let has_reduced_rank_axis = rank_read_slice
            .iter()
            .any(|axis| matches!(axis, crate::ltm_agg::AxisRead::Reduced { .. }));
        // Whole-view RANK compares against every source row. Mixed
        // context/ranked RANK (`matrix[Region,*]`) compares only rows sharing
        // the same iterated context slot.
        let all_rank_rows: Vec<String> = rows.iter().map(|row| row.row_parts.join(",")).collect();
        let mut rank_rows_by_iterated_slot: HashMap<Vec<String>, Vec<String>> = HashMap::new();
        if has_reduced_rank_axis {
            for row in &rows {
                rank_rows_by_iterated_slot
                    .entry(row.slot_parts.clone())
                    .or_default()
                    .push(row.row_parts.join(","));
            }
        }

        let rank_dims: Vec<simlin_base::dimensions::Dimension> = agg
            .result_dims
            .iter()
            .filter_map(|dim| {
                dim_ctx
                    .get(&simlin_base::common::CanonicalDimensionName::from_raw(dim))
                    .cloned()
            })
            .collect();
        if rank_dims.len() != agg.result_dims.len() {
            return;
        }
        let rank_dim_element_lists: Vec<Vec<String>> = rank_dims
            .iter()
            .map(crate::ltm_augment::dimension_element_names)
            .collect();
        let fallback_slots = crate::ltm_agg::cartesian_element_parts(&rank_dim_element_lists);

        for ReadSliceRowParts {
            row_parts,
            slot_parts,
        } in &rows
        {
            let row = row_parts.join(",");
            let qualified_row = crate::ltm_augment::qualify_element_csv(&row, from_dims);
            let rank_coreduced_rows = if has_reduced_rank_axis {
                &rank_rows_by_iterated_slot[slot_parts]
            } else {
                &all_rank_rows
            };
            let qualified_coreduced: Vec<String> = rank_coreduced_rows
                .iter()
                .map(|e| crate::ltm_augment::qualify_element_csv(e, from_dims))
                .collect();
            let rank_slots = crate::ltm_agg::rank_output_slot_parts_for_row(
                rank_read_slice,
                &rank_dim_element_lists,
                slot_parts,
            )
            .unwrap_or_else(|| fallback_slots.clone());

            for slot_parts in &rank_slots {
                let slot = slot_parts.join(",");
                let (var_name, equation) = if slot.is_empty() {
                    (
                        format!(
                            "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}",
                            from, row, agg.name
                        ),
                        crate::ltm_augment::generate_element_to_scalar_equation(
                            from,
                            &agg.name,
                            &qualified_row,
                            &qualified_coreduced,
                            &classified.kind,
                            classified.name,
                            classified.is_bare,
                            Some(&body_ctx),
                            // Synthetic agg: no graphical function (GH #910).
                            None,
                        ),
                    )
                } else {
                    (
                        format!(
                            "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
                            from, row, agg.name, slot
                        ),
                        crate::ltm_augment::generate_element_to_reduced_equation(
                            from,
                            &agg.name,
                            &qualified_row,
                            &crate::ltm_augment::qualify_element_csv(&slot, &rank_dims),
                            &qualified_coreduced,
                            &classified.kind,
                            classified.name,
                            classified.is_bare,
                            Some(&body_ctx),
                            // Synthetic agg: no graphical function (GH #910).
                            None,
                        ),
                    )
                };
                vars.push(LtmSyntheticVar {
                    name: var_name,
                    equation: LtmEquation::scalar(equation),
                    dimensions: vec![],
                    compile_directly: false,
                });
            }
        }
        return;
    }
    // The read rows: only the slice the reducer reads -- `from`'s OWN
    // (per-source) slice -- each row paired with its (possibly
    // mapping-remapped, GH #534) agg slot. If the slice doesn't line up
    // with `from`'s axes (shouldn't happen for a hoisted agg whose
    // `sources` include `from`; a non-source's empty slice trips the same
    // arity guard), fall back to all elements / scalar agg.
    let rows: Vec<ReadSliceRow> =
        read_slice_rows(agg.source_read_slice(from), &dim_element_lists, dim_ctx).unwrap_or_else(
            || {
                let all = cartesian_subscripts(&dim_element_lists);
                all.iter()
                    .map(|r| ReadSliceRow {
                        row: r.clone(),
                        slot: String::new(),
                        coreduced: all.clone(),
                    })
                    .collect()
            },
        );
    for ReadSliceRow {
        row,
        slot,
        coreduced,
    } in &rows
    {
        // Equation text uses qualified `dim·element` references (direct
        // LoadPrev, no helper auxes); names keep the bare element form.
        let qualified_row = crate::ltm_augment::qualify_element_csv(row, from_dims);
        let qualified_coreduced: Vec<String> = coreduced
            .iter()
            .map(|e| crate::ltm_augment::qualify_element_csv(e, from_dims))
            .collect();
        let (var_name, equation) = if slot.is_empty() {
            (
                format!(
                    "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}",
                    from, row, agg.name
                ),
                crate::ltm_augment::generate_element_to_scalar_equation(
                    from,
                    &agg.name,
                    &qualified_row,
                    &qualified_coreduced,
                    &classified.kind,
                    classified.name,
                    classified.is_bare,
                    Some(&body_ctx),
                    // Synthetic agg: no graphical function (GH #910).
                    None,
                ),
            )
        } else {
            (
                format!(
                    "$\u{205A}ltm\u{205A}link_score\u{205A}{}[{}]\u{2192}{}[{}]",
                    from, row, agg.name, slot
                ),
                crate::ltm_augment::generate_element_to_reduced_equation(
                    from,
                    &agg.name,
                    &qualified_row,
                    slot,
                    &qualified_coreduced,
                    &classified.kind,
                    classified.name,
                    classified.is_bare,
                    Some(&body_ctx),
                    // Synthetic agg: no graphical function (GH #910).
                    None,
                ),
            )
        };
        vars.push(LtmSyntheticVar {
            name: var_name,
            equation: LtmEquation::scalar(equation),
            dimensions: vec![],
            // bracketed name (+ subscripted synthetic agg) -> routed direct.
            compile_directly: false,
        });
    }
}

/// Emit the `agg → to` link-score half: the partial of `to`'s equation
/// w.r.t. `agg` held live, with every hoisted reducer subexpression in
/// `to` first substituted by its agg name (so `agg` appears live where
/// `SUM(...)` was, and any other hoisted reducers end up as
/// `PREVIOUS(agg_j)`). For an arrayed `to` this is one scalar
/// `$⁚ltm⁚link_score⁚{agg}→{to}[{e}]` per target element (mirroring the
/// scalar→arrayed convention from `try_scalar_to_arrayed_link_scores`);
/// for a scalar `to` it is a single `$⁚ltm⁚link_score⁚{agg}→{to}`. When the
/// agg is itself arrayed over its `result_dims` (a partial-reduce
/// sub-expression like `x[D1] = ... + SUM(matrix[D1,*])`), the agg side of
/// the name carries the target element's projection onto `result_dims`
/// (`{agg}[{d1}]→{to}[{e}]`), and the agg reference in the per-slot
/// equation is element-pinned to the same slot.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_agg_to_target_link_scores(
    db: &dyn Db,
    agg_nodes: &crate::ltm_agg::AggNodesResult,
    agg: &crate::ltm_agg::AggNode,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) {
    // GH #780: a `PartialEquationError` from any of this half's generators
    // dooms the whole `(agg, to)` edge -- a loop hop through it spells
    // `(agg.name, to)` (the form `traverses_unscoreable` strips to), so a
    // missing per-element name would stub the loop to a warned constant 0.
    // Each doom site below warns, inserts the edge, and returns WITHOUT
    // committing any of the edge's already-built per-element vars (the
    // collect-local `edge_vars` pattern), keeping the #758 contract: one
    // loud warning, no link-score variable for the edge, dependent loops
    // dropped. See `iterated_feeder_row_scores`' doc for why recording is
    // edge-level, not per-element.
    //
    // The per-element-owner decline (GH #792) is consulted for every source
    // the node reads: a slot of `to` reading one of them inside this reducer
    // as a BARE argument reads the row its element pins, which this node --
    // the whole array -- does not describe, so the `(agg, to)` half is
    // declined together with the `(from, to)` edge. Consulted here as well as
    // in `emit_link_scores_for_edge`, because a loop link `agg -> to` reaches
    // this emitter directly.
    for source in &agg.sources {
        if decline_unhoisted_reducer_edge(db, model, project, &source.var, to, warnings) {
            warnings
                .unscoreable_edges
                .insert((agg.name.clone(), to.to_string()));
            return;
        }
    }
    let Some(to_var) = lowered_variable_by_name(db, model, project, to) else {
        return;
    };
    let Some(ast) = to_var.ast() else { return };

    // Map of reducer key (the canonical printed reducer) -> agg name for
    // every synthetic agg occurring in `to`'s equation.
    let reducer_subst: HashMap<String, String> = agg_nodes
        .aggs_in_var(to)
        .filter(|a| a.is_synthetic)
        .map(|a| (a.reducer_key.clone(), a.name.clone()))
        .collect();

    let agg_canonical = Ident::<Canonical>::new(&agg.name);
    let agg_is_arrayed = !agg.result_dims.is_empty();

    // The set of arrayed deps that share `to`'s dimensions (need to be
    // element-pinned in the per-target-element scalar equation); scalar
    // deps and the agg names are not. Computed over the original target's
    // dims and dep set, extended with the agg name (harmless if it never
    // appears).
    let to_dims = endpoint_dimensions(db, model, project, to).unwrap_or_default();
    use simlin_base::ast::Ast;
    let target_ast_dims: &[simlin_base::dimensions::Dimension] = match ast {
        Ast::Scalar(_) => &[],
        Ast::ApplyToAll(dims, _) | Ast::Arrayed(dims, _, _, _) => dims,
    };
    // The target slot's occurrence stream the ceteris-paribus wrap consumes --
    // the SAME single classifier family every other emitter threads. The live
    // source here is the synthetic agg (`$⁚ltm⁚agg⁚n`), which is never a recorded
    // occurrence (it is held live by `reducer_subst` text-matching, and during
    // the wrap the reducer that became it is still spelled `SUM(...)`), so the
    // wrap's `subtree_has_live_shape`/`get` for the agg never hit and the stream
    // is behavior-neutral for it -- exactly why the retired `OccurrenceLookup::empty()`
    // was byte-equivalent here. Threading the real stream instead removes the
    // empty-stream constructor (and the "my source is never in a reducer" footgun
    // that mis-fired at the three scalar/module sites) rather than paying it with
    // a parallel code path.
    let ref_sites = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let to_occurrences: &[crate::db::ltm_ir::OccurrenceSite] = ref_sites
        .occurrences
        .get(to)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let slot_map = ArrayedSlotMap::new(ast);
    // Group the target's occurrences by slot ONCE (see `SlotOccurrences`):
    // the per-element loops below index it per slot instead of rescanning
    // the whole stream, which was quadratic in the element count.
    let slot_occurrences = crate::ltm_augment::SlotOccurrences::new(to_occurrences);
    // GH #910: when `to` is an implicit WITH-LOOKUP variable, the per-element
    // partials below are full re-evaluations of its RAW element equation (with
    // the reducer substituted by the agg name), while the guard form ratios them
    // against `Δto[e]` -- which is gf-applied. Feed each element's partial
    // through that element's own table. A gf-less element (empty placeholder)
    // gets `None` and keeps its raw partial, matching `apply_implicit_with_lookup`.
    // `None` for the `Ast::Scalar` arm below: a scalar target has no slots and
    // takes its wrap from `with_lookup_table_ref` (the bare ident) instead.
    let slot_refs = (!target_ast_dims.is_empty())
        .then(|| crate::ltm_augment::WithLookupSlotRefs::new(&to_var, target_ast_dims));
    let elem_gf_ref = |element: &str| -> Option<String> {
        slot_refs
            .as_ref()?
            .for_element(&simlin_base::common::CanonicalElementName::from_raw(
                element,
            ))
    };
    let base_deps = crate::variable::identifier_set(ast, target_ast_dims, None);
    let mut all_deps = base_deps.clone();
    all_deps.insert(agg_canonical.clone());
    // When `to` hoists 2+ reducers (e.g. `x = SUM(a[*]) / SUM(b[*])`), the
    // substituted equation text references *every* agg name, not just the
    // one this link starts from. The other aggs must be in `all_deps` so
    // they get PREVIOUS-wrapped (ceteris paribus) -- otherwise they are
    // left live and the agg→target link score collapses to ±1.
    for other_agg in reducer_subst.values() {
        all_deps.insert(Ident::<Canonical>::new(other_agg));
    }
    let table_holders =
        crate::variable::classify_dependencies(ast, target_ast_dims, None).referenced_tables;
    let pinnable_deps =
        pinnable_arrayed_deps(db, model, project, &all_deps, &table_holders, |_| true);
    // An arrayed agg (`result_dims` non-empty) is element-pinned in the
    // per-target-element equation too: `$⁚ltm⁚agg⁚0` → `$⁚ltm⁚agg⁚0[<slot>]`.
    // But NOT via `pinnable_deps`: that projection needs a variable's DECLARED
    // dimensions, and a synthetic agg is not a model variable and has none --
    // its slot space is the hoisted reducer's `result_dims`, which is the
    // target's full element tuple only in the diagonal case and a strict
    // prefix in the broadcast case (`agg[D1]` feeding `to[D1,D2]`; GH #528).
    // So EACH arrayed agg -- the live one AND every frozen co-agg (GH #751) --
    // is pinned to the target element's PROJECTION onto its own `result_dims`
    // axes (for the live agg, the same slot the link-score name and the
    // `Δsource` denominator carry) via
    // `generate_scalar_to_element_equation`'s per-ident `source_pins`,
    // computed by `source_pins_for_target` below.

    let dim_ctx = project_dimensions_context(db, project);
    #[derive(Clone)]
    struct AggTargetProjectionAxis {
        target_pos: usize,
        target_dim: simlin_base::dimensions::Dimension,
        result_dim: simlin_base::dimensions::Dimension,
        mapped_elements: Option<Vec<simlin_base::common::CanonicalElementName>>,
    }
    #[derive(Clone)]
    struct AggTargetProjection {
        expected_axes: usize,
        axes: Vec<AggTargetProjectionAxis>,
    }
    // Projection of a target element tuple onto an agg's `result_dims`, so the
    // link-score name, denominator, and per-ident body pin all address the same
    // helper slot. Exact dimension names use the target element directly
    // (GH #528). Mapped dims use the same correspondence as A2A execution: a
    // `Region` target can pin a `State`-dimensioned RANK helper to the State
    // element read for that Region slot.
    let target_projection_for_result_dims = |result_dims: &[String]| -> AggTargetProjection {
        let mut axes = Vec::with_capacity(result_dims.len());
        for rd in result_dims {
            let result_canon = simlin_base::common::CanonicalDimensionName::from_raw(rd);
            if let Some((target_pos, target_dim)) = to_dims
                .iter()
                .enumerate()
                .find(|(_, td)| td.canonical_name() == &result_canon)
            {
                axes.push(AggTargetProjectionAxis {
                    target_pos,
                    target_dim: target_dim.clone(),
                    result_dim: target_dim.clone(),
                    mapped_elements: None,
                });
                continue;
            }
            let Some(result_dim) = dim_ctx.get(&result_canon).cloned() else {
                continue;
            };
            if let Some((target_pos, target_dim, mapped_elements)) = to_dims
                .iter()
                .enumerate()
                .find_map(|(target_pos, target_dim)| {
                    dim_ctx
                        .executed_read_correspondence(target_dim.canonical_name(), &result_canon)
                        .map(|mapped_elements| (target_pos, target_dim, mapped_elements))
                })
            {
                axes.push(AggTargetProjectionAxis {
                    target_pos,
                    target_dim: target_dim.clone(),
                    result_dim,
                    mapped_elements: Some(mapped_elements),
                });
            }
        }
        AggTargetProjection {
            expected_axes: result_dims.len(),
            axes,
        }
    };
    let result_dim_projection = target_projection_for_result_dims(&agg.result_dims);
    let slot_parts_for_target =
        |projection: &AggTargetProjection, element: &str| -> Option<Vec<String>> {
            if projection.axes.len() != projection.expected_axes {
                return None;
            }
            let parts: Vec<&str> = if element.is_empty() {
                Vec::new()
            } else {
                element.split(',').collect()
            };
            projection
                .axes
                .iter()
                .map(|axis| {
                    let target_elem = parts.get(axis.target_pos)?;
                    if let Some(mapped_elements) = &axis.mapped_elements {
                        let target_elem_name =
                            simlin_base::common::CanonicalElementName::from_raw(target_elem);
                        let offset = axis.target_dim.get_offset(&target_elem_name)?;
                        mapped_elements
                            .get(offset)
                            .map(|elem| elem.as_str().to_string())
                    } else {
                        Some((*target_elem).to_string())
                    }
                })
                .collect()
        };
    // The target element projected onto the agg's `result_dims` (the
    // agg-slot subscript), or `None` when the agg is scalar / the
    // projection is empty.
    let agg_slot_for_target = |element: &str| -> Option<String> {
        if !agg_is_arrayed {
            return None;
        }
        let slot = slot_parts_for_target(&result_dim_projection, element)?;
        (!slot.is_empty()).then(|| slot.join(","))
    };
    // The agg side of the link-score name for a given target element: the
    // bare agg name when scalar, `agg[<slot>]` when arrayed (the target
    // element projected onto `result_dims`).
    let agg_name_for_target = |element: &str| -> String {
        match agg_slot_for_target(element) {
            None => agg.name.clone(),
            Some(slot) => format!("{}[{}]", agg.name, slot),
        }
    };
    // The agg side of the `agg → target` link-score *equation*'s `Δsource`
    // denominator for a given target element: the quoted agg name with the
    // same `[<slot>]` subscript the link-score name carries (so the
    // denominator indexes the agg slot the loop traverses). The
    // bare-agg-name form `generate_scalar_to_element_equation` would build
    // by default does not compile when the agg is arrayed (a multi-slot
    // var referenced bare in a scalar equation).
    let agg_q = crate::ltm_augment::quote_ident(&agg.name);
    let agg_source_ref_for_target = |element: &str| -> String {
        match agg_slot_for_target(element) {
            None => agg_q.clone(),
            Some(slot) => format!("{agg_q}[{slot}]"),
        }
    };
    // The QUALIFIED (`d1·a`) projection of a target element onto an agg's
    // `result_dims` axes -- the subscript that agg's ident is pinned to in the
    // per-target-element equation BODY (one
    // `generate_scalar_to_element_equation` `source_pins` entry). Qualified in
    // the AGG'S result-dim space, so mapped target dims pin the helper slot they
    // actually read (`state·s1`), not the target slot (`region·r1`).
    let qualified_pin_for_target =
        |projection: &AggTargetProjection, element: &str| -> Option<DepElementPin> {
            let slot_parts = slot_parts_for_target(projection, element)?;
            if slot_parts.is_empty() {
                return None;
            }
            let slot = slot_parts.join(",");
            let result_dims: Vec<simlin_base::dimensions::Dimension> = projection
                .axes
                .iter()
                .map(|axis| axis.result_dim.clone())
                .collect();
            let qualified = crate::ltm_augment::qualify_element_csv(&slot, &result_dims);
            let axes: Vec<Vec<(String, String)>> = result_dims
                .iter()
                .zip(qualified.split(','))
                .map(|(dim, elem)| vec![(dim.name().to_string(), elem.to_string())])
                .collect();
            Some(DepElementPin {
                // An agg's slot space IS its `result_dims`, and the projection
                // either covers all of them or returned `None` above, so a bare
                // agg reference is always spellable here. There is only one
                // spelling to answer for -- an agg ident carries no declared
                // dimension a subscript could name -- so the two rows are the
                // same row.
                bare_row: Some(
                    axes.iter()
                        .map(|spellings| spellings[0].1.clone())
                        .collect(),
                ),
                axes,
            })
        };
    // Every ARRAYED agg referenced by the substituted equation needs a body
    // pin (GH #751): the LIVE agg (held live; the GH #528 projection) and
    // every frozen CO-AGG -- another hoisted reducer of the same target,
    // whose `PREVIOUS(B)` freeze is otherwise a bare multi-slot reference in
    // a scalar equation (fragment-compile failure, silently stubbed to 0).
    // Each ident is projected onto ITS OWN `result_dims` positions.
    // `aggs_in_var` yields first-encounter order, so the pin list -- and the
    // emitted equation text -- is deterministic.
    let arrayed_agg_pin_projections: Vec<(Ident<Canonical>, AggTargetProjection)> = {
        let mut pins: Vec<(Ident<Canonical>, AggTargetProjection)> = Vec::new();
        if agg_is_arrayed {
            pins.push((agg_canonical.clone(), result_dim_projection.clone()));
        }
        for other in agg_nodes.aggs_in_var(to) {
            if other.is_synthetic && other.name != agg.name && !other.result_dims.is_empty() {
                pins.push((
                    Ident::<Canonical>::new(&other.name),
                    target_projection_for_result_dims(&other.result_dims),
                ));
            }
        }
        pins
    };
    // The per-ident pin map for one target element: each arrayed agg pinned
    // to the target element's projection onto its own result axes.
    let source_pins_for_target = |element: &str| -> Vec<(Ident<Canonical>, DepElementPin)> {
        arrayed_agg_pin_projections
            .iter()
            .filter_map(|(ident, projection)| {
                qualified_pin_for_target(projection, element).map(|pin| (ident.clone(), pin))
            })
            .collect()
    };
    // Each arrayed model-variable dep pinned over ITS OWN declared dimensions,
    // projected off the target element (GH #974).
    let deps_to_subscript = |element: &str| {
        crate::ltm_augment::dep_element_pins(
            &pinnable_deps,
            &to_dims,
            &target_element_parts(&to_dims, element),
            dim_ctx,
        )
    };

    // Track A stage 1: reducer -> agg-name substitution is now a POST-transform
    // lowering INSIDE the generators (`generate_agg_to_scalar_target_equation` /
    // `generate_scalar_to_element_equation`), which run the wrap on `to`'s OWN
    // equation and then substitute. Each branch therefore threads the
    // un-substituted slot text + `reducer_subst` rather than pre-substituting
    // here (the old caller-side `slot_text` helper).

    match ast {
        Ast::Scalar(expr) => {
            // A reducer's agg is scalar under a scalar `to`, which has no
            // iterated dims. A rank's is over what it ranks, and one score
            // cannot say what all of its slots do.
            if agg_is_arrayed {
                warnings.warn(
                    None,
                    format!(
                        "LTM link score for the RANK in {to}'s equation could not be computed: \
                         {to} has no dimensions and reads every element of it, which has no \
                         one score; feedback loops through it will not be scored"
                    ),
                );
                warnings
                    .unscoreable_edges
                    .insert((agg.name.clone(), to.to_string()));
                return;
            }
            let name = format!(
                "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}",
                agg.name, to
            );
            // Track A stage 1: the generator now runs the wrap on `to`'s OWN
            // equation and substitutes the reducers -> agg names AFTER the wrap,
            // so we pass the un-substituted text + `reducer_subst` (the prior
            // caller-side `slot_text`/`substitute_reducers_in_equation` step and
            // its parse-failure handling move inside the generator's `Err`).
            match crate::ltm_augment::generate_agg_to_scalar_target_equation(
                &agg.name,
                to,
                &simlin_base::ast::expr2_to_expr0(expr),
                &reducer_subst,
                &all_deps,
                Some(project_dimensions_context(db, project)),
                // GH #910: a scalar with-lookup target's single table,
                // referenced by bare ident.
                crate::ltm_augment::with_lookup_table_ref(&to_var).as_deref(),
                // Agg source: the live thing is the synthetic agg, never a
                // recorded occurrence, so the real stream is behavior-neutral
                // (the wrap's agg lookups all miss). A scalar target is slot 0.
                &slot_occurrences.for_slot(0),
            ) {
                Ok(equation) => vars.push(LtmSyntheticVar {
                    name,
                    equation: LtmEquation::scalar(equation),
                    dimensions: vec![],
                    // synthetic agg on the `from` side -> routed direct already.
                    compile_directly: false,
                }),
                Err(err) => {
                    if warnings
                        .unscoreable_edges
                        .insert((agg.name.clone(), to.to_string()))
                    {
                        emit_ltm_partial_equation_warning(warnings, &name, &err);
                    }
                }
            }
        }
        Ast::ApplyToAll(_, expr) => {
            // One shared body; emit one per-target-element scalar var. The
            // generator runs the wrap on this OWN A2A body and substitutes
            // reducers -> agg names AFTER the wrap, so we thread the
            // un-substituted AST + `reducer_subst`. Nothing here can fail to
            // parse (the generation half lowers the `Expr2` straight to
            // `Expr0`); a doomed wrap surfaces on the first element's generator
            // `Err` and dooms the edge once, via the same GH #661 warning path
            // the per-element loop uses.
            let to_own_eqn = simlin_base::ast::expr2_to_expr0(expr);
            if to_dims.is_empty() {
                return;
            }
            let dim_element_lists: Vec<Vec<String>> = to_dims
                .iter()
                .map(crate::ltm_augment::dimension_element_names)
                .collect();
            let mut edge_vars: Vec<LtmSyntheticVar> = Vec::new();
            for element in &cartesian_subscripts(&dim_element_lists) {
                // The partial is built around the *bare* agg names (what the
                // generator's post-transform `reducer_subst` lowering yields);
                // `source_pins_for_target` then
                // pins each arrayed agg -- the live one AND any frozen
                // co-agg -- to its projected `agg[<slot>]`, matching
                // `agg_name_for_target` for the live agg (the full element
                // tuple would over-subscript an agg in the broadcast case;
                // GH #528, and the frozen-co-agg sibling GH #751). The
                // `Δsource` denominator carries the live agg's slot via the
                // explicit override.
                let name = format!(
                    "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}[{}]",
                    agg_name_for_target(element),
                    to,
                    element
                );
                match crate::ltm_augment::generate_scalar_to_element_equation(
                    &agg.name,
                    to,
                    // Qualified for equation text; the name keeps the bare form.
                    &crate::ltm_augment::qualify_element_csv(element, &to_dims),
                    &to_own_eqn,
                    &reducer_subst,
                    &all_deps,
                    &deps_to_subscript(element),
                    Some(&agg_source_ref_for_target(element)),
                    &source_pins_for_target(element),
                    Some(project_dimensions_context(db, project)),
                    elem_gf_ref(element).as_deref(),
                    // Agg source: the live thing is the synthetic agg, never a
                    // recorded occurrence, so the real stream is behavior-neutral
                    // (the wrap's agg lookups all miss). A2A body is slot 0.
                    &slot_occurrences.for_slot(slot_map.slot_for(element)),
                    // No dep-dims table on the agg halves (see the scalar arm).
                    None,
                    &mut Vec::new(),
                ) {
                    Ok(equation) => {
                        // Same completeness check as the scalar-to-element
                        // emitter (see its COMPLETENESS comment): a surviving
                        // dimension-name index cannot lower, and it becomes a
                        // `PREVIOUS`-capture helper that dies while THIS score
                        // still compiles.
                        let arm = LtmArm::new(equation);
                        if let Some(offender) = arm.expr.as_deref().and_then(|expr| {
                            crate::ltm_augment::unresolvable_dimension_index(
                                expr,
                                project_dimensions_context(db, project),
                            )
                        }) {
                            let err = crate::ltm_augment::PartialEquationError::unprojectable_dep(
                                &offender, element,
                            );
                            if warnings
                                .unscoreable_edges
                                .insert((agg.name.clone(), to.to_string()))
                            {
                                emit_ltm_partial_equation_warning(warnings, &name, &err);
                            }
                            return;
                        }
                        edge_vars.push(LtmSyntheticVar {
                            name,
                            equation: LtmEquation::Scalar(arm),
                            dimensions: vec![],
                            // synthetic agg on `from` + bracketed `to` -> routed direct.
                            compile_directly: false,
                        })
                    }
                    Err(err) => {
                        // One doomed element dooms the edge; drop the
                        // already-built per-element vars (`edge_vars` never
                        // commits) and warn only on first recording (#758
                        // convention) -- see the GH #780 note at the top.
                        if warnings
                            .unscoreable_edges
                            .insert((agg.name.clone(), to.to_string()))
                        {
                            emit_ltm_partial_equation_warning(warnings, &name, &err);
                        }
                        return;
                    }
                }
            }
            vars.extend(edge_vars);
        }
        Ast::Arrayed(_, per_elem, default_expr, _) => {
            if to_dims.is_empty() {
                return;
            }
            let dim_element_lists: Vec<Vec<String>> = to_dims
                .iter()
                .map(crate::ltm_augment::dimension_element_names)
                .collect();
            let mut edge_vars: Vec<LtmSyntheticVar> = Vec::new();
            for element in &cartesian_subscripts(&dim_element_lists) {
                let canonical_elem = simlin_base::common::CanonicalElementName::from_raw(element);
                // Thread the slot expression through directly rather than
                // relying on the invariant that `substituted.is_empty()`
                // iff there is no slot expression.
                let equation = match per_elem.get(&canonical_elem).or(default_expr.as_ref()) {
                    None => Ok("0".to_string()),
                    // Track A stage 1: the generator runs the wrap on this OWN
                    // slot text and substitutes the reducers -> agg names AFTER
                    // the wrap, so we thread the un-substituted slot text +
                    // `reducer_subst`. An own-text parse failure rides the same
                    // `Result` the equation builder returns, so the `match
                    // equation` below converts it into the per-element `Warning`
                    // + skip (GH #661) -- no separate error handling needed here.
                    Some(slot_expr) => {
                        // Re-derive per-slot deps (the union over all slots
                        // would over-freeze refs absent from this slot),
                        // then extend with this agg's name and every other
                        // agg name so they are all PREVIOUS-wrapped (ceteris
                        // paribus); the reducer-source vars are already in the
                        // own-slot deps.
                        let mut slot_deps = crate::variable::classify_dependencies(
                            &Ast::Scalar(slot_expr.clone()),
                            target_ast_dims,
                            None,
                        )
                        .names();
                        slot_deps.insert(agg_canonical.clone());
                        for other_agg in reducer_subst.values() {
                            slot_deps.insert(Ident::<Canonical>::new(other_agg));
                        }
                        crate::ltm_augment::generate_scalar_to_element_equation(
                            &agg.name,
                            to,
                            // Qualified for equation text; the name keeps the bare form.
                            &crate::ltm_augment::qualify_element_csv(element, &to_dims),
                            &simlin_base::ast::expr2_to_expr0(slot_expr),
                            &reducer_subst,
                            &slot_deps,
                            &deps_to_subscript(element),
                            Some(&agg_source_ref_for_target(element)),
                            &source_pins_for_target(element),
                            Some(project_dimensions_context(db, project)),
                            elem_gf_ref(element).as_deref(),
                            // Agg source: the live thing is the synthetic agg,
                            // never a recorded occurrence, so the real stream is
                            // behavior-neutral (the wrap's agg lookups all miss).
                            &slot_occurrences.for_slot(slot_map.slot_for(element)),
                            // No dep-dims table on the agg halves (see the
                            // scalar arm).
                            None,
                            &mut Vec::new(),
                        )
                    }
                };
                let name = format!(
                    "$\u{205A}ltm\u{205A}link_score\u{205A}{}\u{2192}{}[{}]",
                    agg_name_for_target(element),
                    to,
                    element
                );
                match equation {
                    Ok(equation) => {
                        // Same completeness check as the scalar-to-element
                        // emitter (see its COMPLETENESS comment): a surviving
                        // dimension-name index cannot lower, and it becomes a
                        // `PREVIOUS`-capture helper that dies while THIS score
                        // still compiles.
                        let arm = LtmArm::new(equation);
                        if let Some(offender) = arm.expr.as_deref().and_then(|expr| {
                            crate::ltm_augment::unresolvable_dimension_index(
                                expr,
                                project_dimensions_context(db, project),
                            )
                        }) {
                            let err = crate::ltm_augment::PartialEquationError::unprojectable_dep(
                                &offender, element,
                            );
                            if warnings
                                .unscoreable_edges
                                .insert((agg.name.clone(), to.to_string()))
                            {
                                emit_ltm_partial_equation_warning(warnings, &name, &err);
                            }
                            return;
                        }
                        edge_vars.push(LtmSyntheticVar {
                            name,
                            equation: LtmEquation::Scalar(arm),
                            dimensions: vec![],
                            // synthetic agg on `from` + bracketed `to` -> routed direct.
                            compile_directly: false,
                        })
                    }
                    Err(err) => {
                        // One doomed element dooms the edge; drop the
                        // already-built per-element vars (`edge_vars` never
                        // commits) and warn only on first recording (#758
                        // convention) -- see the GH #780 note at the top.
                        if warnings
                            .unscoreable_edges
                            .insert((agg.name.clone(), to.to_string()))
                        {
                            emit_ltm_partial_equation_warning(warnings, &name, &err);
                        }
                        return;
                    }
                }
            }
            vars.extend(edge_vars);
        }
    }
}

/// Emit all link scores for a single variable-level causal edge
/// `(from, to)`: a synthetic-agg reroute (Phase 5) if `to` hoists a
/// reducer reading `from`, else a cross-dimensional (arrayed→scalar)
/// reducer split, else a scalar→arrayed split, else the per-shape
/// emission. The agg reroute still emits the non-reducer (Bare /
/// FixedIndex) shapes of `from` in `to` via `emit_per_shape_link_scores`
/// with the reducer shapes suppressed.
///
/// `skip_agg_halves` is set by the exhaustive loop-link caller: when a
/// loop traverses the *direct* `from → to` reference (e.g. the `pop[r]`
/// numerator in `share[r] = pop[r] / SUM(pop[*])`) the routed agg's two
/// halves (`from → agg`, `agg → to`) are emitted -- if at all -- by the
/// `agg_by_name` branches of that caller when the loop also traverses the
/// reducer path, so re-emitting them here would push duplicate
/// `LtmSyntheticVar`s into the `Vec`. The discovery / sub-model caller
/// passes `false` since it iterates causal edges (not loop links) and the
/// `from → agg`/`agg → to` edges aren't separately visited there.
///
/// `unscoreable_edges` is threaded to [`emit_per_shape_link_scores`]'s
/// GH #758 gate; see its doc.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_link_scores_for_edge(
    db: &dyn Db,
    source_vars: &HashMap<String, SourceVariable>,
    agg_nodes: &crate::ltm_agg::AggNodesResult,
    from: &str,
    to: &str,
    model: SourceModel,
    project: SourceProject,
    dm_dims: &[simlin_base::datamodel::Dimension],
    skip_agg_halves: bool,
    vars: &mut Vec<LtmSyntheticVar>,
    warnings: &mut LtmWarnings,
) {
    // A flow into its stock. A stock's only causal in-edges are its wiring,
    // and the flow reaches the stock through that wiring rather than through
    // an equation, so the edge has exactly one shape, `Bare`, and one owner:
    // `shaped_link_score` builds the flow-to-stock score and the stock's
    // net-flow aux. The reference-site IR is deliberately NOT consulted: a
    // stock's classified sites are those of its INITIAL-VALUE equation (a
    // stock's `ast()` is its initial), so a per-element initial reading its
    // own flow (`s[a] = f[a] * 5`) would mint one per-element score per
    // slot, all byte-identical, and a pinned-element read in a
    // two-dimensional initial would divert the edge to the per-element arm
    // and drop every loop through it. Routed FIRST because the shape
    // emitters below decide by endpoint dimensions alone: a scalar flow into
    // an arrayed stock looks like a scalar-to-arrayed aux edge to
    // `try_scalar_to_arrayed_link_scores`, which would score it as a partial
    // of that same initial-value equation, a plausible-looking wrong number.
    if is_structural_flow_to_stock(db, model, from, to) {
        let vars_start = vars.len();
        emit_shaped_link_scores(
            db,
            from,
            to,
            vec![RefShape::Bare],
            vars_start,
            model,
            project,
            dm_dims,
            vars,
            warnings,
        );
        return;
    }
    // The set of synthetic aggs `(from, to)` routes through, read off
    // the reference-site IR (the unique `ThroughAgg` `AggRef`s of this
    // edge's classified sites, in first-occurrence order). The routing
    // decision (`aggs_in_var(to).filter(is_synthetic && reads from)`)
    // lives only in the IR builder and is not restated here: this is a
    // projection of its result, resolving each `AggRef` to its `AggNode`
    // for the half-emitters.
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let routed_aggs: Vec<&crate::ltm_agg::AggNode> = {
        let mut idxs: Vec<usize> = Vec::new();
        if let Some(sites) = ir.sites.get(&(from.to_string(), to.to_string())) {
            for s in sites {
                if let crate::db::ltm_ir::SiteRouting::ThroughAgg { agg } = &s.routing
                    && !idxs.contains(&agg.0)
                {
                    idxs.push(agg.0);
                }
            }
        }
        idxs.iter().map(|&i| &agg_nodes.aggs[i]).collect()
    };
    if !routed_aggs.is_empty() {
        // GH #793: a hoisted reducer sibling does not make the whole
        // `(from, to)` edge fully scoreable. If another reducer read of
        // `from` in `to` was not represented by one of these synthetic aggs
        // (for example an I1-declined strict slice), scoring only the agg
        // halves would publish incomplete attribution with no signal. Decline
        // at edge granularity instead, using the same warning/drop contract as
        // the no-agg strict-slice path.
        if decline_unhoisted_reducer_edge(db, model, project, from, to, warnings) {
            for agg in &routed_aggs {
                warnings
                    .unscoreable_edges
                    .insert((from.to_string(), agg.name.clone()));
                warnings
                    .unscoreable_edges
                    .insert((agg.name.clone(), to.to_string()));
            }
            return;
        }
        if !skip_agg_halves {
            for agg in &routed_aggs {
                emit_source_to_agg_link_scores(
                    db,
                    source_vars,
                    from,
                    agg,
                    model,
                    project,
                    vars,
                    warnings,
                );
                emit_agg_to_target_link_scores(
                    db, agg_nodes, agg, to, model, project, vars, warnings,
                );
            }
        }
        // The Bare numerator / FixedIndex references of `from` in `to`
        // still get their own (non-reducer) link scores. (And a bare
        // arrayed reducer arg like `SUM(pop)` keeps its `Bare`-named
        // link score too -- `emit_per_shape_link_scores` drops only the
        // `Wildcard` reducer-arg shape; see its doc.)
        emit_per_shape_link_scores(
            db,
            from,
            to,
            RefShape::Bare,
            model,
            project,
            dm_dims,
            /* skip_reducer_shapes = */ true,
            vars,
            warnings,
        );
        return;
    }
    // Cross-dimensional (arrayed-to-scalar / partial-reduce / broadcast-
    // reduce) edges -- includes the *variable-backed* reducer aggs like
    // `total = SUM(pop[*])` and the read-slice-derived shapes (GH #765 /
    // GH #777). `Some(vec![])` can mean the SIZE/Constant-reducer skip, the
    // GH #780 loud doom of a projection-feeder edge (a Warning was
    // accumulated and the edge recorded in `unscoreable_edges`), or the
    // GH #778/#785 duplicated-dim loud skip -- in every case we must NOT
    // fall through to `emit_per_shape_link_scores` (which would build a
    // wrong-shaped stand-in for an edge whose loops were already dropped).
    if let Some(cross_vars) = try_cross_dimensional_link_scores(
        db,
        source_vars,
        agg_nodes,
        from,
        to,
        model,
        project,
        warnings,
    ) {
        vars.extend(cross_vars);
        return;
    }
    // Scalar-source -> arrayed-target edges (one scalar link score per
    // target element). `Some(vec![])` can mean the GH #780 loud decline: a
    // per-element partial doomed, the `Warning` was accumulated, and the
    // edge was recorded in `unscoreable_edges` (so loop scores through it
    // drop). We must NOT fall through to `emit_per_shape_link_scores`.
    if let Some(cross_vars) = try_scalar_to_arrayed_link_scores(
        db, agg_nodes, from, to, model, project, dm_dims, warnings,
    ) {
        vars.extend(cross_vars);
        return;
    }
    // Module-source -> arrayed-target edges (GH #716): the module twin of the
    // arm above, which cannot take an implicit instance because it is not a
    // `SourceVariable`. Must precede `emit_per_shape_link_scores`, whose
    // `module_link_score_equation` leg emits the scalarized first-arm stand-in
    // this replaces.
    if let Some(module_vars) = try_implicit_scalar_to_arrayed_link_scores(
        db,
        source_vars,
        from,
        to,
        model,
        project,
        warnings,
    ) {
        vars.extend(module_vars);
        return;
    }
    // Disjoint-dim arrayed -> arrayed edges with a per-element-equation
    // (`Ast::Arrayed`) target (GH #510): one link score per distinct
    // referenced source element, each `Equation::Arrayed` over `to`'s
    // dims. `Some(vec![])` means the edge is genuinely unscoreable (a
    // dynamic-index source): a `Warning` was accumulated, the edge was
    // recorded in `unscoreable_edges` (so loop scores through it are
    // dropped -- the GH #758 treatment), and no link score is emitted --
    // crucially, we *don't* fall through to `emit_per_shape_link_scores`,
    // which would build a scalarized stand-in.
    if let Some(disjoint_vars) =
        try_disjoint_dim_arrayed_link_scores(db, from, to, model, project, warnings)
    {
        vars.extend(disjoint_vars);
        return;
    }
    // GH #792: the PER-ELEMENT-EQUATION (`Ast::Arrayed`) owner whose slot
    // bodies read `from` inside a reducer (`share[nyc] = SUM(pop[nyc,*] *
    // w[*])` per slot -- and equally the dim-named `SUM(pop[Region,*] * w[*])`
    // and full-extent `SUM(pop[*,*] * w[*])` spellings). Such an owner cannot
    // take the cartesian arm of `try_cross_dimensional_link_scores`
    // (`classify_reducer` needs a single dt-expression; only an EXCEPT default
    // gets it there, where the same shared helper declines it), so before this
    // it fell to `emit_per_shape_link_scores` shape Bare, which minted ONE
    // arrayed `link_score:pop->share` simulating to ~-0.0 with no per-edge
    // warning -- other enumerated loops then consumed that silent near-zero.
    // We consult the SAME verdict the cartesian arm does (salsa-cached on the
    // interned `LtmLinkId`, so a re-visit is a cache hit). We can reach this
    // gate only with `routed_aggs` empty (else we returned at the agg branch
    // above), so no reducer reading `from` in `to` was hoisted -- ANY reducer
    // read the verdict finds is genuinely un-hoisted, and for a per-element
    // owner NO remaining derivation represents it: take the GH #758/#780 loud
    // skip (one warning naming the edge, no link-score variable, the edge
    // recorded so loops through it drop). NOTE this gate is NOT per-element-
    // only: a Scalar/A2A owner whose strict-slice reducer edge falls past the
    // try_* arms to this fallthrough (e.g. an equal-dims A2A owner with a
    // reducer SUBEXPRESSION, which the cartesian arm's dim-containment check
    // rejects) is declined here too via `StrictSlice` -- deliberate, the same
    // edge-granularity decline GH #791 applies on the cartesian arm. A
    // `FullExtent` / `NotDescribable` verdict keeps the existing per-shape
    // path byte-identical -- the disjoint-dim FixedIndex family (already
    // handled above), bare out-of-reducer refs, and the GH #525 PerElement
    // family all classify `NotDescribable` (a reference outside any reducer
    // is collected by neither slice walk), so none are touched.
    if decline_unhoisted_reducer_edge(db, model, project, from, to, warnings) {
        return;
    }
    emit_per_shape_link_scores(
        db,
        from,
        to,
        RefShape::Bare,
        model,
        project,
        dm_dims,
        /* skip_reducer_shapes = */ false,
        vars,
        warnings,
    );
}
