// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Causal graph analysis tracked functions.
//!
//! Extracted from db.rs for file-size management. Contains:
//! - CausalEdgesResult, LoopCircuitsResult, CyclePartitionsResult
//! - ElementCausalEdgesResult, RefShape (element-level graph); the
//!   reference-site classification (`ClassifiedSite`, the AST walker, the
//!   agg-routing decision) lives in `db/ltm_ir.rs` and is consumed here via
//!   `model_ltm_reference_sites`
//! - `emit_edges_for_reference` and the element-name expansion helpers
//! - DetectedLoop, DetectedLoopsResult (polarity-aware loop detection)
//! - model_causal_edges, model_element_causal_edges, model_loop_circuits,
//!   model_cycle_partitions
//! - model_element_loop_circuits, model_element_cycle_partitions
//!   (element-level loop and partition analysis)
//! - model_detected_loops (matches LTM augmentation loop IDs)
//! - model_written_variables (the lowered variables as written, as handles to
//!   the per-variable memos), model_lowered_variables and
//!   lowered_variable_by_name (as the causal and polarity graphs read them)

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::capture::CaptureKind;
use simlin_base::canonicalize;
use simlin_base::common::{Canonical, Ident, IdentMap, IdentSet};
use simlin_base::datamodel;

use super::{
    Db, DepPhase, DepRefs, DepTarget, LtmMode, ModuleInputSet, SourceModel, SourceProject,
    lowered_implicit_variable, lowered_source_variable, model_implicit_var_info, model_ltm_mode,
    project_datamodel_dims, project_dimensions_context, variable_direct_dependencies,
};
use crate::variable::SourceVariableKind;

/// The sub-model outputs each node of a model reads in the dt phase, by
/// reader: the qualified [`DepTarget`]s of an explicit variable's equation, a
/// module instance's input sources and a parse-synthesized helper's body,
/// each instance path proven by `variable_direct_dependencies`.
pub type ModuleOutputsRead = HashMap<String, BTreeSet<DepTarget>>;

/// The one output of `module` that `reader` reads, named inside the instance
/// (`x` for `m·x`, `n·x` for `m·n·x`): the exit port a loop through `module`
/// takes at `reader`. `None` when the reader reads none, reads several
/// distinct ones (an ambiguous exit, left to the base link score), or reads
/// only the instance's LTM internals (`m·$⁚ltm⁚…`), which are never a model
/// output.
pub(crate) fn unique_module_output(
    reads: &ModuleOutputsRead,
    reader: &str,
    module: &Ident<Canonical>,
) -> Option<Ident<Canonical>> {
    let mut found: Option<Ident<Canonical>> = None;
    for target in reads.get(reader)? {
        if target.module_path.first() != Some(module)
            || crate::ltm::is_synthetic_node_name(target.variable.as_str())
        {
            continue;
        }
        let port = target.output_port()?;
        match &found {
            Some(prev) if *prev != port => return None,
            _ => found = Some(port),
        }
    }
    found
}

/// Causal edge structure for a model, built from variable dependency sets
/// and structural info (stock inflows/outflows, module refs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CausalEdgesResult {
    /// Adjacency list: from_var -> {to_var1, to_var2, ...}, in name order: a
    /// reader that walks it (`analysis::model_links`) hands a host the same
    /// list for the same model every time.
    pub edges: BTreeMap<String, BTreeSet<String>>,
    /// Stock variables in the model
    pub stocks: BTreeSet<String>,
    /// Module var_name -> model_name for dynamic modules
    pub dynamic_modules: HashMap<String, String>,
    /// The sub-model outputs each node reads, recorded while the edges are
    /// built; shared with every `CausalGraph` built from this result, so
    /// exhaustive and discovery mode select a loop's exit port from one map.
    pub module_outputs_read: Arc<ModuleOutputsRead>,
    /// `(source, instance)` for each module instance's input source that is
    /// no edge into it because it binds only ports the sub-model reads at its
    /// start ([`init_only_sources`]): a read `model_reads::model_reads` counts
    /// as made at the start, so the two agree on what moves the instance.
    pub start_only_inputs: BTreeSet<(String, String)>,
}

impl CausalEdgesResult {
    /// See [`unique_module_output`].
    pub(crate) fn unique_module_output(
        &self,
        reader: &str,
        module: &Ident<Canonical>,
    ) -> Option<Ident<Canonical>> {
        unique_module_output(&self.module_outputs_read, reader, module)
    }
}

/// Element-level causal edge structure for a model.
///
/// Expands variable-level edges from `CausalEdgesResult` into element-level
/// edges where each array element is an independent node. Scalar variables
/// keep their plain names; arrayed variables use subscript notation
/// (e.g., `population[NYC]`). Models without arrays produce an element
/// graph identical to the variable graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementCausalEdgesResult {
    /// Adjacency list: from_element -> {to_element1, to_element2, ...}
    pub edges: HashMap<String, BTreeSet<String>>,
    /// Element-level stock nodes (e.g., `population[NYC]`, `population[Boston]`)
    pub stocks: BTreeSet<String>,
}

/// Format an element-level node name with subscript notation.
/// For scalar variables, the caller should use the name directly;
/// this function always appends the subscript.
fn format_element_name(var_name: &str, element: &str) -> String {
    format!("{var_name}[{element}]")
}

/// Format an element-level node name for multi-dimensional arrays.
/// Returns `name[e1,e2,...]` (e.g., `migration[NYC,Boston]`).
fn format_multi_element_name(var_name: &str, elements: &[&str]) -> String {
    format!("{}[{}]", var_name, elements.join(","))
}

/// How a source variable is accessed at a single AST reference site.
///
/// Distinguishes bare references (in scalar or A2A context), wildcard
/// reducers (e.g., inside `SUM(x[*])`), fixed-index references
/// (e.g., `x[NYC]`), and dynamic-index references (e.g., `x[i+1]` where
/// `i` is a position iterator). The shape determines element-edge
/// emission ([`emit_edges_for_reference`]) and per-reference
/// partial-equation construction.
///
/// The shape does *not* by itself decide whether a reference is rerouted
/// through a hoisted `$⁚ltm⁚agg⁚{n}` aggregate node -- that is recorded in
/// `ltm_ir::ClassifiedSite::routing` (`ThroughAgg` iff the site is
/// syntactically inside a hoisted reducer *and* a synthetic agg of `to`
/// reads `from`). A `to` equation can hold both `SUM(pop[*])` (routed via
/// the agg) and a direct `pop[idx]` (kept as a conservative cross-product
/// edge), and both produce a Wildcard/DynamicIndex site; the IR's `routing`
/// is what tells them apart for `model_element_causal_edges` and the
/// link-score emitter.
///
/// Post-cross-element-aggregate-scoring (the `$⁚ltm⁚agg⁚{n}` work) and after
/// #514 (sliced-reducer hoisting), `Wildcard` / `DynamicIndex` no longer
/// drive a per-shape `⁚wildcard` / `⁚dynamic` link-score variant. Every
/// statically-describable inlined reducer -- whole-extent (`SUM(pop[*])`) or
/// sliced (`SUM(pop[NYC, *])`, `SUM(matrix[D1, *])`) -- is hoisted into a
/// `$⁚ltm⁚agg⁚{n}` node and scored by the agg's two halves -- including a
/// positionally-MAPPED sliced reducer (`SUM(matrix[State, *])` over
/// `matrix[Region, D2]` with a positional `State→Region` mapping, GH #534).
/// A site that is *not* a hoisted reducer's argument -- a bare dynamic index
/// (`arr[i+1]`, a range), the dynamic-index reducer carve-out
/// (`SUM(pop[idx, *])`, `idx` non-literal, reclassified to `DynamicIndex`),
/// a sliced reducer the correspondence declines -- an UNDECLARED pair with
/// disjoint element names, a cardinality mismatch, a many-to-one map (no
/// one-slot-per-row remap), or a `MappedRead` axis (GH #997), all of which
/// `enumerate_agg_nodes` refuses, so the reference stays `Direct` and is
/// reclassified `DynamicIndex` (a DECLARED mapping is accepted in either
/// direction since GH #757, an explicit element map included since GH #997)
/// -- or a direct `pop[idx]` alongside a
/// `SUM(pop[*])` -- keeps a conservative edge and a Bare-named link score,
/// EXCEPT when both endpoints are arrayed with non-corresponding dimensions
/// (the declined mapped-reducer cases): no compilable conservative score
/// exists there, so the edge is skipped loudly with no link-score variable
/// (GH #758). A mixed iterated+literal subscript is no longer in the
/// conservative family at all -- it classifies `PerElement` (GH #525) and
/// gets exact diagonal-with-pinned-axes edges plus per-(row,
/// full-target-element) scores.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefShape {
    /// `Expr2::Var(source, ...)` — bare variable reference. In an A2A
    /// context with an arrayed source, this is same-element. In a scalar
    /// context with a scalar source, this is a plain scalar dep.
    Bare,
    /// `Expr2::Subscript(source, [literal_elem_or_int_lit, ...])` —
    /// every index is a literal element name or integer literal. The
    /// `Vec<String>` carries the resolved element names per dimension
    /// in source order (canonical lowercase).
    FixedIndex(Vec<String>),
    /// Mixed per-axis access (GH #525, T6 of the shape-expressiveness
    /// design): a subscript with at least one ITERATED axis (a target-
    /// equation iterated-dimension index lined up with the source's axis,
    /// possibly through a positional mapping) and at least one PINNED axis
    /// (a literal element) -- `pop[Region, young]` inside an
    /// A2A-over-`Region` equation. `axes` carries one
    /// [`crate::ltm_agg::AxisRead`] per source axis in declared order.
    ///
    /// Invariants (enforced by `classify_iterated_dim_shape`): no
    /// `Reduced` entries (a non-reducer reference never collapses an
    /// axis); not all-`Pinned` (that canonicalizes to `FixedIndex`) and
    /// not all-`Iterated` paired as the two declared dimension lists pair
    /// (that canonicalizes to `Bare`, whose projection re-derives the pairing
    /// from the lists through `bare_axis_pairing`). An all-`Iterated`
    /// subscript whose pairing only the SUBSCRIPT knows -- a foreign axis
    /// sharing element names with the iterated dimension under no declared
    /// mapping, a transposition the lists would pair the other way -- keeps
    /// its axes here, so the edges and scores land the rows the compiler
    /// resolves rather than a cross-product.
    ///
    /// The element graph emits the diagonal-with-pinned-axes edges
    /// (`pop[r,young] -> row_sum[r]`, never the cross-product); emission
    /// produces one scalar link score per (row, FULL target element),
    /// named `$⁚ltm⁚link_score⁚{from}[{row}]→{to}[{e}]` -- the row is a
    /// function of `e`: project `e` onto the `Iterated` axes (slot-
    /// remapped for mapped pairs), fill `Pinned` axes with their
    /// literals. The loop builder routes every circuit traversing a
    /// `PerElement` edge to the per-circuit scalar path (no Bare A2A
    /// name exists for the hop).
    PerElement { axes: Vec<crate::ltm_agg::AxisRead> },
    /// `Expr2::Subscript(source, indices)` where at least one index is
    /// `IndexExpr2::Wildcard`, or every index is `Wildcard` / `StarRange`
    /// (the reducer-style whole-extent access). A reducer reference with
    /// this shape that `enumerate_agg_nodes` hoisted into a `$⁚ltm⁚agg⁚{n}`
    /// node is routed `ThroughAgg` (the shape is then ignored); a *whole-RHS*
    /// reducer's argument keeps this shape on its `Direct` site, where
    /// `model_element_causal_edges` routes any non-trivial statically-
    /// describable reduce (`row_sum[D1] = SUM(matrix[D1,*])`,
    /// `outf[D1] = MEAN(cube[D1,x,*])`, `total = SUM(pop[nyc,*])`) by its
    /// read slice (GH #752 / GH #765, `ltm_agg::variable_backed_reduce_agg`
    /// -- only the READ rows, matching the per-read-row link scores) and
    /// projects a whole-extent reduce (`total = SUM(population[*])`) to the
    /// conservative reduction / broadcast into the (variable-backed-agg)
    /// target. The not-hoistable dynamic-index reducer carve-out
    /// (`SUM(pop[idx,*])`) is reclassified by `ltm_ir` as `DynamicIndex`
    /// rather than kept here (#514), so a `Direct` `Wildcard` site never
    /// carries an *un*-hoisted sliced reducer.
    Wildcard,
    /// `Expr2::Subscript(source, indices)` where at least one index is
    /// a non-literal expression (`@N`, `Range`, an arbitrary `Expr`, or a
    /// *partial* `StarRange` mixed with literal indices) -- *or* the
    /// not-hoistable dynamic-index reducer carve-out (`SUM(pop[idx,*])`,
    /// reclassified here from `Wildcard` by `ltm_ir` so the conservative
    /// cross-product path is `DynamicIndex`-only in `emit_edges_for_reference`).
    /// Conservative full cross-product. (A hoisted *synthetic*-agg reducer
    /// reference never has routing `Direct` with this shape -- it's
    /// `ThroughAgg`.)
    DynamicIndex,
}

/// Collect element names from a dimension as owned strings.
///
/// Delegates to the canonical implementation in `ltm_augment`.
fn dimension_element_names(dim: &simlin_base::dimensions::Dimension) -> Vec<String> {
    crate::ltm_augment::dimension_element_names(dim)
}

/// Emit element edges for a single AST reference site.
///
/// The AST walker classifies each reference site into a `RefShape` and
/// passes `(from_name, to_name, from_dims, to_dims, shape, target_element)`
/// to this helper, which translates the shape into the appropriate
/// element-level edges and unions them into `element_edges`.
///
/// `target_element` is `Some(elem)` when the reference appears inside an
/// `Ast::Arrayed` per-element expression: the target node set is then
/// pinned to that single element tuple (parsed from `elem`'s comma-
/// separated form for multi-dim arrays). When `None`, the reference
/// applies to every target element according to its shape's normal
/// broadcast/diagonal rule (Scalar/A2A semantics).
///
/// Truth table (matches design plan; rows below assume `target_element`
/// is `None` -- the per-element narrowing only changes which target
/// element names appear on the right-hand side):
/// | `from_dims` | `to_dims`  | `shape`                       | Edges emitted                                 |
/// |-------------|------------|-------------------------------|-----------------------------------------------|
/// | []          | []         | Bare                          | `from -> to`                                  |
/// | []          | non-empty  | Bare                          | `from -> to[d]` for each cartesian d          |
/// | non-empty   | []         | Bare                          | `from[d] -> to` for each cartesian d          |
/// | non-empty   | non-empty (same dims)  | Bare              | `from[d] -> to[d]` per shared element         |
/// | non-empty   | non-empty (partial collapse) | Bare        | `from[d1,d2] -> to[d1]` (delegates to `expand_same_element`)|
/// | non-empty   | non-empty (mapped dims, GH #527) | Bare    | the executed correspondence's rows `from[read(d)] -> to[d]` per target element (`bare_axis_pairing`), else broadcast |
/// | non-empty   | any        | Wildcard / DynamicIndex       | full cross product (NxM)                      |
/// | non-empty   | []         | FixedIndex(elems)             | `from[elems] -> to` (one edge)                |
/// | non-empty   | non-empty  | FixedIndex(elems)             | `from[elems] -> to[d]` for each cartesian d   |
/// | non-empty   | non-empty  | PerElement(axes)              | diagonal-with-pinned-axes: `from[row] -> to[e]` for every target element `e` whose projection onto the Iterated dims is `row`'s slot (broadcast over unshared target dims); GH #525 |
///
/// `FixedIndex` carries the resolved per-dimension element names in
/// source order; multi-dim fixed yields `from[e1,e2]`. Mixed
/// fixed+wildcard subscripts classify upstream as `Wildcard` (or
/// `DynamicIndex`), so this helper does not need to handle a
/// "partial fixed" branch -- it only sees fully-resolved
/// `FixedIndex(elems)` payloads or the conservative full-cross shapes.
///
/// A `ThroughAgg`-routed reference never reaches here -- those are routed
/// through a synthetic aggregate node by `emit_agg_routed_edges` (only the
/// read-slice rows) -- and neither does a variable-backed PARTIAL reducer's
/// `Wildcard` argument (`row_sum[D1] = SUM(matrix[D1,*])`), which the caller
/// routes by its read slice through the same helper (GH #752). After #514
/// the `Direct` not-hoistable-reducer carve-out (`SUM(pop[idx,*])`) is
/// reclassified by the IR as `DynamicIndex`, so a `Wildcard` site reaching
/// here is only a variable-backed WHOLE-EXTENT reducer's argument
/// (`total = SUM(population[*])`, the broadcast `share[R] = SUM(pop[*])`, or
/// a partial reduce whose result axes don't equal the target's dims), a
/// (rare) non-reducer whole-array reference, or a sliced reducer the
/// correspondence declines -- an UNDECLARED pair, a cardinality mismatch, or
/// a `MappedRead` axis (GH #997); a DECLARED mapping is hoisted in either
/// direction since GH #757, an explicit element map included since GH #997.
/// The conservative cross product is sound for the element
/// EDGES in all of those (a superset, never fewer); the declined
/// mapped-reducer cases' link SCORES have no compilable conservative shape,
/// so the emitter skips them loudly and loop scores through the edge are
/// dropped (GH #758, `emit_unscoreable_conservative_edge_warning`).
#[allow(clippy::too_many_arguments)]
fn emit_edges_for_reference(
    from_name: &str,
    to_name: &str,
    from_dims: &[simlin_base::dimensions::Dimension],
    to_dims: &[simlin_base::dimensions::Dimension],
    shape: &RefShape,
    target_element: Option<&str>,
    dim_ctx: &simlin_base::dimensions::DimensionsContext,
    spelling: BareSpelling,
    element_edges: &mut HashMap<String, BTreeSet<String>>,
) {
    let from_is_scalar = from_dims.is_empty();
    let to_is_scalar = to_dims.is_empty();

    // Compute the per-site target node set. With `target_element` set we
    // restrict to a single target; otherwise, we use the full cartesian
    // product. The single-target case mirrors `format_multi_element_name`
    // by accepting comma-separated multi-dim subscripts as-is (the
    // canonical form of `Arrayed`'s element key already matches that).
    let target_nodes: Vec<String> = if to_is_scalar {
        vec![to_name.to_string()]
    } else if let Some(elem) = target_element {
        // The element key from `Ast::Arrayed` is a comma-separated tuple
        // of canonical element names (e.g. "nyc" or "nyc,adult"). Format
        // the target node directly without re-cartesian-producting.
        vec![format!("{}[{}]", to_name, elem)]
    } else {
        cartesian_element_names(to_name, to_dims)
    };

    // Scalar source short-circuits: shape doesn't matter (a scalar source
    // has no subscript form). Either pass-through or broadcast.
    if from_is_scalar {
        for to_node in &target_nodes {
            element_edges
                .entry(from_name.to_string())
                .or_default()
                .insert(to_node.clone());
        }
        return;
    }

    // Arrayed source. The shape determines which source elements appear
    // and how they connect to the target.
    match shape {
        RefShape::Bare => {
            // Same-element semantics. With a scalar target this is a
            // reduction (every from element feeds the single to). With
            // an arrayed target (matching dims), this is the diagonal;
            // with partial-collapse dims, expand_same_element handles
            // the projection.
            //
            // When `target_element` is set (arrayed equation per-element
            // expression), the bare reference still represents same-
            // element semantics: only the source element matching the
            // target element contributes. We delegate to
            // `expand_same_element` and restrict the result to the
            // pinned target node afterward by intersection with
            // `target_nodes`.
            if to_is_scalar {
                for from_elem in cartesian_element_names(from_name, from_dims) {
                    element_edges
                        .entry(from_elem)
                        .or_default()
                        .insert(to_name.to_string());
                }
            } else if target_element.is_some() {
                // Per-element bare reference: the same-element diagonal
                // applies to the single pinned target. We compute the
                // full diagonal into a scratch map and then keep only
                // edges whose target appears in `target_nodes`.
                let mut scratch: HashMap<String, BTreeSet<String>> = HashMap::new();
                expand_same_element(
                    from_name,
                    to_name,
                    from_dims,
                    to_dims,
                    dim_ctx,
                    spelling,
                    &mut scratch,
                );
                let target_set: BTreeSet<String> = target_nodes.iter().cloned().collect();
                for (from_node, tos) in scratch {
                    let filtered: BTreeSet<String> =
                        tos.into_iter().filter(|t| target_set.contains(t)).collect();
                    if !filtered.is_empty() {
                        let entry = element_edges.entry(from_node).or_default();
                        for t in filtered {
                            entry.insert(t);
                        }
                    }
                }
            } else {
                expand_same_element(
                    from_name,
                    to_name,
                    from_dims,
                    to_dims,
                    dim_ctx,
                    spelling,
                    element_edges,
                );
            }
        }
        RefShape::FixedIndex(elems) => {
            // The source is pinned to a single element tuple. Build
            // exactly one source key and emit edges to every target
            // node (which `target_nodes` already narrows when the
            // reference is inside an arrayed per-element expression).
            let from_node = if elems.len() == 1 {
                format_element_name(from_name, &elems[0])
            } else {
                let elem_refs: Vec<&str> = elems.iter().map(String::as_str).collect();
                format_multi_element_name(from_name, &elem_refs)
            };

            let entry = element_edges.entry(from_node).or_default();
            for to_node in &target_nodes {
                entry.insert(to_node.clone());
            }
        }
        RefShape::PerElement { axes } => {
            // GH #525 (T6): the diagonal-with-pinned-axes expansion. The
            // rows come from the SAME `read_slice_rows` derivation the agg
            // machinery uses (invariant I4 of the shape-expressiveness
            // design): a `Pinned` axis is fixed to its literal element, an
            // `Iterated` axis ranges with its slot coordinate tracked
            // (mapping-remapped for a positionally-mapped pair). With no
            // `Reduced` axes (the variant invariant) the rows are 1:1 with
            // slots. Each row feeds exactly the target elements whose
            // projection onto the Iterated target dims equals its slot,
            // broadcasting over target dims the reference does not iterate
            // -- the same shared-dims rule `expand_same_element` applies
            // for `Bare`. The pre-T6 cross-product (`pop[a,young] ->
            // row_sum[b]`) is exactly what this arm exists to kill: those
            // phantom edges minted non-causal loops carrying silent
            // confident scores (~0.245 in the GH #525 repro).
            use crate::ltm_agg::AxisRead;
            let from_dim_element_lists: Vec<Vec<String>> =
                from_dims.iter().map(dimension_element_names).collect();
            // The STRUCTURED derivation, not the comma-joined projection: a
            // canonical element name can itself contain a comma (a quoted XMILE
            // element `"a,b"` canonicalizes to `a,b`, and such a model compiles
            // and runs -- measured), so joining the slot coordinates and
            // re-splitting them here would mis-read one coordinate as two. That
            // would drop the real edge and mint one to a target element that
            // does not exist. `emit_agg_routed_edges` below already reads the
            // structured form; this is the same rule, and neither surface needs
            // the string.
            let rows = crate::db::ltm::read_slice_row_parts(axes, &from_dim_element_lists, dim_ctx);
            // Iterated target dims in slot order; every one must name a
            // target dim for the slot projection to be meaningful (true by
            // construction -- the classifier only mints `Iterated` for the
            // target equation's own iterated dims -- but a mid-edit
            // inconsistency degrades to the conservative cross-product
            // below rather than dropping edges).
            let iter_dims: Vec<&str> = axes
                .iter()
                .filter_map(|a| match a {
                    // Both projected axes contribute a slot coordinate, in axis
                    // order, matching what `read_slice_row_parts` pushes; only
                    // the RULE each uses to resolve its element differs
                    // (GH #997).
                    AxisRead::Iterated { dim, .. } | AxisRead::MappedRead { dim, .. } => {
                        Some(dim.as_str())
                    }
                    AxisRead::Pinned(_) | AxisRead::Reduced { .. } => None,
                })
                .collect();
            let slots_resolve = !to_is_scalar
                && iter_dims
                    .iter()
                    .all(|id| to_dims.iter().any(|d| d.name() == *id));
            if let (Some(rows), true) = (rows, slots_resolve) {
                // Per target-dim position: `Some(j)` when that dim is the
                // j-th slot coordinate, `None` for a broadcast dim.
                let to_dim_slot_pos: Vec<Option<usize>> = to_dims
                    .iter()
                    .map(|d| iter_dims.iter().position(|id| *id == d.name()))
                    .collect();
                let target_set: BTreeSet<&String> = target_nodes.iter().collect();
                for crate::db::ltm::ReadSliceRowParts {
                    row_parts,
                    slot_parts,
                } in &rows
                {
                    let row_refs: Vec<&str> = row_parts.iter().map(String::as_str).collect();
                    let from_node = if row_refs.len() == 1 {
                        format_element_name(from_name, row_refs[0])
                    } else {
                        format_multi_element_name(from_name, &row_refs)
                    };
                    // Candidate elements per target-dim position: the slot
                    // coordinate where the dim is iterated, every element
                    // where it broadcasts.
                    let to_elem_options: Vec<Vec<String>> = to_dims
                        .iter()
                        .zip(&to_dim_slot_pos)
                        .map(|(d, pos)| match pos {
                            Some(j) => vec![slot_parts[*j].clone()],
                            None => dimension_element_names(d),
                        })
                        .collect();
                    let mut to_tuples: Vec<Vec<&str>> = vec![vec![]];
                    for options in &to_elem_options {
                        let mut next = Vec::with_capacity(to_tuples.len() * options.len());
                        for existing in &to_tuples {
                            for opt in options {
                                let mut extended = existing.clone();
                                extended.push(opt.as_str());
                                next.push(extended);
                            }
                        }
                        to_tuples = next;
                    }
                    for to_elems in &to_tuples {
                        let to_node = if to_elems.len() == 1 {
                            format_element_name(to_name, to_elems[0])
                        } else {
                            format_multi_element_name(to_name, to_elems)
                        };
                        // `target_nodes` narrows the target side when the
                        // reference sits in an `Ast::Arrayed` per-element
                        // slot (mirroring the `Bare` arm's intersection).
                        if target_element.is_some() && !target_set.contains(&to_node) {
                            continue;
                        }
                        element_edges
                            .entry(from_node.clone())
                            .or_default()
                            .insert(to_node);
                    }
                }
            } else {
                // Defensive fallback (stale slice invariant / scalar `to` /
                // unresolvable slot dim): the conservative cross-product,
                // a superset of the true reads -- never fewer edges.
                for from_elem in cartesian_element_names(from_name, from_dims) {
                    let entry = element_edges.entry(from_elem).or_default();
                    for to_node in &target_nodes {
                        entry.insert(to_node.clone());
                    }
                }
            }
        }
        RefShape::Wildcard | RefShape::DynamicIndex => {
            // Conservative full cross product over source elements.
            // `target_nodes` already restricts the target side when
            // inside an arrayed per-element expression. `DynamicIndex`
            // here is `arr[i+1]`, a range, or the not-hoistable-reducer
            // carve-out (`SUM(pop[idx,*])`, reclassified from `Wildcard` by
            // the IR); `Wildcard` here is a variable-backed WHOLE-EXTENT
            // reducer's whole-RHS argument (a full reduction feeding every
            // target element), or a rare non-reducer whole-array reference.
            // Hoisted scalar reducers and array-valued RANK helpers are
            // routed through aggregate nodes before they reach this arm: a
            // *synthetic*-agg reducer reference is routed through the agg
            // (`emit_agg_routed_edges`) and a variable-backed PARTIAL
            // reducer's argument is routed by its read slice through the
            // same helper (GH #752), so neither lands on this arm.
            let from_elements = cartesian_element_names(from_name, from_dims);
            for from_elem in &from_elements {
                let entry = element_edges.entry(from_elem.clone()).or_default();
                for to_node in &target_nodes {
                    entry.insert(to_node.clone());
                }
            }
        }
    }
}

/// Generate element-level node names for the cartesian product of all dimensions.
///
/// For a variable `x` with dimensions `[D1, D2]` where D1 = {a, b} and D2 = {1, 2},
/// produces: `["x[a,1]", "x[a,2]", "x[b,1]", "x[b,2]"]`.
///
/// For a single dimension `[D]` where D = {NYC, Boston}, produces:
/// `["x[NYC]", "x[Boston]"]`.
fn cartesian_element_names(
    var_name: &str,
    dims: &[simlin_base::dimensions::Dimension],
) -> Vec<String> {
    if dims.is_empty() {
        return vec![var_name.to_string()];
    }

    // Build element name lists for each dimension
    let dim_elements: Vec<Vec<String>> = dims.iter().map(dimension_element_names).collect();

    // Compute cartesian product
    let mut tuples: Vec<Vec<&str>> = vec![vec![]];
    for elements in &dim_elements {
        let mut new_tuples = Vec::with_capacity(tuples.len() * elements.len());
        for existing in &tuples {
            for elem in elements {
                let mut extended = existing.clone();
                extended.push(elem.as_str());
                new_tuples.push(extended);
            }
        }
        tuples = new_tuples;
    }

    tuples
        .into_iter()
        .map(|elems| {
            if elems.len() == 1 {
                format_element_name(var_name, elems[0])
            } else {
                format_multi_element_name(var_name, &elems)
            }
        })
        .collect()
}

/// How one source axis of a `Bare` read pairs with the target's axes, and
/// which source element each target element reads through the pair -- one
/// entry per source axis, from [`bare_axis_pairing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BareAxis {
    /// Paired with target axis `pos` by name, or as two indexed axes of one
    /// size: the target's i-th element reads the source's i-th.
    Positional(usize),
    /// Paired with target axis `pos` through a declared correspondence:
    /// `reads[i]` is the source element the target's i-th element reads.
    Mapped {
        pos: usize,
        reads: Vec<simlin_base::common::CanonicalElementName>,
    },
    /// No target axis supplies it: the axis is collapsed (iterated but not
    /// projected).
    Collapsed,
}

impl BareAxis {
    /// The target axis this source axis is paired with, if any.
    pub(crate) fn target_pos(&self) -> Option<usize> {
        match self {
            BareAxis::Positional(pos) | BareAxis::Mapped { pos, .. } => Some(*pos),
            BareAxis::Collapsed => None,
        }
    }
}

/// Which of the compiler's two executed rules a `Bare` read follows: the
/// relations its axis pairing consults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BareSpelling {
    /// A read in an equation body -- a bare arrayed name, or an
    /// iterated-dimension subscript. Pass 0 (`compiler::context::lower_pass0`)
    /// and `normalize_subscripts3` pair its axes under
    /// [`simlin_base::dimensions::DirectMappingsOnly`]: a mapping declared on a
    /// PARENT dimension is withheld, so `y[suba] = SUM(src)` over `src[dimb]`
    /// with `dimb -> dima` and `suba` inside `dima` reads all of `src`.
    Equation,
    /// A stock's inflow/outflow reference and its own initial
    /// (`Context::fold_flows`, `compiler::Var::new`), paired by
    /// `get_implicit_subscript_off` under the full `DimensionsContext`,
    /// parent mappings included.
    StockFlow,
}

/// The ONE pairing of a `Bare` read's source axes with its target's axes,
/// read by the element graph ([`expand_same_element`]), by discovery's
/// from-node projection (`ltm_finding::expand_a2a_link_offsets`, through it),
/// by the score admission (`link_scores::link_score_dimensions`), by the
/// dependency pins' bare row (`ltm_augment_post_transform::dep_axis_elements`)
/// and by the classifications that decide a reference is `Bare` at all
/// (`db::ltm_ir`: an iterated-dimension subscript whose lists reproduce its
/// pairing, a reducer's bare argument that pairs with some axis).
///
/// `RefShape::Bare` covers three spellings -- a bare reference in an equation
/// body, an iterated-dimension subscript, and a structural flow-to-stock edge
/// -- and the pairing is what the compiler's own axis matcher gives each of
/// them: [`simlin_base::dimensions::match_axes_partial`] over the two declared
/// dimension lists (exact name, then a declared mapping, then two indexed
/// axes of one size; positional and one-to-one, so a repeated dimension pairs
/// each occurrence with its own axis, as
/// `compiler::subscript::normalize_subscripts3` allocates the active
/// positions), under the relations the spelling's own lowering consults
/// ([`BareSpelling`]). A pair the matcher relates through a declared mapping
/// reads through [`simlin_base::dimensions::DimensionsContext::executed_read_correspondence`];
/// a declared relation the executed rule cannot translate (a positional
/// mapping between different sizes, a common mapping target -- which the
/// compiler reads by ordinal at equal size, the GH #527 class) leaves the
/// axis `Collapsed`, which broadcasts, and the score admission declines it
/// loudly; a superset of edges is harmless where a subset would hide a loop.
///
/// An iterated-dimension subscript can pair axes the dimension lists alone
/// cannot -- `stock[Region]` over an `Other`-declared `stock` that shares
/// element names with `Region` under no mapping -- and
/// `classify_iterated_dim_shape` keeps such a reference `PerElement`, carrying
/// its axes, rather than `Bare`; so a `Bare` site's pairing IS this one, by
/// construction, and the edges, the discovery from-nodes and the score's
/// per-slot reads all name the same rows.
pub(crate) fn bare_axis_pairing(
    from_dims: &[simlin_base::dimensions::Dimension],
    to_dims: &[simlin_base::dimensions::Dimension],
    dim_ctx: &simlin_base::dimensions::DimensionsContext,
    spelling: BareSpelling,
) -> Vec<BareAxis> {
    use simlin_base::dimensions::{
        AxisMatch, AxisRelations, DirectMappingsOnly, axes_of, match_axes_partial,
    };
    let direct = DirectMappingsOnly(dim_ctx);
    let relations: &dyn AxisRelations = match spelling {
        BareSpelling::Equation => &direct,
        BareSpelling::StockFlow => dim_ctx,
    };
    match_axes_partial(&axes_of(from_dims), &axes_of(to_dims), relations)
        .into_iter()
        .enumerate()
        .map(|(i, paired)| match paired {
            Some((pos, AxisMatch::Exact | AxisMatch::BySize)) => BareAxis::Positional(pos),
            Some((pos, AxisMatch::Mapped { .. })) => dim_ctx
                .executed_read_correspondence(
                    to_dims[pos].canonical_name(),
                    from_dims[i].canonical_name(),
                )
                .map_or(BareAxis::Collapsed, |reads| BareAxis::Mapped { pos, reads }),
            // `DimensionsContext` admits no subdimension pairing (see
            // `AxisRelations::is_subdimension`).
            Some((_, AxisMatch::Subdimension)) => {
                unreachable!("DimensionsContext pairs no axes as subdimensions")
            }
            None => BareAxis::Collapsed,
        })
        .collect()
}

/// Expand same-element edges for a `Bare` read: for each source element tuple,
/// the target element tuple(s) that read it under [`bare_axis_pairing`]. A
/// positionally paired axis reads the same index; a mapped axis reads the
/// preimage of the executed correspondence (several target elements under a
/// many-to-one map, none for a source element nothing maps to); a target axis
/// no source axis supplies broadcasts over every element; a collapsed source
/// axis is iterated but not projected.
///
/// Examples:
/// - `from[D1,D2] -> to[D1]`: `from[d1,d2] -> to[d1]` for all `(d1,d2)`
///   (partial collapse).
/// - `from[Region] -> to[State]` with a positional `State→Region` mapping:
///   the diagonal `from[i] -> to[i]`.
/// - `from[Region] -> to[State]` with an explicit element map: the map's
///   rows, `from[map(s)] -> to[s]`.
/// - `from[Region] -> to[State]` with NO mapping and disjoint element names:
///   the conservative broadcast (every source element feeds every target
///   element).
/// - `from[D,D] -> to[D,D]`: each occurrence paired with its own axis, so
///   `from[i,j] -> to[i,j]` -- the cell the compiler reads.
///
/// Besides the element graph (`emit_edges_for_reference`'s `Bare` arm), this
/// is also consumed by discovery's `ltm_finding::expand_a2a_link_offsets`
/// (GH #754) to spell a Bare A2A link score's per-element from-node, so a
/// semantics change here changes which discovery search-graph edges exist --
/// keep the two consumers in mind.
pub(crate) fn expand_same_element(
    from_name: &str,
    to_name: &str,
    from_dims: &[simlin_base::dimensions::Dimension],
    to_dims: &[simlin_base::dimensions::Dimension],
    dim_ctx: &simlin_base::dimensions::DimensionsContext,
    spelling: BareSpelling,
    element_edges: &mut HashMap<String, BTreeSet<String>>,
) {
    let pairing = bare_axis_pairing(from_dims, to_dims, dim_ctx, spelling);
    let mut claimed: Vec<bool> = vec![false; to_dims.len()];
    for axis in &pairing {
        if let Some(pos) = axis.target_pos() {
            claimed[pos] = true;
        }
    }

    // Build element name lists for each dimension
    let from_dim_elements: Vec<Vec<String>> =
        from_dims.iter().map(dimension_element_names).collect();
    let to_dim_elements: Vec<Vec<String>> = to_dims.iter().map(dimension_element_names).collect();
    let to_dim_count = to_dims.len();

    // Compute cartesian product of source elements
    let mut from_tuples: Vec<Vec<usize>> = vec![vec![]];
    for elements in &from_dim_elements {
        let mut new_tuples = Vec::with_capacity(from_tuples.len() * elements.len());
        for existing in &from_tuples {
            for idx in 0..elements.len() {
                let mut extended = existing.clone();
                extended.push(idx);
                new_tuples.push(extended);
            }
        }
        from_tuples = new_tuples;
    }

    for from_indices in &from_tuples {
        // Build source element name
        let from_elems: Vec<&str> = from_indices
            .iter()
            .enumerate()
            .map(|(dim_idx, &elem_idx)| from_dim_elements[dim_idx][elem_idx].as_str())
            .collect();
        let from_node = if from_elems.len() == 1 {
            format_element_name(from_name, from_elems[0])
        } else {
            format_multi_element_name(from_name, &from_elems)
        };

        // Per target position, the candidate element names this source
        // tuple connects to: the same index for a positional pair, the
        // (possibly empty, possibly several-element) preimage of the source
        // element for a mapped one, and every element for an unclaimed
        // (broadcast) position. The target node set is the cartesian product.
        let mut to_elem_options: Vec<Vec<&str>> = to_dim_elements
            .iter()
            .enumerate()
            .map(|(pos, elems)| {
                if claimed[pos] {
                    Vec::new() // filled from the pairing below
                } else {
                    elems.iter().map(String::as_str).collect()
                }
            })
            .collect();
        for (src_dim_idx, axis) in pairing.iter().enumerate() {
            let src_elem_idx = from_indices[src_dim_idx];
            match axis {
                // Two axes of one name (or two indexed axes of one size) list
                // the same elements, so the index carries across.
                BareAxis::Positional(pos) => {
                    to_elem_options[*pos].push(to_dim_elements[*pos][src_elem_idx].as_str());
                }
                BareAxis::Mapped { pos, reads } => {
                    let src_elem = from_dim_elements[src_dim_idx][src_elem_idx].as_str();
                    for (target_idx, read) in reads.iter().enumerate() {
                        if read.as_str() == src_elem {
                            to_elem_options[*pos].push(to_dim_elements[*pos][target_idx].as_str());
                        }
                    }
                }
                BareAxis::Collapsed => {}
            }
        }

        // Cartesian product over the per-position options. An empty
        // option list at any position (an unmapped source element on a
        // Mapped axis) yields no target tuples, i.e. no edges for this
        // source tuple.
        let mut to_tuples: Vec<Vec<&str>> = vec![vec![]];
        for options in to_elem_options.iter().take(to_dim_count) {
            let mut next = Vec::with_capacity(to_tuples.len() * options.len());
            for existing in &to_tuples {
                for &opt in options {
                    let mut extended = existing.clone();
                    extended.push(opt);
                    next.push(extended);
                }
            }
            to_tuples = next;
        }
        if to_tuples.is_empty() {
            // An empty option list at some position emptied the product:
            // this source element feeds no target element. Don't create an
            // empty adjacency entry for it.
            continue;
        }

        let entry = element_edges.entry(from_node).or_default();
        for to_elems in &to_tuples {
            let to_node = if to_dim_count == 0 {
                to_name.to_string()
            } else if to_elems.len() == 1 {
                format_element_name(to_name, to_elems[0])
            } else {
                format_multi_element_name(to_name, to_elems)
            };
            entry.insert(to_node);
        }
    }
}

/// Emit the element edges for a reference routed through a hoisted aggregate
/// node: `source[<read slice>] → agg[<iterated>]` then `agg[<iterated>] →
/// to[e]`, where `from`'s read slice (`agg.source_read_slice(from)`, one
/// [`crate::ltm_agg::AxisRead`] per source axis) decides which source rows
/// feed each agg result slot and `agg.result_dims` (the `Iterated` axes' dims)
/// decides how the agg fans out into `to`.
///
/// The source→slot half is the SINGLE I4 derivation
/// ([`crate::db::ltm::read_slice_row_parts`]): the element-edge emitter reads
/// the row/slot PARTS directly while the link-score emitters read the same
/// derivation through `read_slice_rows`, so the element graph and the link
/// scores agree on which rows feed which slot by construction rather than via
/// two parallel enumerations that could drift (GH #783, invariant I4 of the
/// shape-expressiveness design). The derivation interprets the slice as:
///
/// - A [`crate::ltm_agg::AxisRead::Pinned`] axis fixes one element of the
///   source on that axis.
/// - An [`crate::ltm_agg::AxisRead::Iterated`] axis ranges; its element selects
///   the agg result slot's coordinate for that dimension -- remapped to the
///   corresponding TARGET-dim element via `iterated_axis_slot_elements` when
///   the axis is a positionally-mapped pair (GH #534; identity in the literal
///   case).
/// - A [`crate::ltm_agg::AxisRead::Reduced`] axis ranges over *every* element
///   (each one feeds the same agg result slot) -- or, for a subset-bearing
///   `Reduced` (a proper-subdimension StarRange, GH #766), over only the
///   subset's elements, so an unread row gets no edge into the agg and loop
///   enumeration cannot discover loops through it. For the *element graph* a
///   representative element would suffice for reachability, but emitting one
///   edge per element matches `cross_element_loop_through_sum_reducer`'s
///   whole-extent expectation and the per-element link scores need them all
///   anyway.
///
/// When `read_slice` is all-`Reduced` (`result_dims` empty) the agg is scalar:
/// every source element feeds `agg`, and `agg` broadcasts to every `to`
/// element -- the pre-Phase-4 behavior. `target_element` (a per-element
/// `Ast::Arrayed` slot) pins the `agg → to` half to that single target.
///
/// A VARIABLE-BACKED agg (`is_synthetic == false`, GH #752 -- the target's
/// whole RHS is the reducer, so `agg.name == to_name`) emits only the
/// source→slot half: the slot names ARE `to`'s element nodes, and an agg→to
/// half would emit degenerate `to[e] → to[e]` self-edges. The gate
/// `ltm_agg::variable_backed_reduce_agg` guarantees one of three
/// slot/owner shapes: `result_dims` equal `to`'s dims (the aligned partial
/// reduce -- each slot names a complete `to` element); a scalar-result
/// slice on a SCALAR `to` (the bare agg name IS `to`'s element node); or a
/// scalar-result slice on an ARRAYED `to` (the GH #777 broadcast -- the
/// single value reaches every `to[e]`, so the source→slot half fans each
/// read row out across `to`'s full element set).
///
/// Defensive: when the shared derivation declines -- `read_slice_row_parts`
/// returns `None` because `from`'s read slice doesn't have one entry per
/// source axis (it always should for a hoisted agg whose `sources` include
/// `from` -- `source_read_slice` returns the empty slice for a non-source,
/// which trips the same arity guard) or a mapped `Iterated` axis has no usable
/// slot remap -- fall back to the conservative "every source element → scalar
/// agg" form so a stale invariant can't drop edges. The link-score emitters
/// share this exact decline condition (the same `None`), so their fallback
/// engages in lockstep.
#[allow(clippy::too_many_arguments)]
fn emit_agg_routed_edges(
    from_name: &str,
    to_name: &str,
    from_dims: &[simlin_base::dimensions::Dimension],
    to_dims: &[simlin_base::dimensions::Dimension],
    agg: &crate::ltm_agg::AggNode,
    target_element: Option<&str>,
    dim_ctx: &simlin_base::dimensions::DimensionsContext,
    element_edges: &mut HashMap<String, BTreeSet<String>>,
) {
    // The agg's result-axis dimensions (`AggNode::result_dims`, datamodel-
    // cased), resolved to the `Dimension` objects -- so `cartesian_element_names`
    // / `expand_same_element` and the agg-slot subscripting below can operate
    // on them directly. Scalar reducers usually derive these from target
    // iterated dims; array-valued RANK can also derive them from a ranked source
    // dim or proper StarRange subdimension, so resolve through the project-wide
    // dimension context before falling back to the local source/target dims.
    // `read_slice_ok` keys the source-row layout machinery below off the
    // well-formed slice; it is independent of where the result `Dimension`s
    // come from. The slice is `from`'s OWN (per-source) slice -- empty for a
    // non-source, which fails the arity check and degrades to the conservative
    // fallback.
    let read_slice = agg.source_read_slice(from_name);
    let read_slice_ok = !from_dims.is_empty() && read_slice.len() == from_dims.len();
    let resolve_result_dim = |name: &str| -> Option<simlin_base::dimensions::Dimension> {
        let canon = canonicalize(name);
        dim_ctx
            .get(&simlin_base::common::CanonicalDimensionName::from_raw(
                canon.as_ref(),
            ))
            .cloned()
            .or_else(|| {
                from_dims
                    .iter()
                    .chain(to_dims.iter())
                    .find(|d| d.name() == canon.as_ref())
                    .cloned()
            })
    };
    let iterated_dims: Vec<simlin_base::dimensions::Dimension> = agg
        .result_dims
        .iter()
        .filter_map(|rd| resolve_result_dim(rd))
        .collect();
    debug_assert_eq!(
        iterated_dims.len(),
        agg.result_dims.len(),
        "every agg result dim ({:?}) must resolve to a Dimension carried by `from` ({:?}) or `to` ({:?})",
        agg.result_dims,
        from_dims.iter().map(|d| d.name()).collect::<Vec<_>>(),
        to_dims.iter().map(|d| d.name()).collect::<Vec<_>>(),
    );

    // The agg node name for a given result-slot coordinate tuple. A scalar agg
    // (`iterated_dims` empty) keeps its bare name; an arrayed agg is
    // subscripted with the iterated elements in order.
    let agg_node_name = |slot: &[String]| -> String {
        if slot.is_empty() {
            agg.name.clone()
        } else {
            format!("{}[{}]", agg.name, slot.join(","))
        }
    };

    if from_dims.is_empty() {
        // A *scalar* feeder of the (possibly arrayed) agg -- this arises when
        // the reducer's argument references a scalar variable, e.g.
        // `growth[D1] = base + SUM(matrix[D1,*] * scale)` where `scale` is
        // scalar (the `scale → $⁚ltm⁚agg⁚0` edge). A scalar feeder is not
        // subscripted, so it cannot pick out one agg result slot; it feeds
        // *every* slot. Emit `scale → agg[<each Iterated combo>]` (or
        // `scale → agg` when the agg is scalar), bypassing the `axis_plans`
        // row machinery below (which, fed an empty `from_dims`, would build a
        // single empty `row_elems` and emit a malformed `scale[]` node via
        // `format_multi_element_name(_, &[])`).
        let entry = element_edges.entry(from_name.to_string()).or_default();
        if iterated_dims.is_empty() {
            entry.insert(agg.name.clone());
        } else {
            let mut slots: Vec<Vec<String>> = vec![Vec::new()];
            for d in &iterated_dims {
                let elems = dimension_element_names(d);
                let mut next: Vec<Vec<String>> = Vec::with_capacity(slots.len() * elems.len());
                for slot in &slots {
                    for elem in &elems {
                        let mut s = slot.clone();
                        s.push(elem.clone());
                        next.push(s);
                    }
                }
                slots = next;
            }
            for slot in &slots {
                entry.insert(agg_node_name(slot));
            }
        }
    } else {
        // Source → agg edges. The source rows and the agg result slot each
        // feeds come from the SINGLE I4 derivation (`read_slice_row_parts`):
        // a `Pinned` axis is fixed to one element; an `Iterated` or `Reduced`
        // axis ranges over every element (a `Reduced` over its subset for a
        // proper-subdimension StarRange, GH #766); each `Iterated` axis
        // contributes one slot coordinate, remapped to the source element's
        // corresponding TARGET-dim element for a positionally-MAPPED pair
        // (GH #534). The element-edge emitter reads the row/slot PARTS
        // directly (to `format_element_name` the row and subscript the agg
        // node); the link-score emitters read the SAME derivation through
        // `read_slice_rows`, so the two surfaces cannot drift (GH #783).
        let from_dim_element_lists: Vec<Vec<String>> =
            from_dims.iter().map(dimension_element_names).collect();
        // `None` exactly when `read_slice_ok` is false (the arity check is
        // identical: `from_dim_element_lists.len() == from_dims.len()`) or a
        // mapped `Iterated` axis has no usable slot remap -- the latter cannot
        // happen for a slice `compute_read_slice` accepted (both gate on
        // `iterated_axis_slot_elements` over the same salsa dimension context),
        // but a stale invariant degrades to the conservative fallback rather
        // than emitting mis-slotted edges. The condition is byte-equivalent to
        // the pre-#783 `planned`/`read_slice_ok` gate.
        let rows = if read_slice_ok {
            crate::db::ltm::read_slice_row_parts(read_slice, &from_dim_element_lists, dim_ctx)
        } else {
            None
        };
        debug_assert!(
            !read_slice_ok || rows.is_some(),
            "every Iterated axis accepted by compute_read_slice must have a slot remap"
        );
        // The BROADCAST case (GH #777): a VARIABLE-BACKED agg whose result
        // is scalar (`iterated_dims` empty, every `slot_parts` empty) but
        // whose owner `to` is ARRAYED -- `share[Region] = SUM(pop[nyc,*])`,
        // a Pinned/subset slice with no `Iterated` axis. The single scalar
        // reducer value broadcasts over every `to` element, so each read row
        // feeds `to[e]` for EVERY `e` (the same slice value reaches every
        // slot). Without this fan-out the row edges would land on the bare
        // `agg_node_name(&[])` node (`share`), which does not exist for an
        // arrayed variable (all its element nodes are subscripted), so the
        // edges would dangle and loops through the reducer would vanish from
        // enumeration. The full target element set is the broadcast slot
        // set; it is independent of `from`'s rows, so the RELATED-dim
        // (`share[Region]`) and DISJOINT-dim (`share[D9]`) spellings fan out
        // identically. The matching per-(row, e) link scores come from
        // `try_cross_dimensional_link_scores`' broadcast-reduce branch.
        let broadcast_targets: Option<Vec<String>> =
            (!agg.is_synthetic && agg.result_dims.is_empty() && !to_dims.is_empty())
                .then(|| cartesian_element_names(to_name, to_dims));
        if agg.array_valued_rank {
            let rank_dim_element_lists: Vec<Vec<String>> =
                iterated_dims.iter().map(dimension_element_names).collect();
            let fallback_slots = crate::ltm_agg::cartesian_element_parts(&rank_dim_element_lists);
            if let Some(rows) = rows {
                for crate::db::ltm::ReadSliceRowParts {
                    row_parts,
                    slot_parts,
                } in &rows
                {
                    let from_node = if row_parts.len() == 1 {
                        format_element_name(from_name, &row_parts[0])
                    } else {
                        let refs: Vec<&str> = row_parts.iter().map(String::as_str).collect();
                        format_multi_element_name(from_name, &refs)
                    };
                    let rank_slots = crate::ltm_agg::rank_output_slot_parts_for_row(
                        read_slice,
                        &rank_dim_element_lists,
                        slot_parts,
                    )
                    .unwrap_or_else(|| fallback_slots.clone());
                    let entry = element_edges.entry(from_node).or_default();
                    for slot in &rank_slots {
                        entry.insert(agg_node_name(slot));
                    }
                }
            } else {
                for from_node in cartesian_element_names(from_name, from_dims) {
                    let entry = element_edges.entry(from_node).or_default();
                    for slot in &fallback_slots {
                        entry.insert(agg_node_name(slot));
                    }
                }
            }
        } else if let Some(rows) = rows {
            for crate::db::ltm::ReadSliceRowParts {
                row_parts,
                slot_parts,
            } in &rows
            {
                let from_node = if row_parts.len() == 1 {
                    format_element_name(from_name, &row_parts[0])
                } else {
                    let refs: Vec<&str> = row_parts.iter().map(String::as_str).collect();
                    format_multi_element_name(from_name, &refs)
                };
                let entry = element_edges.entry(from_node).or_default();
                match &broadcast_targets {
                    Some(targets) => {
                        for t in targets {
                            entry.insert(t.clone());
                        }
                    }
                    None => {
                        entry.insert(agg_node_name(slot_parts));
                    }
                }
            }
        } else {
            // Conservative fallback (a stale arity/remap invariant only --
            // `read_slice_row_parts` declined). For a VARIABLE-BACKED
            // *arrayed* agg the bare `agg_node_name(&[])` is a node that does
            // not exist in the element graph (an arrayed variable's nodes are
            // all subscripted), so it would dangle and drop loops -- thus the
            // BROADCAST owner (GH #777) fans to its full target element set
            // here too (matching the primary arm above), and only a SCALAR
            // variable-backed owner (the section-6 scalar-result admission,
            // whose bare name IS its element node) keeps the bare-agg
            // fallback. Unreachable by construction today
            // (`variable_backed_reduce_agg` only admits well-formed slices
            // whose Iterated remaps exist, and the debug_assert above pins
            // the remap invariant); the broadcast slice (Pinned/Reduced only)
            // always derives rows. The scalar slot (`&[]`) makes
            // `agg_node_name` the bare agg name, matching the pre-#783
            // `n_iterated == 0` enumeration.
            for from_node in cartesian_element_names(from_name, from_dims) {
                let entry = element_edges.entry(from_node).or_default();
                match &broadcast_targets {
                    Some(targets) => {
                        for t in targets {
                            entry.insert(t.clone());
                        }
                    }
                    None => {
                        entry.insert(agg_node_name(&[]));
                    }
                }
            }
        }
    }

    // A VARIABLE-BACKED agg IS the target (`agg.name == to_name`, GH #752):
    // the source→slot edges above already land on real `to[<slot>]` element
    // nodes, and an agg→to half would only emit degenerate `to[e] → to[e]`
    // self-edges (spurious 1-cycles for Johnson). Only synthetic aggs need
    // the second half.
    if !agg.is_synthetic {
        debug_assert_eq!(
            agg.name, to_name,
            "a variable-backed agg routed through emit_agg_routed_edges must be the target itself"
        );
        return;
    }

    // Agg → to edges. With no `Iterated` axes the agg is scalar and broadcasts
    // to every target element (or the single pinned target). Otherwise the agg
    // is arrayed over `iterated_dims`; it fans into `to` by the same
    // same-element-on-shared-dims projection a `Bare` reference would
    // (`expand_same_element`). A reducer's agg is so only under an A2A target;
    // a rank's is over what it ranks, whatever asks for it.
    if iterated_dims.is_empty() {
        let to_nodes: Vec<String> = if to_dims.is_empty() {
            vec![to_name.to_string()]
        } else if let Some(elem) = target_element {
            vec![format!("{to_name}[{elem}]")]
        } else {
            cartesian_element_names(to_name, to_dims)
        };
        let entry = element_edges.entry(agg.name.clone()).or_default();
        for to_node in to_nodes {
            entry.insert(to_node);
        }
    } else {
        // Arrayed agg → arrayed `to`: project per the `Bare` arm.
        // `expand_same_element` formats source nodes as `name[elems]`, so
        // passing the agg's real name lands the edges on `agg[<slot>]`.
        //
        // A target with no dimensions reads a rank whole, inside a function that
        // takes an array (`VECTOR SELECT(RANK(v[*], 1), ..)`), so every slot
        // leads to it.
        if to_dims.is_empty() {
            for slot in cartesian_element_names(&agg.name, &iterated_dims) {
                let targets = element_edges.entry(slot).or_default();
                targets.insert(to_name.to_string());
            }
            return;
        }
        // The agg's result dims are the target equation's own iterated dims
        // (for a MAPPED iterated axis, GH #534, `result_dims` carries the
        // TARGET dim of the pair -- the slot remap happened on the
        // source→agg side above), so the name-match path applies; `dim_ctx`
        // still backs `expand_same_element`'s own mapped-Bare diagonal for
        // any remaining differently-named axes.
        let mut edges = HashMap::new();
        expand_same_element(
            &agg.name,
            to_name,
            &iterated_dims,
            to_dims,
            dim_ctx,
            BareSpelling::Equation,
            &mut edges,
        );
        // The equation of one element has the edges into that element alone.
        let target = target_element.map(|element| format!("{to_name}[{element}]"));
        for (from, to_nodes) in edges {
            let to_nodes: BTreeSet<String> = to_nodes
                .into_iter()
                .filter(|node| target.as_ref().is_none_or(|target| node == target))
                .collect();
            if !to_nodes.is_empty() {
                element_edges.entry(from).or_default().extend(to_nodes);
            }
        }
    }
}

/// Deduplicated loop circuits in an indexed form.
///
/// Flat `Vec<Vec<String>>` was O(circuits × path_len) in owned-string
/// allocations, which dominated RSS on dense graphs like WRLD3 where a
/// single 166-node SCC produced ~1.86M circuits × 47 nodes ≈ 87M strings
/// over only ~166 distinct names.  The indexed form keeps a single shared
/// `names` table (one `String` per unique node) plus `circuits` as
/// `Vec<Vec<u32>>`; reconstructing named circuits is a one-liner lookup.
///
/// Consumers that need the legacy `Vec<Vec<String>>` view can call
/// [`LoopCircuitsResult::to_named_circuits`].  Prefer
/// [`LoopCircuitsResult::circuit_names`] or direct index iteration when
/// you only need to read the names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopCircuitsResult {
    /// Unique variable names referenced by any circuit.  The integer
    /// values inside `circuits` index into this vector.  Names are in
    /// the canonical (lex-sorted) node ordering produced by the indexed
    /// enumerator so identical models deterministically produce identical
    /// results -- a prerequisite for salsa's pointer-equal caching.
    pub names: Vec<String>,
    /// Each circuit is a deduplicated sequence of indices into `names`.
    /// Circuits are emitted in the enumerator's deterministic order.
    pub circuits: Vec<Vec<u32>>,
    /// `true` when enumeration was abandoned because it would have emitted
    /// more than [`crate::ltm::MAX_LTM_CIRCUITS`] elementary circuits (a
    /// dense SCC defeats the node-count gate -- circuit count is
    /// super-exponential in density, not node count). `names`/`circuits`
    /// are empty in that case: the LTM mode gate flips the model to
    /// discovery, so a partial circuit list would never be consumed and
    /// keeping it would only pin memory.
    pub truncated: bool,
}

impl LoopCircuitsResult {
    /// Number of circuits.  Convenience wrapper around `circuits.len()`.
    pub fn len(&self) -> usize {
        self.circuits.len()
    }

    /// True when no circuits were found (or the enumerator exhausted its
    /// budget and returned an empty placeholder).
    pub fn is_empty(&self) -> bool {
        self.circuits.is_empty()
    }

    /// Iterate the variable names of circuit `idx` as `&str` slices
    /// without allocating a per-node `String`.
    ///
    /// Panics if `idx >= self.len()`, matching the behavior of a direct
    /// `self.circuits[idx]` index.
    pub fn circuit_names(&self, idx: usize) -> impl Iterator<Item = &str> {
        self.circuits[idx]
            .iter()
            .map(|&i| self.names[i as usize].as_str())
    }

    /// Materialize the legacy `Vec<Vec<String>>` view.  Allocates one
    /// `String` per referenced node; only use in tests or at API
    /// boundaries that require owned strings -- prefer `circuit_names`
    /// or index-based iteration otherwise.
    pub fn to_named_circuits(&self) -> Vec<Vec<String>> {
        self.circuits
            .iter()
            .map(|c| c.iter().map(|&i| self.names[i as usize].clone()).collect())
            .collect()
    }
}

/// A detected feedback loop with polarity and deterministic ID.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectedLoop {
    /// Deterministic ID: r1, r2, ... (reinforcing/mostly-reinforcing),
    /// b1, b2, ... (balancing/mostly-balancing), u1, u2, ... (undetermined).
    pub id: String,
    /// Variable names in the loop, in circuit order.
    pub variables: Vec<String>,
    /// Loop polarity.
    pub polarity: DetectedLoopPolarity,
    /// Polarity-confidence ratio in `[0.0, 1.0]`.
    ///
    /// For the structural pipeline (`model_detected_loops`), this is `1.0`
    /// when every link in the loop has a determined sign and `0.0` when any
    /// link is unknown (the U case).  When runtime loop scores feed into
    /// classification (e.g. via [`crate::ltm::LoopPolarity::from_runtime_scores`]),
    /// the ratio comes from `|r - |b|| / (r + |b|)` over the loop-score
    /// series and can take values strictly between 0 and 1, distinguishing
    /// `Rux`/`Bux` ("mostly R/B") from `U`.
    pub polarity_confidence: f64,
    /// The user-supplied name for a modeler-pinned loop (id `pin{n}`), or
    /// `None` for an automatically-enumerated loop. Lets a caller map a pinned
    /// loop's stable `pin{n}` id back to the human label it was pinned under.
    pub name: Option<String>,
    /// RESULT-SCOPED cycle-partition index into [`DetectedLoopsResult::partitions`],
    /// or `None` for a loop whose stocks resolve to no parent-level partition
    /// (a pure module-internal loop).  A single index suffices because a
    /// feedback loop's stocks form one strongly-connected set and therefore
    /// belong to exactly one cycle partition (mirroring the discovery
    /// `FoundLoop::partition` / `LoopSummary::partition` shape); for an A2A
    /// loop -- whose element slots CAN fall in different partitions when the
    /// dimension is element-wise uncoupled -- this is the first resolving
    /// slot's partition, and the scored surface's
    /// `LtmVariablesResult::loop_partitions[id]` carries the full per-slot
    /// vector (see `resolve_loop_partitions`).  Indices are
    /// dense and assigned in first-appearance order over this result's final
    /// loop list -- they identify partitions *within one detected-loops result
    /// only* and are NOT stable across runs or model edits (the underlying SCC
    /// numbering renumbers when stocks are added or renamed).  Consumers that
    /// need a durable identity should key on the partition's stock-name set
    /// instead.  Both this exhaustive surface and the discovery surface
    /// (`ltm_finding`) compute partitions over the ELEMENT-level stock graph
    /// (`pop[nyc]`; plain names for scalar models -- GH #746), so the stock
    /// set is a usable cross-surface key for scalar and arrayed models alike.
    pub partition: Option<usize>,
}

/// A detected loop's polarity: [`crate::ltm::LoopPolarity`], under the name
/// the structural surface's consumers import. The structural
/// `model_detected_loops` pipeline never produces `MostlyReinforcing` or
/// `MostlyBalancing` -- it has no runtime data -- but downstream consumers
/// must handle them when the detected loops are enriched with simulated
/// scores (`reclassify_loops_from_results`).
///
/// Never replace this alias with an enum of its own: a second five-variant
/// vocabulary needs a conversion at every boundary between the two, and each
/// conversion is a place a variant can be mislabeled.
pub type DetectedLoopPolarity = crate::ltm::LoopPolarity;

/// Result of full loop detection with polarity and IDs.
///
/// `Eq` cannot be derived because each `DetectedLoop` carries an `f64`
/// `polarity_confidence`; use `PartialEq` for value comparison and the
/// existing structural fields (`id`, `variables`, `polarity`) when an
/// equivalence on a stable subset is required.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectedLoopsResult {
    pub loops: Vec<DetectedLoop>,
    /// The cycle partitions referenced by `loops` (each loop's `partition`
    /// indexes this list).  Dense, in first-appearance order over the final
    /// loop list; result-scoped.  Reuses the discovery surface's
    /// [`crate::ltm_finding::DiscoveredPartition`] so the two surfaces report
    /// partitions in the same shape -- and, since GH #746, at the same
    /// ELEMENT granularity (`model_element_cycle_partitions`; `pop[nyc]`,
    /// plain names for scalar models), so the partition stock SETS are a
    /// usable cross-surface key for scalar and arrayed models alike.
    pub partitions: Vec<crate::ltm_finding::DiscoveredPartition>,
}

/// Stock-to-stock cycle partitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CyclePartitionsResult {
    pub partitions: Vec<Vec<String>>,
    pub stock_partition: HashMap<String, usize>,
}

/// Construct a lightweight CausalGraph from a CausalEdgesResult.
/// Variables and module_graphs are empty -- suitable for graph algorithms
/// (circuit finding, SCC computation) but not for polarity analysis.
pub fn causal_graph_from_edges(result: &CausalEdgesResult) -> crate::ltm::CausalGraph {
    let edges: IdentMap<Ident<Canonical>, Vec<Ident<Canonical>>> = result
        .edges
        .iter()
        .map(|(from, tos)| {
            (
                Ident::new(from),
                tos.iter().map(|t| Ident::new(t)).collect(),
            )
        })
        .collect();
    let stocks: IdentSet<Ident<Canonical>> = result.stocks.iter().map(|s| Ident::new(s)).collect();

    crate::ltm::CausalGraph::new(edges, stocks)
}

/// Build a full CausalGraph with variables populated for polarity analysis
/// and module_graphs populated for module-containing loops.
///
/// For each dynamic module referenced by the model, recursively builds
/// the sub-model's causal graph so that polarity calculation and stock
/// enrichment can traverse module boundaries.
pub fn causal_graph_with_modules(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> crate::ltm::CausalGraph {
    let mut graph = causal_graph_from_edges(model_causal_edges(db, model, project));
    let (variables, module_outputs_read, module_graphs) =
        model_variables_and_module_graphs(db, model, project);
    graph.variables = variables;
    graph.module_outputs_read = module_outputs_read;
    graph.module_graphs = module_graphs;
    graph
}

/// The `(variables, module_outputs_read, module_graphs)` maps a CausalGraph
/// carries for polarity analysis, stock enrichment, and the GH #698
/// per-exit-port recompute.
type CausalGraphModuleData = (
    Arc<crate::variable::LoweredVariableMap>,
    Arc<ModuleOutputsRead>,
    IdentMap<Ident<Canonical>, Box<crate::ltm::CausalGraph>>,
);

/// Build the maps a CausalGraph needs for polarity analysis, stock
/// enrichment, and the discovery-mode per-exit-port pathway recompute (GH
/// #698) -- shared by `causal_graph_with_modules` (which pairs them with a
/// variable-level edge set) and `causal_graph_from_element_edges_with_modules`
/// (which pairs them with an element-level edge set). The element-level graph
/// names its module nodes by the bare module instance name, the same key
/// `module_graphs`, `module_outputs_read` and the module `Variable` use, so
/// the recompute resolves a module hop either way.
///
/// A sub-graph is built for EVERY referenced sub-model, not only stockful
/// dynamic modules: a stockless *passthrough* with an input->output pathway
/// emits `$⁚ltm⁚path⁚{port}⁚{idx}` vars, and the recompute recovers their exit
/// ports from this sub-graph. A pathless module's sub-graph enumerates no
/// pathways, so it is harmless; stock enrichment over a stockless sub-graph
/// finds no stocks.
///
/// Sub-graphs are built recursively -- each carries the graphs of ITS
/// instances -- so a pathway through a nested instance (a user module
/// wrapping a SMOOTH) is signed one level down by the same rule
/// (`CausalGraph::module_input_polarity`). The recursion is bounded by the
/// same gate `model_detected_loops` applies: a model the project's module
/// graph reaches a cycle from gets no sub-graphs at all (its cycle is the
/// model error the diagnostics pass reports, GH #806). That gate reads only
/// explicit instances, which is sound here for the reason
/// `project_module_graph` documents: the implicit instances the recursion
/// also follows target stdlib and macro models, which never instantiate a
/// user model, so no cycle closes through them.
fn model_variables_and_module_graphs(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> CausalGraphModuleData {
    let edges_result = model_causal_edges(db, model, project);
    let variables = model_lowered_variables(db, model, project);

    let mut module_graphs: IdentMap<Ident<Canonical>, Box<crate::ltm::CausalGraph>> =
        IdentMap::default();
    let reaches_a_cycle = crate::db::project_module_graph(db, project)
        .cycle_error_from(model.name(db))
        .is_some();
    if !reaches_a_cycle {
        let project_models = project.models(db);
        for (module_var_name, sub_model_name) in &edges_result.dynamic_modules {
            if let Some(sub_source_model) = project_models.get(sub_model_name.as_str()) {
                let sub_edges_result = model_causal_edges(db, *sub_source_model, project);
                let mut sub_graph = causal_graph_from_edges(sub_edges_result);
                let (sub_variables, sub_outputs_read, nested) =
                    model_variables_and_module_graphs(db, *sub_source_model, project);
                sub_graph.variables = sub_variables;
                sub_graph.module_outputs_read = sub_outputs_read;
                sub_graph.module_graphs = nested;
                module_graphs.insert(Ident::new(module_var_name), Box::new(sub_graph));
            }
        }
    }

    (
        variables,
        Arc::clone(&edges_result.module_outputs_read),
        module_graphs,
    )
}

/// Element-level CausalGraph (as [`causal_graph_from_element_edges`]) ENRICHED
/// with the `variables` + `module_graphs` maps for referenced sub-models, so
/// the discovery-mode per-exit-port pathway recompute (GH #698) can fire on the
/// production analysis path. `dynamic_modules` (the dt-collapsed module
/// classification) names module instances by their bare instance name, the
/// same key the element-level edges use for a module node, so the recompute's
/// `module_graph(module_name)` / `variables().get(module_name)` lookups resolve.
pub fn causal_graph_from_element_edges_with_modules(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    element_edges: &ElementCausalEdgesResult,
) -> crate::ltm::CausalGraph {
    let mut graph = causal_graph_from_element_edges(element_edges);
    let (variables, module_outputs_read, module_graphs) =
        model_variables_and_module_graphs(db, model, project);
    graph.variables = variables;
    graph.module_outputs_read = module_outputs_read;
    graph.module_graphs = module_graphs;
    graph
}

/// Build the causal edge structure for a model from salsa-tracked
/// dependency sets and structural variable info.
///
/// Reads `variable_direct_dependencies` under the input-agnostic empty
/// `ModuleInputSet` (establishing salsa dep on dep sets) and
/// `parse_source_variable` (for implicit variable details like module input
/// refs) -- the one parse memo every consumer shares. The dependency sets are
/// the input-agnostic ones on purpose: an instantiated sub-model's compile
/// graph selects the live `isModuleInput` branch per input set, while the
/// causal graph has no instance in hand and sees every branch. Salsa
/// backdating ensures that when equation text changes without changing the
/// resulting edge structure, the cached result is reused and downstream graph
/// algorithms are skipped.
///
/// An INIT-only capture is no causal node. It is populated once, in initials,
/// and the `INIT` that reads it takes the frozen snapshot, so neither the
/// names its body reads nor the variable that snapshots it are linked to it
/// per step: an edge through it would score a slot nothing writes after
/// initials -- the slot the results map hides for that reason
/// (`db::layout::flattened_offsets`). A `PREVIOUS` capture, or one shared by
/// both consumers, is refreshed every step and stays a node.
///
/// A module instance's input source is an edge into it only where a port it
/// binds is read per step inside the sub-model ([`init_only_sources`]): the
/// initial-value argument of a `SMTH1` or a `DELAY3` sets a stock's initial
/// value and nothing after, so it is no more a causal input of the instance
/// than a stock's initial-value equation is of the stock.
#[salsa::tracked(returns(ref))]
pub fn model_causal_edges(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> CausalEdgesResult {
    let source_vars = model.variables(db);
    let empty_inputs = ModuleInputSet::empty(db);
    let init_captures: HashSet<String> = source_vars
        .values()
        .flat_map(|source_var| {
            variable_direct_dependencies(db, *source_var, project, empty_inputs)
                .implicit_vars
                .iter()
                .filter(|iv| iv.capture_kind == Some(CaptureKind::Init))
                .map(|iv| iv.name.clone())
        })
        .collect();
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut stocks = BTreeSet::new();
    let mut dynamic_modules = HashMap::new();
    let mut module_outputs_read: ModuleOutputsRead = HashMap::new();
    let mut start_only_inputs: BTreeSet<(String, String)> = BTreeSet::new();
    // Which ports a sub-model reads per step is read off its own causal
    // edges, a query that reaches this one under a module cycle; under one,
    // every input source stays an edge.
    let follows_ports = super::project_module_graph(db, project)
        .cycle_error_from(model.name(db))
        .is_none();
    let every_source: HashSet<String> = HashSet::new();

    // The dt-phase reads of one node, as edges into it, less `not_read`: the
    // input sources of a module instance that bind only ports nothing reads
    // per step. A read of an INIT-only capture is a read of a snapshot: no
    // edge. A module instance's read of its own output (a Stella import wires
    // those as inputs) is no edge either; a local self-read stays, as every
    // read of a local name does.
    fn record_reads(
        edges: &mut BTreeMap<String, BTreeSet<String>>,
        module_outputs_read: &mut ModuleOutputsRead,
        init_captures: &HashSet<String>,
        not_read: &HashSet<String>,
        reader: &str,
        deps: &DepRefs,
    ) {
        for dep in deps.phase(DepPhase::Dt) {
            let node = dep.target.head();
            if not_read.contains(node.as_str()) {
                continue;
            }
            if dep.target.is_local() {
                if init_captures.contains(node.as_str()) {
                    continue;
                }
            } else {
                if node.as_str() == reader {
                    continue;
                }
                module_outputs_read
                    .entry(reader.to_string())
                    .or_default()
                    .insert(dep.target.clone());
            }
            edges
                .entry(node.as_str().to_string())
                .or_default()
                .insert(reader.to_string());
        }
    }

    for (name, source_var) in source_vars.iter() {
        let deps = variable_direct_dependencies(db, *source_var, project, empty_inputs);
        match source_var.kind(db) {
            SourceVariableKind::Stock => {
                stocks.insert(name.clone());
                for flow in source_var
                    .inflows(db)
                    .iter()
                    .chain(source_var.outflows(db).iter())
                {
                    let canonical_flow = canonicalize(flow).into_owned();
                    edges
                        .entry(canonical_flow)
                        .or_default()
                        .insert(name.clone());
                }
            }
            SourceVariableKind::Module => {
                // A module instance's dependencies are the sources feeding
                // its input ports.
                let model_name = source_var.model_name(db);
                let not_read = if follows_ports {
                    init_only_sources(
                        db,
                        model,
                        project,
                        name,
                        model_name,
                        source_var.module_refs(db),
                    )
                } else {
                    HashSet::new()
                };
                start_only_inputs
                    .extend(not_read.iter().map(|source| (source.clone(), name.clone())));
                record_reads(
                    &mut edges,
                    &mut module_outputs_read,
                    &init_captures,
                    &not_read,
                    name,
                    &deps.deps,
                );
                if !model_name.is_empty() {
                    dynamic_modules.insert(name.clone(), model_name.clone());
                }
            }
            _ => record_reads(
                &mut edges,
                &mut module_outputs_read,
                &init_captures,
                &every_source,
                name,
                &deps.deps,
            ),
        }

        // The helpers the parse synthesized: a module instance (from
        // SMOOTH/DELAY expansion) is a node like an explicit one; a capture or
        // a hoisted call argument is an aux, unless it is an INIT-only capture,
        // which is no causal node.
        for implicit in &deps.implicit_vars {
            let mut not_read = HashSet::new();
            if implicit.is_module {
                if let Some(model_name) = &implicit.model_name {
                    dynamic_modules.insert(implicit.name.clone(), model_name.clone());
                    if follows_ports {
                        let references = super::parse_source_variable(db, *source_var, project)
                            .implicit_vars
                            .iter()
                            .find(|helper| canonicalize(helper.ident()) == implicit.name)
                            .and_then(|helper| helper.module())
                            .map(|instance| instance.references.as_slice())
                            .unwrap_or_default();
                        not_read = init_only_sources(
                            db,
                            model,
                            project,
                            &implicit.name,
                            model_name,
                            references,
                        );
                        start_only_inputs.extend(
                            not_read
                                .iter()
                                .map(|source| (source.clone(), implicit.name.clone())),
                        );
                    }
                }
            } else if init_captures.contains(&implicit.name) {
                continue;
            }
            record_reads(
                &mut edges,
                &mut module_outputs_read,
                &init_captures,
                &not_read,
                &implicit.name,
                &implicit.deps,
            );
        }
    }

    prune_unread_edges(db, model, project, &mut edges);

    CausalEdgesResult {
        edges,
        stocks,
        dynamic_modules,
        module_outputs_read: Arc::new(module_outputs_read),
        start_only_inputs,
    }
}

/// Drop the edges into a variable that the describers see it not read.
///
/// The edges are the variables' dependency sets, taken from each equation as
/// written. Loop analysis describes an arrayed variable as the equations of
/// its elements with every read pinned to the element it reads, and a
/// per-element helper by its element's body
/// (`model_lowered_variables`); pinned, a branch the element's position
/// decides is the branch it takes (`IF Age = 1`), and a read that comes to no
/// element reads nothing. A name such a body does not read is no influence
/// on the variable -- the compiled element does not read it either -- and an
/// edge for it would ask for a link score of a read that is not there. Only a
/// variable the describers see otherwise than as written is pruned.
fn prune_unread_edges(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    edges: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let lowered = model_lowered_variables(db, model, project);
    let dims = super::project_converted_dimensions(db, project);
    let source_vars = model.variables(db);
    let mut reads_of: HashMap<String, HashSet<String>> = HashMap::new();
    for (name, view) in lowered.iter() {
        let written: Option<std::sync::Arc<crate::variable::Variable>> =
            match source_vars.get(name.as_str()) {
                Some(source_var) => Some(std::sync::Arc::clone(
                    &lowered_source_variable(db, *source_var, model, project).variable,
                )),
                None => lowered_implicit_variable(db, model, project, name.as_str().to_string())
                    .as_ref()
                    .map(|memo| std::sync::Arc::clone(&memo.variable)),
            };
        let is_view = written.is_some_and(|written| !std::sync::Arc::ptr_eq(&written, view));
        if !is_view || !matches!(view.kind, crate::variable::VarKind::Aux { .. }) {
            continue;
        }
        let mut reads = HashSet::new();
        for ast in [view.ast(), view.init_ast()].into_iter().flatten() {
            for ident in crate::variable::identifier_set(ast, dims, None) {
                let head = ident
                    .as_str()
                    .split('\u{00B7}')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                reads.insert(head);
            }
        }
        reads_of.insert(name.as_str().to_string(), reads);
    }
    for (from, readers) in edges.iter_mut() {
        readers.retain(|reader| {
            reads_of
                .get(reader)
                .is_none_or(|reads| reads.contains(from.as_str()))
        });
    }
    edges.retain(|_, readers| !readers.is_empty());
}

/// The input sources of the module instance `instance` of `model`, each by the
/// node it would be an edge from, that bind only ports no variable of the
/// sub-model `target_model` reads as the run goes: ports with no reader in the
/// sub-model's own causal edges. Whatever reads such a port reads it at the
/// start (a stock's initial value, which is no causal edge), so its source
/// moves nothing in the instance after the first step. An edge from it would be a
/// link that transmits no change, which loop discovery finds loops through:
/// the port has no pathway to an output, so the link's score is the black-box
/// unit transfer of `db::module_link_score_equation`, of magnitude one
/// whenever the source and the instance's output both move.
///
/// A source that also binds a port read per step, or whose reference binds no
/// port, keeps its edge. The port a reference binds is
/// `assemble::module_input_set`'s, the rule the instance is compiled and wired
/// by. A sub-model the project does not have yields none.
///
/// Reads the sub-model's `model_causal_edges`, so the caller rules out a
/// module cycle through `model` first.
fn init_only_sources(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    instance: &str,
    target_model: &str,
    references: &[datamodel::ModuleReference],
) -> HashSet<String> {
    let Some(sub_model) = project
        .models(db)
        .get(canonicalize(target_model).as_ref())
        .copied()
    else {
        return HashSet::new();
    };
    let sub_edges = model_causal_edges(db, sub_model, project);
    let scope = super::DepScope {
        db,
        model: Some(model),
        project,
        own_helpers: &[],
    };
    let prefix = super::assemble::module_input_prefix(instance);
    let (mut read, mut init_only) = (HashSet::new(), HashSet::new());
    for reference in references {
        let source = scope
            .resolve(&Ident::new(&reference.src))
            .head()
            .as_str()
            .to_string();
        let port = super::assemble::module_input_set(
            &prefix,
            std::iter::once((&reference.src, &reference.dst)),
        );
        let read_per_step = port.iter().next().is_none_or(|port| {
            sub_edges
                .edges
                .get(port.as_str())
                .is_some_and(|readers| !readers.is_empty())
        });
        if read_per_step {
            read.insert(source);
        } else {
            init_only.insert(source);
        }
    }
    init_only.retain(|source| !read.contains(source));
    init_only
}

/// Per-edge classification: the set of `RefShape`s observed at any AST
/// reference site of `from` in `to`'s equation.
///
/// Keyed at variable level (not element level). For each variable-level
/// edge `(from, to)` from `model_causal_edges`, this records the multiset
/// of distinct shapes the source takes on at every reference site -- one
/// entry per `(from, to)` pair, value is a `BTreeSet` (deduplicated and
/// canonically ordered) so consumers can iterate deterministically.
///
/// Used by tiered loop enumeration in `model_loop_circuits_tiered` to
/// classify each variable-level cycle as `PureScalar`,
/// `PureSameElementA2A`, or `CrossElementOrMixed` without re-walking
/// every target's AST. The cycle classifier needs only the *set* of
/// shapes per edge; per-site duplicates contribute the same answer.
///
/// Edges that have no AST reference -- structural flow->stock edges
/// where the stock equation is just the initial value -- map to
/// `{Bare}`. The flow is structurally a same-element diagonal into
/// the stock; treating it as Bare matches what
/// `model_element_causal_edges` does for the same case.
///
/// Module input edges (a `to` whose kind is `Module`) and edges into
/// implicit module-instance variables also map to `{Bare}`: modules are
/// scalar nodes in the causal graph, so per-shape distinctions don't
/// apply. Unable-to-reconstruct edges (a defensive fallback that
/// shouldn't happen for well-formed models) likewise map to `{Bare}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeShapesResult {
    /// Map from variable-level edge `(from, to)` to the set of
    /// `RefShape`s observed at any reference site of `from` in `to`'s
    /// AST. Keys mirror the `(from, to)` pairs from
    /// `model_causal_edges`.
    pub edge_shapes: HashMap<(String, String), BTreeSet<RefShape>>,
    /// The variable-level edges with at least one `ThroughAgg`-routed
    /// reference site -- the element graph routes (part of) this edge
    /// through a synthetic `$⁚ltm⁚agg⁚{n}` node instead of emitting a
    /// direct `from → to` element edge -- PLUS the variable-backed
    /// ITERATED-DIM PROJECTION-FEEDER edges (GH #767 / T5: `frac → growth`
    /// for `growth[D1] = SUM(matrix[D1,*] * frac[D1])`, whose only emitted
    /// scores are the per-`(row, slot)` changed-last scalars). A cycle
    /// traversing either kind can never be scored from the variable-level
    /// circuit alone (the direct link has no usable Bare link-score
    /// variable -- GH #737), so `classify_cycle` must send it to the
    /// element-level slow path regardless of the edge's `RefShape`s. The
    /// distinction matters exactly when the routed site's shape is `Bare`
    /// (a scalar feeder of a hoisted reducer, or the same-dims projection
    /// feeder); an arrayed reducer argument is `Wildcard` and already
    /// classifies as cross-element on shape alone.
    pub agg_routed_edges: BTreeSet<(String, String)>,
    /// The variable-level edges every one of whose reference sites sits in
    /// an `Ast::Arrayed` slot of the target, and whose slots together cover
    /// a STRICT subset of the target's storage (`births[NYC] = population *
    /// 0.1` with `births[Boston] = 0`): the edge exists at those elements
    /// and at no other. Its shape set is `{Bare}` and its endpoints may
    /// share one dimension list, which on shape and dimensions alone would
    /// classify a cycle through it as one A2A loop over the WHOLE
    /// dimension -- a loop claimed at slots where no circuit exists.
    /// `classify_cycle` sends such a cycle down the element-level slow
    /// path, and `build_element_level_loops` keeps its circuits per element
    /// rather than collapsing them into a dimensioned loop. A site with no
    /// slot (`Ast::Scalar`, `ApplyToAll`, or an `Arrayed` DEFAULT
    /// expression, which walks with `target_element: None` and stands for
    /// every element no explicit slot claimed) makes the edge unrestricted.
    pub target_restricted_edges: BTreeSet<(String, String)>,
}

/// Tag every variable-level edge with the set of `RefShape`s observed
/// at any AST reference site of the edge's source in the edge's target.
///
/// This is the per-edge classification that drives tiered loop
/// enumeration: cycles can be classified as pure-A2A, pure-scalar, or
/// cross-element/mixed by inspecting the shape set on each cycle edge.
///
/// A projection of `model_ltm_reference_sites` (the shared reference-site
/// IR): the shape set per `(from, to)` edge is just the distinct `shape`
/// fields of that edge's `ClassifiedSite`s -- this function does no AST
/// walk of its own. The structural / module short-circuit (no AST
/// reference exists, so the IR has no entry) maps to `{Bare}`, matching
/// `model_element_causal_edges`'s treatment of the same edges.
#[salsa::tracked(returns(ref))]
pub fn model_edge_shapes(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> EdgeShapesResult {
    let variable_edges = model_causal_edges(db, model, project);
    let source_vars = model.variables(db);
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);

    // Build a set of structural flow->stock edges so we can label them
    // `{Bare}` directly: stock equations contain only the initial value,
    // so the flow name never appears in the stock's AST and the IR has no
    // entry for the edge. The structural edge is semantically a
    // same-element diagonal, matching the Bare classification used by
    // `model_element_causal_edges` for the same case.
    let mut structural_flow_to_stock: BTreeSet<(String, String)> = BTreeSet::new();
    for (stock_name, source_var) in source_vars.iter() {
        if source_var.kind(db) == SourceVariableKind::Stock {
            for flow in source_var
                .inflows(db)
                .iter()
                .chain(source_var.outflows(db).iter())
            {
                let canonical_flow = canonicalize(flow).into_owned();
                structural_flow_to_stock.insert((canonical_flow, stock_name.clone()));
            }
        }
    }

    let mut edge_shapes: HashMap<(String, String), BTreeSet<RefShape>> = HashMap::new();
    let mut agg_routed_edges: BTreeSet<(String, String)> = BTreeSet::new();
    let mut target_restricted_edges: BTreeSet<(String, String)> = BTreeSet::new();
    let agg_nodes = crate::ltm_agg::enumerate_agg_nodes(db, model, project);
    for (from_name, to_set) in &variable_edges.edges {
        for to_name in to_set {
            // Module edges and structural flow->stock edges short-circuit
            // to {Bare}. Module targets are scalar nodes in the causal
            // graph; structural stock edges (and any other edge with no
            // AST reference -- e.g. a synthesized dep, or an
            // unreconstructable target) have no IR entry, which also maps
            // to {Bare} below, but flagging the structural/module edges
            // here keeps the intent explicit.
            let to_is_module = source_vars
                .get(to_name)
                .map(|sv| sv.kind(db) == SourceVariableKind::Module)
                .unwrap_or(false);
            if to_is_module
                || structural_flow_to_stock.contains(&(from_name.clone(), to_name.clone()))
            {
                let mut set = BTreeSet::new();
                set.insert(RefShape::Bare);
                edge_shapes.insert((from_name.clone(), to_name.clone()), set);
                continue;
            }

            // Project the IR: the shape set is the distinct `shape` fields
            // of this edge's classified sites. An edge that exists in the
            // variable graph but has no AST reference (or whose target
            // couldn't be reconstructed) has no IR entry -> default to
            // {Bare} so the cycle classifier sees a same-element shape
            // rather than an empty set (which would be ambiguous).
            let sites = ir.sites.get(&(from_name.clone(), to_name.clone()));
            let mut set: BTreeSet<RefShape> = sites
                .map(|sites| sites.iter().map(|s| s.shape.clone()).collect())
                .unwrap_or_default();
            if set.is_empty() {
                set.insert(RefShape::Bare);
            }
            edge_shapes.insert((from_name.clone(), to_name.clone()), set);
            // Record edges with a ThroughAgg-routed site: the element graph
            // routes them through a synthetic agg node, so the cycle
            // classifier must keep cycles traversing them off the fast path
            // even when every site's shape is Bare (GH #737).
            if sites.is_some_and(|sites| {
                sites
                    .iter()
                    .any(|s| matches!(s.routing, crate::db::ltm_ir::SiteRouting::ThroughAgg { .. }))
            }) {
                agg_routed_edges.insert((from_name.clone(), to_name.clone()));
            }
            // A variable-backed ITERATED-DIM PROJECTION-FEEDER edge (GH
            // #767 / T5) is flagged for the same reason: its sites are
            // Direct `Bare` (the agg IS the target, never synthetic), but
            // the only emitted scores are the per-`(row, slot)` changed-last
            // scalars, so a fast-path A2A loop would reference a Bare name
            // that no longer exists. Gated on the SAME
            // `variable_backed_reduce_agg` decision the element graph, the
            // score derivation, and the slow-path loop routing consult.
            // Inert pre-T5: the identical-slices acceptance could never
            // produce a projection-feeder source.
            let to_dims =
                super::ltm::endpoint_dimensions(db, model, project, to_name).unwrap_or_default();
            if crate::ltm_agg::variable_backed_reduce_agg(agg_nodes, from_name, to_name, &to_dims)
                .is_some_and(|a| a.source_is_projection_feeder(from_name))
            {
                agg_routed_edges.insert((from_name.clone(), to_name.clone()));
            }
            // An edge read only from explicit `Ast::Arrayed` slots exists at
            // exactly those slots. Fewer distinct slots than the target has
            // elements makes it target-restricted; one site with no slot (a
            // default expression, which stands for every unclaimed element)
            // makes it unrestricted, which is conservative: a default read
            // over-broadcasts to overridden elements the same way it does in
            // the element graph.
            if let Some(sites) = sites.filter(|sites| !sites.is_empty()) {
                let slots: Option<BTreeSet<&str>> =
                    sites.iter().map(|s| s.target_element.as_deref()).collect();
                let storage: usize = to_dims.iter().map(|d| d.len()).product();
                if slots.is_some_and(|slots| slots.len() < storage) {
                    target_restricted_edges.insert((from_name.clone(), to_name.clone()));
                }
            }
        }
    }

    EdgeShapesResult {
        edge_shapes,
        agg_routed_edges,
        target_restricted_edges,
    }
}

/// Classification of a variable-level cycle for tiered loop enumeration.
///
/// Drives the decision in `model_loop_circuits_tiered` of whether a
/// cycle can be emitted as a single `Loop` directly (fast path) or
/// must descend into element-level Johnson on the cycle's induced
/// subgraph (slow path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CycleClass {
    /// Every variable in the cycle is scalar and every traversed edge
    /// has a `Bare` reference with no `ThroughAgg` routing. The cycle
    /// exists exactly once at scalar granularity; emit one scalar
    /// `Loop` and skip the element-level enumerator.
    PureScalar,
    /// Every variable in the cycle is arrayed over the same dimension
    /// list and every traversed edge has only `Bare` references (none
    /// `ThroughAgg`-routed). The cycle exists at every element of the
    /// shared dimensions; emit one A2A `Loop` whose `dimensions` field
    /// carries those dimensions' canonical names (lex-ordered as they
    /// appear on the participating variables) and skip the
    /// element-level enumerator.
    PureSameElementA2A {
        /// Canonical (lower-case) dimension names, in source order from
        /// the participating variables' dimension list. The list is
        /// identical for every variable in the cycle (otherwise the
        /// cycle classifies as `CrossElementOrMixed`).
        dimensions: Vec<String>,
    },
    /// At least one edge has a non-Bare shape (Wildcard, FixedIndex, or
    /// DynamicIndex) or is `ThroughAgg`-routed, or the cycle mixes
    /// scalar and arrayed nodes, or the cycle's arrayed nodes don't
    /// share the same dimension list. The cycle requires element-level
    /// enumeration on the slow-path subgraph induced by its variables.
    CrossElementOrMixed,
}

/// Classify a variable-level cycle into a `CycleClass`.
///
/// Pure helper -- no DB access. Inputs:
/// - `cycle`: the variable-level node sequence in cycle order. The
///   cycle is closed implicitly: the edge from `cycle[k-1]` back to
///   `cycle[0]` is included.
/// - `edge_shapes`: per-edge `RefShape` sets from `model_edge_shapes`.
///   Edges absent from the map are treated as `{Bare}` (defensive,
///   matches the `model_edge_shapes` fallback for unable-to-reconstruct
///   targets).
/// - `dim_lookup`: per-variable dimension list. Variables absent from
///   this lookup (which shouldn't happen for cycle nodes) are treated
///   as scalar.
///
/// Classification rules (applied in order):
///
/// 1. If any edge has a `Wildcard`, `DynamicIndex`, `FixedIndex`, or
///    `PerElement` shape (or any non-Bare shape co-existing with Bare),
///    `CrossElementOrMixed`. A FixedIndex reference pins the cycle to a
///    specific element subscript distinct from the rest of its
///    neighbours' broadcast semantics; the cycle cannot be emitted as
///    a single A2A loop. A Wildcard reducer pulls in cross-element
///    contributions, so the cycle is structurally cross-element.
///    DynamicIndex is conservatively treated like Wildcard.
/// 2. If any edge is in `EdgeShapesResult::agg_routed_edges` (a
///    `ThroughAgg`-routed site, or a variable-backed projection-feeder
///    edge -- GH #767), `CrossElementOrMixed` -- even when every site
///    shape is Bare. The element graph routes a `ThroughAgg` edge through
///    a synthetic `$⁚ltm⁚agg⁚{n}` node, and a feeder edge's only scores
///    are per-`(row, slot)` scalars, so the loop must be built from the
///    element-level circuit; a fast-path loop built from the
///    variable-level circuit would compose the direct `from → to` link,
///    which has no usable Bare link-score variable (GH #737). The
///    Bare-shaped cases are a *scalar feeder* of a hoisted reducer
///    (`scale` in `SUM(pop[*] * scale)`) and the same-dims projection
///    feeder (`frac[D1]` in `SUM(matrix[D1,*] * frac[D1])`); arrayed
///    reducer arguments are `Wildcard` and already caught by rule 1.
///    An edge in `EdgeShapesResult::target_restricted_edges` (read from a
///    strict subset of the target's `Ast::Arrayed` slots) is sent the same
///    way for the opposite reason: its shape is Bare and its endpoints may
///    share one dimension list, but the loop exists only at the slots that
///    read the source, and only the element-level circuit says which.
/// 3. If every variable has an empty dimension list (all scalar),
///    `PureScalar`.
/// 4. If every variable has the *same* non-empty dimension list,
///    `PureSameElementA2A` with that dimension list.
/// 5. Otherwise (mixed scalar / arrayed nodes, or arrayed nodes with
///    differing dimension lists), `CrossElementOrMixed`.
///
/// Empty cycles are degenerate; treat them as `PureScalar` for the
/// caller's convenience (they emit no Loop in practice).
pub(crate) fn classify_cycle(
    cycle: &[String],
    edge_shapes: &EdgeShapesResult,
    dim_lookup: &impl Fn(&str) -> Vec<simlin_base::dimensions::Dimension>,
) -> CycleClass {
    if cycle.is_empty() {
        return CycleClass::PureScalar;
    }

    // Rules 1 / 2: scan all edges in cycle order. If any edge carries a
    // non-Bare shape, or is routed through a synthetic aggregate node,
    // the cycle is cross-element / mixed.
    let n = cycle.len();
    for i in 0..n {
        let from = &cycle[i];
        let to = &cycle[(i + 1) % n];
        let key = (from.clone(), to.clone());
        // Rule 2: a ThroughAgg-routed edge forces the slow path even when
        // its shapes are all Bare (a scalar feeder of a hoisted reducer) --
        // the loop must traverse the `from → $⁚ltm⁚agg⁚{n} → to` element
        // hops so its score composes the agg-half link scores (GH #737).
        if edge_shapes.agg_routed_edges.contains(&key)
            || edge_shapes.target_restricted_edges.contains(&key)
        {
            return CycleClass::CrossElementOrMixed;
        }
        let shapes = match edge_shapes.edge_shapes.get(&key) {
            Some(s) => s,
            None => continue, // missing edge -> treat as Bare
        };
        for shape in shapes {
            match shape {
                RefShape::Bare => {}
                // `PerElement` (GH #525) forces the slow path like the other
                // non-Bare shapes: the hop's only link scores are the
                // per-(row, full-target-element) scalars, so a fast-path A2A
                // loop-score equation would reference a nonexistent Bare
                // name and silently stub.
                RefShape::FixedIndex(_)
                | RefShape::PerElement { .. }
                | RefShape::Wildcard
                | RefShape::DynamicIndex => {
                    return CycleClass::CrossElementOrMixed;
                }
            }
        }
    }

    // Rules 3 / 4 / 5: dimension uniformity check.
    let first_dims = dim_lookup(&cycle[0]);
    let any_arrayed = !first_dims.is_empty()
        || cycle
            .iter()
            .skip(1)
            .any(|name| !dim_lookup(name).is_empty());
    if !any_arrayed {
        return CycleClass::PureScalar;
    }

    // Rule 4: every variable must have *the same* non-empty dimensions.
    if first_dims.is_empty() {
        return CycleClass::CrossElementOrMixed;
    }
    for name in cycle.iter().skip(1) {
        let dims = dim_lookup(name);
        if dims != first_dims {
            return CycleClass::CrossElementOrMixed;
        }
    }
    CycleClass::PureSameElementA2A {
        dimensions: first_dims.iter().map(|d| d.name().to_string()).collect(),
    }
}

/// Build the element-level causal graph for a model.
///
/// Expands variable-level edges from `model_causal_edges` into element-level
/// edges based on each variable's dimensions and the dependency classification
/// (same-element, cross-element, or scalar). Stock names are similarly expanded
/// to per-element nodes.
///
/// When no variables in the model are arrayed, the element graph is identical
/// to the variable graph (zero overhead -- edges and stocks are cloned directly).
#[salsa::tracked(returns(ref))]
pub fn model_element_causal_edges(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> ElementCausalEdgesResult {
    let variable_edges = model_causal_edges(db, model, project);
    let source_vars = model.variables(db);

    // Check if any variable in the model is arrayed. If none are,
    // short-circuit: the element graph is identical to the variable graph.
    let any_arrayed = source_vars
        .values()
        .any(|sv| !super::variable_dimensions(db, *sv, project).is_empty());
    if !any_arrayed {
        return ElementCausalEdgesResult {
            edges: variable_edges.edges.clone().into_iter().collect(),
            stocks: variable_edges.stocks.clone(),
        };
    }

    let mut element_edges: HashMap<String, BTreeSet<String>> = HashMap::new();

    // The reference-site classification IR decides each reference's access
    // shape and aggregate-node routing; `enumerate_agg_nodes` is consulted
    // only to resolve a `ThroughAgg` site's `AggRef` to the synthetic agg
    // (and its `read_slice` / `result_dims`). A `ThroughAgg` site routes only
    // the rows the reducer reads through the agg (`emit_agg_routed_edges`),
    // never the all-pairs cross-product; a `Direct` site uses its
    // `shape`/`target_element` via `emit_edges_for_reference` -- a
    // `DynamicIndex` shape (`arr[i+1]`, a range, the not-hoisted dynamic-index
    // reducer carve-out `SUM(pop[idx,*])`) still expands to the conservative
    // full cross-product there.
    let ir = crate::db::ltm_ir::model_ltm_reference_sites(db, model, project);
    let agg_nodes = crate::ltm_agg::enumerate_agg_nodes(db, model, project);
    // The dimension-mapping element correspondence for the mapped-`Bare`
    // diagonal projection (GH #527) -- the same context the IR's
    // `classify_iterated_dim_shape` consults, so classification and
    // expansion can't disagree.
    let dim_ctx = project_dimensions_context(db, project);

    // Cache dimension lookups to avoid repeated calls for the same variable
    let mut dim_cache: HashMap<String, Vec<simlin_base::dimensions::Dimension>> = HashMap::new();

    let lookup_dims = |name: &str,
                       cache: &mut HashMap<String, Vec<simlin_base::dimensions::Dimension>>|
     -> Vec<simlin_base::dimensions::Dimension> {
        if let Some(dims) = cache.get(name) {
            return dims.clone();
        }
        let dims = super::ltm::endpoint_dimensions(db, model, project, name).unwrap_or_default();
        cache.insert(name.to_string(), dims.clone());
        dims
    };

    // Build a set of structural flow->stock edges so we can skip
    // classification for them. Stock equations contain only the initial
    // value, so the flow name never appears in the stock's AST (the IR has
    // no entry); without this bypass an arrayed stock's edge would fall
    // through to the empty-sites fallback below, which is the same
    // SameElement diagonal -- but flagging it here keeps the intent
    // explicit and matches `model_edge_shapes`.
    let mut structural_flow_to_stock: BTreeSet<(String, String)> = BTreeSet::new();
    for (stock_name, source_var) in source_vars.iter() {
        if source_var.kind(db) == SourceVariableKind::Stock {
            for flow in source_var
                .inflows(db)
                .iter()
                .chain(source_var.outflows(db).iter())
            {
                let canonical_flow = canonicalize(flow).into_owned();
                structural_flow_to_stock.insert((canonical_flow, stock_name.clone()));
            }
        }
    }

    // Expand each variable-level edge to element-level edges by reading the
    // IR's classified sites for that `(from, to)` pair. `Direct` sites emit
    // per-shape element edges (deduped naturally via the `BTreeSet` value);
    // `ThroughAgg` sites route only the rows the reducer reads through the
    // synthetic agg (`source[<read slice>] → agg[<iterated>]`,
    // `agg[<iterated>] → to[e]` per `emit_agg_routed_edges`). An edge with no
    // IR entry (structural flow->stock, a module edge, an unreconstructable
    // target, or a synthesized dep with no AST reference) falls back to a
    // SameElement-diagonal `Bare` emission so the variable-level projection
    // invariant still holds.
    for (from_name, to_set) in &variable_edges.edges {
        let from_dims = lookup_dims(from_name, &mut dim_cache);
        for to_name in to_set {
            let to_dims = lookup_dims(to_name, &mut dim_cache);

            let edge_key = (from_name.clone(), to_name.clone());
            let classified = ir.sites.get(&edge_key);

            // Whether any classified site for this `(from, to)` pair routes
            // `ThroughAgg` (a hoisted reducer's synthetic aggregate-node hop).
            // The both-scalar fast path below must NOT fire when one does: a
            // *scalar* feeder of a hoisted reducer whose target is also scalar
            // (`total = base + SUM(pop[*] * scale)`, all of `total`/`scale`
            // scalar) is classified `ThroughAgg`, and the correct element
            // edges are `scale → $⁚ltm⁚agg⁚{n}` (+ `$⁚ltm⁚agg⁚{n} → total` via
            // the arrayed side), not a direct `scale → total` that skips the
            // agg. We fall through to the normal per-site dispatch, whose
            // `emit_agg_routed_edges` empty-`from_dims` arm emits the agg hop;
            // and -- for a mixed pair with both a `Direct` and a `ThroughAgg`
            // site (`total = scale + SUM(pop[*] * scale)`) -- the dispatch
            // emits BOTH the direct `scale → total` edge and the agg hop (#533).
            let has_through_agg = classified.is_some_and(|sites| {
                sites
                    .iter()
                    .any(|s| matches!(s.routing, crate::db::ltm_ir::SiteRouting::ThroughAgg { .. }))
            });

            // Fast path: both scalar, no agg routing -> direct edge. This is
            // the common scalar→scalar `Direct` `Bare` case (two scalars with a
            // plain reference); skipping the per-site dispatch avoids the
            // `emit_edges_for_reference` call for it. A `ThroughAgg` site
            // disqualifies the pair (above).
            if from_dims.is_empty() && to_dims.is_empty() && !has_through_agg {
                element_edges
                    .entry(from_name.clone())
                    .or_default()
                    .insert(to_name.clone());
                continue;
            }

            // Structural flow->stock edges, or any edge with no AST
            // reference: SameElement diagonal `Bare` emission.
            let is_structural_flow_to_stock = structural_flow_to_stock.contains(&edge_key)
                && !from_dims.is_empty()
                && !to_dims.is_empty();
            if is_structural_flow_to_stock || classified.map(Vec::is_empty).unwrap_or(true) {
                // A flow feeds its stock through the wiring's pairing (the
                // full context); every other reference here is an equation
                // read.
                let spelling = if is_structural_flow_to_stock {
                    BareSpelling::StockFlow
                } else {
                    BareSpelling::Equation
                };
                emit_edges_for_reference(
                    from_name,
                    to_name,
                    &from_dims,
                    &to_dims,
                    &RefShape::Bare,
                    None,
                    dim_ctx,
                    spelling,
                    &mut element_edges,
                );
                continue;
            }

            for site in classified.expect("classified is Some -- checked above") {
                match &site.routing {
                    crate::db::ltm_ir::SiteRouting::Direct => {
                        // GH #752 / GH #765: a `Direct` site whose target is
                        // a VARIABLE-BACKED reducer (`inflow[D1] =
                        // SUM(matrix[D1,*])`, `outf[D1] = MEAN(cube[D1,x,*])`,
                        // `total = SUM(pop[nyc,*])` as the whole RHS -- the
                        // variable IS the agg, so the site is not
                        // `ThroughAgg`) gets the same read-slice routing a
                        // synthetic agg's source half gets: only the rows
                        // the slice READS, never the phantom off-diagonal /
                        // unread-row cross-product (`SUM(matrix[a,*])` does
                        // not read row `b`; `MEAN(cube[D1,x,*])` does not
                        // read the `y` slab). The per-read-row link scores
                        // `try_cross_dimensional_link_scores` derives from
                        // the SAME `read_slice_rows` carry exactly these
                        // edges' names, so loop scores over them resolve.
                        // The gate also ADMITS the GH #777 arrayed-owner
                        // scalar-result broadcast slice
                        // (`share[Region] = SUM(pop[nyc,*])`): this dispatch
                        // is where its element edges are emitted --
                        // `emit_agg_routed_edges`' broadcast arm fans each
                        // read row across `to`'s full element set, matching
                        // the per-(read-row, full-target-element) scores from
                        // `emit_broadcast_reduce_link_scores`.
                        // `variable_backed_reduce_agg` is `None` only for the
                        // whole-extent shape (which keeps the reference
                        // walker's reduction/broadcast edges below). The
                        // GH #764 broadcast/permuted shapes no longer reach
                        // this `Direct` dispatch at all: since T4 they mint
                        // SYNTHETIC aggs, so their sites classify
                        // `ThroughAgg` and take the arm below.
                        //
                        // Shape condition: a hoistable whole-RHS reducer
                        // arg classifies `Wildcard` (any `*` index, or
                        // all-`StarRange` per AC1.4) or `DynamicIndex` (the
                        // coarse classifier shape of ANY mixed
                        // iterated+StarRange subscript -- both the
                        // proper-subdimension `SUM(matrix[D1,*:Sub])` and
                        // the own-dimension `SUM(matrix[D1,*:D2])`, the
                        // documented partial-StarRange classifier
                        // residual). Both shapes route here; the gate
                        // (which requires a statically-describable hoisted
                        // slice) is the real decider, and a TRUE dynamic
                        // index (`SUM(matrix[idx,*])`) is never hoisted, so
                        // the gate is `None` for it. NOTE the own-dimension
                        // StarRange family already PASSED the pre-T3 gate
                        // (`*:D2` over the axis's own dim resolves to
                        // `Reduced{subset: None}` with no bare `*`, an
                        // all-Iterated/Reduced slice) while this dispatch's
                        // old `Wildcard`-only condition refused to route it
                        // -- and the loop builder's routing consults ONLY
                        // the gate -- so that family got internally
                        // inconsistent treatment: conservative
                        // cross-product element edges but per-circuit loop
                        // routing, i.e. warned phantom loops. Widening the
                        // condition makes the dispatch consistent with the
                        // gate, and the family now gets first-class
                        // read-slice treatment (pinned by
                        // `own_dim_star_range_mixed_reduce_scores_read_slice`).
                        if matches!(site.shape, RefShape::Wildcard | RefShape::DynamicIndex)
                            && let Some(vb_agg) = crate::ltm_agg::variable_backed_reduce_agg(
                                agg_nodes, from_name, to_name, &to_dims,
                            )
                        {
                            emit_agg_routed_edges(
                                from_name,
                                to_name,
                                &from_dims,
                                &to_dims,
                                vb_agg,
                                site.target_element.as_deref(),
                                dim_ctx,
                                &mut element_edges,
                            );
                            continue;
                        }
                        emit_edges_for_reference(
                            from_name,
                            to_name,
                            &from_dims,
                            &to_dims,
                            &site.shape,
                            site.target_element.as_deref(),
                            dim_ctx,
                            BareSpelling::Equation,
                            &mut element_edges,
                        );
                    }
                    crate::db::ltm_ir::SiteRouting::ThroughAgg { agg } => {
                        // Route only the rows the reducer reads through the
                        // agg: `source[<pinned>,<iterated>,<reduced→all>] →
                        // agg[<iterated>]` per `Iterated`-axis combination,
                        // then `agg[<iterated>] → to[e]` (the agg's
                        // `result_dims` drive how it fans out into `to` --
                        // diagonal on shared dims, broadcast otherwise, the
                        // same projection the `Bare` arm does). A whole-extent
                        // reducer (`read_slice` all-`Reduced`) degenerates to
                        // the prior behavior: the agg is scalar, every source
                        // element feeds it, and it broadcasts to every `to`
                        // element. No `source[d] → to[e]` direct edge is
                        // emitted for a hoisted reducer -- only the two halves.
                        let agg_node = &agg_nodes.aggs[agg.0];
                        emit_agg_routed_edges(
                            from_name,
                            to_name,
                            &from_dims,
                            &to_dims,
                            agg_node,
                            site.target_element.as_deref(),
                            dim_ctx,
                            &mut element_edges,
                        );
                    }
                }
            }
        }
    }

    // Expand stock names to element-level
    let mut element_stocks = BTreeSet::new();
    for stock_name in &variable_edges.stocks {
        let stock_dims = lookup_dims(stock_name, &mut dim_cache);
        if stock_dims.is_empty() {
            element_stocks.insert(stock_name.clone());
        } else {
            for elem_name in cartesian_element_names(stock_name, &stock_dims) {
                element_stocks.insert(elem_name);
            }
        }
    }

    ElementCausalEdgesResult {
        edges: element_edges,
        stocks: element_stocks,
    }
}

/// Find all elementary loop circuits in a model's causal graph.
///
/// Depends on `model_causal_edges`, so loop detection is cached when
/// the edge structure hasn't changed (even if equation text changed).
///
/// Enumeration is bounded by [`crate::ltm::MAX_LTM_CIRCUITS`]: a dense SCC
/// well under [`crate::ltm::MAX_LTM_SCC_NODES`] nodes can still contain
/// hundreds of millions of elementary circuits (count is super-exponential
/// in density), which uncapped Johnson would OOM on before any node-count
/// gate could fire. On truncation the result carries `truncated = true`
/// with empty circuits; `model_ltm_mode` flips such models to discovery.
#[salsa::tracked(returns(ref))]
pub fn model_loop_circuits(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> LoopCircuitsResult {
    let edges_result = model_causal_edges(db, model, project);
    let graph = causal_graph_from_edges(edges_result);
    match graph.find_indexed_circuits_with_limit(crate::ltm::ltm_circuit_budget()) {
        Ok((names, circuits)) => LoopCircuitsResult {
            names,
            circuits,
            truncated: false,
        },
        Err(crate::ltm::TruncatedByBudget) => LoopCircuitsResult {
            names: Vec::new(),
            circuits: Vec::new(),
            truncated: true,
        },
    }
}

/// Detect feedback loops with polarity analysis and deterministic IDs.
///
/// In exhaustive mode the loop set is built with the SAME machinery the
/// scored surface (`model_ltm_variables`) uses -- the tiered enumerator
/// (`model_loop_circuits_tiered`) feeding `build_loops_from_tiered` and the
/// shared `recover_agg_hop_polarities` pass -- so the loop set, polarities,
/// and ids (r1, b1, u1, ...) are identical to LTM augmentation's BY
/// CONSTRUCTION for every model shape (GH #746): scalar cycles, same-element
/// A2A cycles (one arrayed loop), cross-element/mixed cycles (one loop per
/// element instance, element-subscripted variables -- like a cross-element
/// pin's), and agg-routed cycles. The runtime id join
/// (`reclassify_loops_from_results`, pysimlin's `get_relative_loop_score`)
/// depends on this bijection; see the comment on the enumeration below.
///
/// **Discovery gate**: this query consults the SHARED [`model_ltm_mode`]
/// query for the exhaustive-vs-discovery decision, the same way
/// `model_ltm_variables` does. In discovery mode it returns ONLY the model's
/// pinned loops (no exhaustive enumeration). This unification is the fix for a
/// correctness bug: the previous gate read solely the
/// `causal_graph_with_modules` SCC size and ignored both the user-requested
/// `ltm_discovery_mode` flag and the slow-path late-flip. On a small model
/// with `ltm_discovery_mode` forced true + a pin, `model_ltm_variables` would
/// emit only the pin's `loop_score`, but `model_detected_loops` would run full
/// enumeration, dedup the pin away as a duplicate of an enumerated loop, and
/// DROP the pinned loop -- so `simlin_analyze_get_loops` listed enumerated
/// loops with no `loop_score` series (none are scored in discovery mode) and
/// the user's pinned loop disappeared. Reading `model_ltm_mode` keeps the two
/// surfaces in lockstep: in discovery mode (auto-flipped OR user-forced) the
/// pins are the only loops reported, and each one DOES have a `loop_score`.
///
/// Discovery mode is also where exhaustive enumeration would blow up: Johnson's
/// enumeration on an SCC larger than [`crate::ltm::MAX_LTM_SCC_NODES`] can
/// produce millions of elementary circuits (1.86M on WRLD3's 166-node SCC) and
/// consume gigabytes of intermediate state. FFI callers
/// (`simlin_analyze_get_loops`) and the layout path
/// (`layout::try_detect_ltm_loops_incremental`) hit this function directly, so
/// the shared gate protects them too.
/// Resolve each loop's cycle partition over the ELEMENT-level stock graph
/// (`model_element_cycle_partitions` -- the same granularity the scored
/// surface's `loop_partitions` and `ltm_finding::attach_partition_metadata`
/// use) and dense-remap the engine-internal partition indices to
/// result-scoped ones, so the exhaustive and discovery surfaces are
/// consistent by construction.
///
/// `loops` is the FINAL ordered loop list (enumerated then pinned, in the same
/// order the returned `DetectedLoop`s appear).  For each loop its single
/// cycle-partition index is the first partition any of its slots resolves to
/// (`partition_for_loop` then `.flatten().next()`).  Scalar, cross-element,
/// and mixed loops are single-slot, so the collapse picks their lone slot's
/// partition.  An A2A loop (`Loop.dimensions` non-empty -- since GH #746 the
/// enumerated loops come from the scored surface's `build_loops_from_tiered`,
/// which emits them, and a pure-A2A pin does too) is multi-slot: the collapse
/// reports the FIRST slot whose element-level stocks resolve.  For the common
/// coupled A2A loop every slot shares one partition so the choice is
/// immaterial; for an element-wise-uncoupled A2A loop (per-slot partitions
/// genuinely differ) the single `DetectedLoop.partition` index is a
/// representative, not the full per-slot story -- the scored surface's
/// `LtmVariablesResult::loop_partitions[id]` carries the complete per-slot
/// vector for callers that need it.  The result is `(per_loop_partition,
/// partitions)`: `per_loop_partition[i]` is `loops[i]`'s dense result-scoped
/// index (or `None`), and `partitions` is the `DiscoveredPartition` list in
/// first-appearance order with `loop_count` counting exactly the loops in
/// `loops` that resolve to each partition.
fn resolve_loop_partitions(
    loops: &[crate::ltm::Loop],
    partitions: &crate::ltm::CyclePartitions,
    dims: &[datamodel::Dimension],
) -> (
    Vec<Option<usize>>,
    Vec<crate::ltm_finding::DiscoveredPartition>,
) {
    let mut dense_for_internal: HashMap<usize, usize> = HashMap::new();
    let mut meta: Vec<crate::ltm_finding::DiscoveredPartition> = Vec::new();
    let mut per_loop: Vec<Option<usize>> = Vec::with_capacity(loops.len());
    for l in loops {
        let internal = partitions
            .partition_for_loop(l, dims)
            .into_iter()
            .flatten()
            .next();
        let dense = internal.map(|internal_idx| {
            let dense = *dense_for_internal.entry(internal_idx).or_insert_with(|| {
                meta.push(crate::ltm_finding::DiscoveredPartition {
                    stocks: partitions.partitions[internal_idx]
                        .iter()
                        .map(|s| s.as_str().to_string())
                        .collect(),
                    loop_count: 0,
                });
                meta.len() - 1
            });
            meta[dense].loop_count += 1;
            dense
        });
        per_loop.push(dense);
    }
    (per_loop, meta)
}

/// The loops of `model`: the exhaustive enumeration the scored surface shares,
/// or the pinned loops alone in discovery mode.
///
/// An analysis entry point, so it carries the module-cycle gate itself, the
/// rule `analyze_model` applies: a model the project's module graph reaches a
/// cycle from has no detected loops -- the empty result -- because the cycle
/// is the model error the diagnostics pass reports for it, and enumerating its
/// loops recurses into an instance's sub-model layout, which under a module
/// cycle is salsa's dependency-graph panic (GH #806).
pub fn model_detected_loops(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> DetectedLoopsResult {
    use simlin_base::common::{Canonical, Ident};

    if crate::db::project_module_graph(db, project)
        .cycle_error_from(model.name(db))
        .is_some()
    {
        return DetectedLoopsResult {
            loops: vec![],
            partitions: vec![],
        };
    }

    let graph = causal_graph_with_modules(db, model, project);
    // The ELEMENT-level cycle partitions -- the same granularity the scored
    // surface (`model_ltm_variables`) and the discovery surface
    // (`ltm_finding::attach_partition_metadata`) partition on -- plus the
    // project's declared dimensions for A2A per-slot resolution, both needed
    // to attach result-scoped partition metadata to every reported loop
    // (enumerated and pinned alike). Element granularity is required here
    // because the loops this surface now shares with the scored builder
    // carry element-level stock names (`pool[a]`) for A2A and cross-element
    // cycles, which a variable-level stock map could never resolve; it also
    // makes the partition STOCK SETS agree across the exhaustive and
    // discovery surfaces for arrayed models (GH #746 / #685 -- the stock set
    // is the durable cross-surface identity, so the two surfaces must spell
    // it at the same granularity).
    let partitions_result = model_element_cycle_partitions(db, model, project);
    let partitions = crate::ltm::CyclePartitions {
        partitions: partitions_result
            .partitions
            .iter()
            .map(|p| p.iter().map(|s| Ident::<Canonical>::new(s)).collect())
            .collect(),
        stock_partition: partitions_result
            .stock_partition
            .iter()
            .map(|(k, v)| (Ident::<Canonical>::new(k), *v))
            .collect(),
    };
    let dims = project_datamodel_dims(db, project);

    // Pinned loops are always surfaced, in both modes. This is the FFI half of
    // the LOOPSCORE escape hatch: a pinned loop appears in
    // `simlin_analyze_get_loops` and is readable by id (`pin{n}`) through
    // `simlin_analyze_get_relative_loop_score` exactly like an enumerated loop.
    let pinned = crate::db::model_pinned_loops(db, model, project);

    if model_ltm_mode(db, model, project) == LtmMode::Discovery {
        // Discovery mode: exhaustive enumeration is skipped (either it would
        // blow up, or the caller requested discovery). The only loops we
        // report are the pinned ones -- and crucially they are the ones
        // `model_ltm_variables` emits a `loop_score` for, so they are
        // consistent with what the simulation actually scores. A pin that
        // expanded to several element-level instances reports each instance
        // (`pin{n}⁚{j}` ids), all carrying the user's name.
        let pin_loops: Vec<&crate::ltm::Loop> =
            pinned.loops.iter().flat_map(|p| p.loops.iter()).collect();
        let pin_ltm: Vec<crate::ltm::Loop> = pin_loops.iter().map(|l| (*l).clone()).collect();
        let (per_loop, parts) = resolve_loop_partitions(&pin_ltm, &partitions, dims.as_slice());
        let loops = pinned
            .loops
            .iter()
            .flat_map(|p| p.loops.iter().map(|l| detected_loop_from_loop(l, &p.name)))
            .zip(per_loop)
            .map(|(mut dl, part)| {
                dl.partition = part;
                dl
            })
            .collect();
        return DetectedLoopsResult {
            loops,
            partitions: parts,
        };
    }

    // GH #737 / GH #746: build the exhaustive loop set with the SAME
    // machinery the scored surface (`model_ltm_variables`) uses -- the tiered
    // enumerator (`model_loop_circuits_tiered`), `build_loops_from_tiered`
    // (which runs `assign_loop_ids` over the merged set), and the SAME
    // `recover_agg_hop_polarities` pass. The polarity-prefixed loop ids
    // reported here are the key the runtime join
    // (`reclassify_loops_from_results`, pysimlin's `get_relative_loop_score`)
    // reads `$⁚ltm⁚loop_score⁚{id}` with, so ANY divergence in loop set,
    // polarity, or ordering between the surfaces makes a detected loop read
    // ANOTHER loop's series. Sharing the builder makes the two id sequences
    // identical BY CONSTRUCTION for every model shape -- scalar cycles,
    // same-element A2A cycles (one arrayed loop), cross-element/mixed cycles
    // (one loop per element instance), and agg-routed cycles -- where the
    // previous variable-level Johnson + per-agg splice
    // (`expand_loops_through_routed_aggs`, now deleted) only bijected for
    // all-scalar cycles and silently diverged on arrayed ones (GH #746's
    // wrong-series join). The shared cross-agg recovery budget
    // (`cross_agg_loop_budget`) truncates both surfaces identically, so even
    // a clipped enumeration keeps the ids aligned; `model_ltm_variables`
    // owns the human-facing truncation `Warning` (this is a plain function,
    // not a salsa query, so it cannot accumulate diagnostics itself).
    //
    // The only remaining detected-without-scored loops are the GH #758
    // unscoreable-edge drops (the scored surface filters those AFTER id
    // assignment, never renumbering) and discovery mode -- both degrade to a
    // loud ABSENT series (the join skips ids with no `loop_score`), never a
    // wrong one.
    //
    // The shared `model_ltm_mode` gate (consulted above) flips truncated or
    // oversized-slow-path models to discovery before this point, so neither
    // condition should bind here; the check is defense-in-depth for any
    // residual divergence -- degrade to the same pins-only result the
    // discovery branch returns rather than consuming an unreliable
    // (truncated) circuit list.
    let tiered = model_loop_circuits_tiered(db, model, project);
    if tiered.truncated || tiered.slow_path_largest_scc > crate::ltm::MAX_LTM_SCC_NODES {
        debug_assert!(
            false,
            "model_detected_loops: tiered enumeration truncated (or slow-path SCC oversized) \
             in exhaustive mode; model_ltm_mode should have flipped this model to discovery"
        );
        let pin_ltm: Vec<crate::ltm::Loop> = pinned
            .loops
            .iter()
            .flat_map(|p| p.loops.iter().cloned())
            .collect();
        let (per_loop, parts) = resolve_loop_partitions(&pin_ltm, &partitions, dims.as_slice());
        let loops = pinned
            .loops
            .iter()
            .flat_map(|p| p.loops.iter().map(|l| detected_loop_from_loop(l, &p.name)))
            .zip(per_loop)
            .map(|(mut dl, part)| {
                dl.partition = part;
                dl
            })
            .collect();
        return DetectedLoopsResult {
            loops,
            partitions: parts,
        };
    }
    let (mut loops, _truncated_aggs) = crate::db::ltm::build_loops_from_tiered(
        tiered,
        &graph,
        db,
        model,
        project,
        dims.as_slice(),
        crate::db::ltm::cross_agg_loop_budget(),
    );
    crate::db::ltm::recover_agg_hop_polarities(&mut loops, &graph, db, model, project);
    // Variable-level canonical rotation of a scored loop, used both to dedup a
    // pin's loops against the enumerated set and to transfer the pin's name
    // onto the surviving enumerated loop it duplicates.
    //
    // Both sides keep their synthetic `$⁚ltm⁚agg⁚{n}` nodes in the rotation
    // (GH #737 / C1b): the enumerated loops carry agg hops from the element
    // graph (`build_loops_from_tiered`'s slow path) and a pin's element-graph
    // expansion carries them too, so raw rotations match exactly -- and a
    // multi-agg cycle's per-agg pin variants dedup against (and transfer the
    // pin's name onto) their OWN enumerated counterparts rather than
    // collapsing onto one.
    let loop_rotation = |l: &crate::ltm::Loop| -> Vec<String> {
        let seq: Vec<String> = l
            .links
            .iter()
            .map(|link| crate::ltm::strip_subscript(link.from.as_str()).to_string())
            .collect();
        crate::ltm::canonical_rotation(&seq)
    };
    // Map each enumerated loop's canonical rotation to a pin name when a pin
    // duplicates it, so the surviving enumerated `DetectedLoop` inherits the
    // user's label instead of discarding it (a user who pinned "growth" sees a
    // loop labelled "growth" in `model.loops`). Built before the consuming
    // pass so the enumerated mapping below can look names up by rotation.
    let pin_name_by_rotation: std::collections::HashMap<Vec<String>, String> = pinned
        .loops
        .iter()
        .flat_map(|p| p.loops.iter().map(|l| (loop_rotation(l), p.name.clone())))
        .collect();
    // Canonical rotations of the enumerated loops, so a pinned loop that
    // duplicates one is not surfaced twice (its name is transferred instead).
    let enumerated: std::collections::HashSet<Vec<String>> =
        loops.iter().map(&loop_rotation).collect();
    // The extra pins (those not duplicating an enumerated loop), kept as
    // `ltm::Loop`s alongside their pin name so partition resolution can run
    // over the full final loop list in the SAME order the `DetectedLoop`s
    // appear (enumerated first, then extra pins).
    let extra_pin_loops: Vec<(crate::ltm::Loop, String)> = pinned
        .loops
        .iter()
        .flat_map(|p| {
            p.loops
                .iter()
                .filter(|l| !enumerated.contains(&loop_rotation(l)))
                .map(|l| (l.clone(), p.name.clone()))
        })
        .collect();

    // Resolve partitions over the final ordered loop list (enumerated then
    // extra pins) so the dense first-appearance indices and per-partition
    // loop counts cover exactly the loops this query returns.
    let final_loops: Vec<crate::ltm::Loop> = loops
        .iter()
        .cloned()
        .chain(extra_pin_loops.iter().map(|(l, _)| l.clone()))
        .collect();
    let (per_loop_partition, parts) =
        resolve_loop_partitions(&final_loops, &partitions, dims.as_slice());

    let enumerated_loops = loops.into_iter().map(|l| {
        // The reported node sequence (`loop_node_sequence`): the element
        // circuit with synthetic agg hops trimmed. The hops stay in the
        // links so the id sort key and the pin-dedup rotation see them.
        let vars = loop_node_sequence(&l);
        let loop_key = loop_rotation(&l);
        // Structural classification has no runtime score data, so
        // confidence is binary: 1.0 when every link in the loop has
        // a determined polarity (R/B), 0.0 when any link is unknown
        // and the loop falls back to Undetermined.  The structural
        // path never produces MostlyReinforcing/MostlyBalancing --
        // those variants are reserved for callers that classify on
        // top of a simulated loop-score series via
        // [`LoopPolarity::from_runtime_scores`].
        let polarity = l.polarity;
        // Structural confidence is binary: 0.0 for the Undetermined
        // fallback (an unknown link), 1.0 otherwise. Runtime
        // reclassification (`reclassify_loops_from_results`) replaces
        // both fields post-simulation when a loop_score series exists.
        let polarity_confidence = match polarity {
            DetectedLoopPolarity::Undetermined => 0.0,
            _ => 1.0,
        };
        DetectedLoop {
            id: l.id,
            variables: vars,
            polarity,
            polarity_confidence,
            // Transfer a pin's name onto the enumerated loop it
            // duplicates so the modeler's label survives the dedup.
            name: pin_name_by_rotation.get(&loop_key).cloned(),
            // Filled below by zipping with `per_loop_partition`.
            partition: None,
        }
    });
    let extra_pins = extra_pin_loops
        .iter()
        .map(|(l, name)| detected_loop_from_loop(l, name));
    let detected = enumerated_loops
        .chain(extra_pins)
        .zip(per_loop_partition)
        .map(|(mut dl, part)| {
            dl.partition = part;
            dl
        })
        .collect();
    DetectedLoopsResult {
        loops: detected,
        partitions: parts,
    }
}

/// The node sequence a loop is reported with (`DetectedLoop::variables`):
/// the element-level circuit `n_0 -> n_1 -> ... -> n_{k-1}`, each node
/// once, the cycle implicitly closed, with synthetic `$⁚ltm⁚agg⁚{n}` hops
/// trimmed -- they are an LTM scoring implementation detail, like
/// macro/module internals, and a pin expanded through a hoisted reducer
/// carries them in its links (GH #737). A cross-element loop's nodes are
/// element-subscripted (`pool[a]`); an A2A loop's are bare variables.
///
/// Read off each link's `to`, starting from the last link's (the first
/// node), never from `Link.from`. Every link builder keeps an element
/// subscript on `to` whenever the target is arrayed, but `from` doubles as
/// the link-score name-resolution flag: the mixed branch of
/// `db/ltm/loops.rs` `build_element_level_loops` strips it to the variable
/// level on a same-element A2A hop (`build_element_subscripted_links`, the
/// cross-element builder, keeps a subscripted `from`), so the circuit
/// `growth[boston] -> pop[boston] -> total` arrives as the links
/// `growth -> pop[boston]`, `pop[boston] -> total`, `total -> growth[boston]`
/// and a `from`-led reading reports four nodes with `growth` twice. Every
/// node of an elementary circuit is the `to` of exactly one link; a
/// stitched cross-agg loop visits its agg twice, which the trim absorbs.
/// Discovery's `FoundLoop` links (`crate::analysis`) read through here too,
/// so the two surfaces report one convention.
pub fn loop_node_sequence(l: &crate::ltm::Loop) -> Vec<String> {
    let is_agg = |n: &str| crate::ltm_agg::is_synthetic_agg_name(crate::ltm::strip_subscript(n));
    let Some(last) = l.links.last() else {
        return Vec::new();
    };
    let mut vars = Vec::with_capacity(l.links.len());
    let mut seen = std::collections::HashSet::new();
    for link in std::iter::once(last).chain(l.links.iter().take(l.links.len() - 1)) {
        let node = link.to.to_string();
        if is_agg(&node) {
            continue;
        }
        let fresh = seen.insert(node.clone());
        debug_assert!(
            fresh,
            "a loop's circuit visits each node once: {node} repeats"
        );
        if fresh {
            vars.push(node);
        }
    }
    vars
}

/// Build a `DetectedLoop` (the FFI loop surface) from one of a pin's scored
/// loops, preserving its pin-derived id (`pin{n}` / `pin{n}⁚{j}`). Mirrors the
/// per-loop body of `model_detected_loops`: the variable list is the cycle's
/// ordered node sequence (element-subscripted for cross-element instances);
/// structural polarity confidence is binary (1.0 for a fully-known polarity
/// loop, 0.0 when any link is Unknown).
fn detected_loop_from_loop(l: &crate::ltm::Loop, pin_name: &str) -> DetectedLoop {
    let vars = loop_node_sequence(l);
    let polarity = l.polarity;
    let polarity_confidence = match polarity {
        DetectedLoopPolarity::Undetermined => 0.0,
        _ => 1.0,
    };
    DetectedLoop {
        id: l.id.clone(),
        variables: vars,
        polarity,
        polarity_confidence,
        name: Some(pin_name.to_string()),
        // The caller (`model_detected_loops`) fills the partition after
        // resolving it over the full ordered loop list; the `detected_loop_from_loop`
        // standalone shape has no partition context.
        partition: None,
    }
}

/// Reclassify a model's detected loops from their simulated `loop_score`
/// series, mirroring what the discovery `FoundLoop` path already does.
///
/// [`model_detected_loops`] is a *pre-simulation* salsa query: it has no
/// runtime data, so it reports the *structural* polarity (1.0 confidence
/// when every link is signed, `Undetermined`/0.0 when any link is unknown).
/// Pervasively for module-heavy models the static polarity of a
/// `variable -> module` / `module -> variable` black-box link is `Unknown`,
/// so any loop through a module boundary is labelled `Undetermined` even
/// when its simulated loop score is unambiguously single-signed at every
/// active step.
///
/// After simulation the per-loop `loop_score` series exists; this helper
/// normalizes every loop's `$⁚ltm⁚loop_score⁚{id}` slot(s) in `results`
/// through `ltm_post::compute_rel_loop_scores` and runs
/// [`crate::ltm::LoopPolarity::from_runtime_scores`] over each loop's
/// partition-relative series, overwriting the loop's `polarity` and
/// `polarity_confidence` with the runtime classification. The loop **id
/// stays unchanged**: loop detection
/// and the deterministic `r{n}`/`b{n}`/`u{n}` id assignment happen at
/// compile time before any simulation, and the FFI id->score correspondence
/// plus salsa caching depend on the id never changing retroactively. A loop
/// detected as `u1` keeps the id `u1` even when its runtime polarity is
/// `Reinforcing` -- only the *polarity field* consumers see reflects the
/// reclassification.
///
/// A loop whose score is never active (every slot/step zero or non-finite, so
/// `from_runtime_scores` returns `None`, or whose `loop_score` series is
/// simply absent) keeps its structural polarity and confidence untouched --
/// there is no runtime evidence to override it.
///
/// # Status: in-engine primitive, wired to the sim-bearing loops FFI
///
/// This is the canonical in-engine reclassification primitive. Its production
/// caller (GH #679) is libsimlin's `simlin_analyze_get_loops_runtime(sim, ..)`
/// -- the sim-bearing sibling of the structural-only `simlin_analyze_get_loops`
/// (model-only) surface. The structural FFI takes no `Results` and reports R/B
/// at confidence 1.0 / U at 0.0; the runtime FFI builds the same exhaustive
/// loop set and calls this helper over the completed sim's `loop_score`
/// series, so the exhaustive surface can report `Mostly*` (Rux/Bux) or a
/// runtime sign flip. (GH #495 surfaces all five polarity variants along with
/// the confidence verbatim across the FFI, so there is no
/// coalescing/confidence-drop at the boundary.) pysimlin's `Run.loops` rides
/// this same helper -- bound as `Sim.get_loops_runtime` -- so Python performs
/// no reclassification of its own and the classification rules live only in
/// [`crate::ltm::LoopPolarity::from_runtime_scores`]. The engine
/// `analyze_model` / MCP surface is discovery-based and reclassifies through
/// the `FoundLoop` path.
///
/// # The base is the partition-relative series
///
/// The samples fed to the classifier are the loop's **partition-relative**
/// scores from the one owner (`ltm_post::compute_rel_loop_scores`), not its
/// raw `loop_score`: each sample is bounded to `[-1, 1]` and weighted by the
/// loop's share of its partition at that step, so the confidence reads as
/// the dominance-weighted time share of each sign. A raw base lets a handful
/// of inflection steps, where every raw score in the partition diverges,
/// decide the label on their own. For a loop alone in its partition the
/// relative sample is exactly `+1`/`-1`/`0`, so its confidence is the plain
/// time share of its sign. See [`crate::ltm::LoopPolarity::from_runtime_scores`].
///
/// # A2A semantics differ between the two reclassification sites
///
/// `loop_partitions` is the per-loop slot->partition map carried on
/// `LtmVariablesResult::loop_partitions`; its slot-vector length is the
/// `loop_score` series' slot count. For an A2A (per-element) loop this helper
/// **concatenates every element slot's series into one sample set** (the
/// owner's step-major per-slot layout, each slot normalized in its own
/// partition) and classifies the mixed result: if any element of the loop
/// is balancing while another is reinforcing the loop classifies
/// `Undetermined` (a deliberate "the loop's sign is not uniform across the
/// array" reading). This is NOT the input construction discovery uses, so do
/// not claim they agree: **discovery** (`ltm_finding`) classifies each
/// `FoundLoop` from its own single scalar relative series.
///
/// Both sites share the *scalar* semantics (`from_runtime_scores`'s NaN/zero
/// filter; all-positive -> Reinforcing, all-negative -> Balancing, mixed
/// dominant >= threshold -> Mostly*, otherwise Undetermined) and agree
/// exactly on a scalar loop; they diverge only in how an A2A loop's multiple
/// element slots are reduced to one classification.
pub fn reclassify_loops_from_results(
    loops: &mut [DetectedLoop],
    results: &simlin_base::Results,
    loop_partitions: &indexmap::IndexMap<String, Vec<Option<usize>>>,
) {
    // One normalization for every loop at once; a loop with no emitted
    // `loop_score` column (discovery mode scores only pinned loops) is
    // absent from the map and keeps its structural label.
    let relative = crate::ltm_post::compute_rel_loop_scores(results, loop_partitions);
    for loop_item in loops.iter_mut() {
        let Some(series) = relative.get(&loop_item.id) else {
            continue;
        };
        if let Some((polarity, confidence)) = crate::ltm::LoopPolarity::from_runtime_scores(series)
        {
            loop_item.polarity = polarity;
            loop_item.polarity_confidence = confidence;
        }
    }
}

/// Compute per-link polarity for all causal edges in a model by
/// reading each variable's lowered form (`model_lowered_variables`)
/// and analyzing how each source variable appears in the target's
/// equation.
///
/// An analysis entry point, so it carries the module-cycle gate
/// `model_detected_loops` applies: a model the project's module graph
/// reaches a cycle from has no link polarities -- the empty map -- because
/// the cycle is the model error the diagnostics pass reports, and signing
/// a module edge walks the instance's sub-graph, which a module cycle makes
/// unbounded (GH #806).
pub fn compute_link_polarities(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> HashMap<(String, String), crate::ltm::LinkPolarity> {
    if crate::db::project_module_graph(db, project)
        .cycle_error_from(model.name(db))
        .is_some()
    {
        return HashMap::new();
    }
    let graph = causal_graph_with_modules(db, model, project);
    graph.all_link_polarities()
}

/// Compute stock-to-stock cycle partitions (SCCs) for a model.
///
/// Depends on `model_causal_edges`, so partition computation is cached
/// when the edge structure hasn't changed.
#[salsa::tracked(returns(ref))]
pub fn model_cycle_partitions(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> CyclePartitionsResult {
    let edges_result = model_causal_edges(db, model, project);
    let graph = causal_graph_from_edges(edges_result);
    let cp = graph.compute_cycle_partitions();
    CyclePartitionsResult {
        partitions: cp
            .partitions
            .into_iter()
            .map(|p| p.into_iter().map(|s| s.to_string()).collect())
            .collect(),
        stock_partition: cp
            .stock_partition
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    }
}

/// Construct a lightweight CausalGraph from an ElementCausalEdgesResult.
///
/// Same conversion as `causal_graph_from_edges` but uses element-level edges
/// and stocks. Variables and module_graphs are empty -- suitable for circuit
/// finding and SCC computation but not for polarity analysis.
pub fn causal_graph_from_element_edges(
    result: &ElementCausalEdgesResult,
) -> crate::ltm::CausalGraph {
    use simlin_base::common::{Canonical, Ident};

    let edges: IdentMap<Ident<Canonical>, Vec<Ident<Canonical>>> = result
        .edges
        .iter()
        .map(|(from, tos)| {
            (
                Ident::new(from),
                tos.iter().map(|t| Ident::new(t)).collect(),
            )
        })
        .collect();
    let stocks: IdentSet<Ident<Canonical>> = result.stocks.iter().map(|s| Ident::new(s)).collect();

    crate::ltm::CausalGraph::new(edges, stocks)
}

/// Find all elementary loop circuits in a model's element-level causal graph.
///
/// For models with arrayed variables, this finds element-specific loops
/// (e.g., `population[NYC] -> births[NYC] -> population[NYC]`) and
/// cross-element loops (e.g., `population[NYC] -> migration -> population[Boston]`).
/// For scalar models, results are identical to `model_loop_circuits`.
///
/// **Legacy.** Pre-#482 LTM compilation ran Johnson on the full element
/// graph here, which inflated pure-A2A cycles to N circuits per cycle.
/// The LTM pipeline now uses [`model_loop_circuits_tiered`] instead,
/// which short-circuits pure-A2A and pure-scalar cycles in the fast path
/// and runs Johnson only on the cross-element / mixed slice. This
/// function is retained for diagnostic / measurement-postscript tests
/// and external consumers that still want the unfiltered element-level
/// circuit list. New LTM callers must use `model_loop_circuits_tiered`;
/// any new direct call to `model_element_loop_circuits` should be
/// reviewed against the bug recap in
/// `docs/design-plans/2026-05-06-ltm-482-variable-level-loop-enumeration.md`.
// The `#[deprecated]` attribute lives on the thin public wrapper below,
// NOT on this tracked query: `#[salsa::tracked]` expands to generated
// code that calls back into the annotated function by name, so marking
// the tracked fn itself deprecated re-triggers the lint inside the macro
// expansion (and which generated callsites `#[allow(deprecated)]` covers
// varies across salsa releases). Keeping the query un-deprecated and
// deprecating only the wrapper makes the lint fire exactly for real
// external callers (re-exports in `db.rs`, test/example code).
#[salsa::tracked(returns(ref))]
fn model_element_loop_circuits_query(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> LoopCircuitsResult {
    let element_edges = model_element_causal_edges(db, model, project);
    let graph = causal_graph_from_element_edges(element_edges);
    match graph.find_indexed_circuits_with_limit(crate::ltm::ltm_circuit_budget()) {
        Ok((names, circuits)) => LoopCircuitsResult {
            names,
            circuits,
            truncated: false,
        },
        Err(crate::ltm::TruncatedByBudget) => LoopCircuitsResult {
            names: Vec::new(),
            circuits: Vec::new(),
            truncated: true,
        },
    }
}

/// Deprecated public surface for the full-element Johnson run; see the
/// legacy note above `model_element_loop_circuits_query` for why LTM
/// callers must use [`model_loop_circuits_tiered`] instead.
#[deprecated(
    since = "0.2.0",
    note = "Use `model_loop_circuits_tiered` for LTM compilation; this \
            full-element Johnson run is retained for measurement and \
            external diagnostic callers only."
)]
pub fn model_element_loop_circuits(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> &LoopCircuitsResult {
    model_element_loop_circuits_query(db, model, project)
}

/// One variable-level cycle classified as fast-path
/// (PureScalar / PureSameElementA2A) by the tiered loop enumerator.
///
/// Materializes directly into a single `Loop` without entering
/// element-level Johnson. The shape of the emitted Loop is decided by
/// the dimensions field: empty -> scalar Loop; non-empty -> A2A Loop
/// with `dimensions` set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FastPathCircuit {
    /// Variable names in cycle order (canonical / lower-case).
    pub variables: Vec<String>,
    /// Empty for `PureScalar`; the shared dimension *canonical names*
    /// (lower-case) for `PureSameElementA2A`. Canonical names rather
    /// than full `Dimension` values so the result type's
    /// auto-derivable traits (`Debug`, `Eq`) don't depend on
    /// `Dimension`'s feature-gated derives. The consumer
    /// (`build_loops_from_tiered`) maps canonical names back to
    /// datamodel names via the project's `dm_dims` list.
    pub dimensions: Vec<String>,
}

/// Result of the tiered loop enumerator: variable-level cycles
/// pre-classified into fast and slow paths.
///
/// The fast path holds cycles that the cycle classifier could resolve
/// without element-level enumeration: pure scalar cycles and pure
/// same-element A2A cycles. Each entry in `fast_path` materializes
/// into a single `Loop` directly.
///
/// The slow path holds element-level circuits enumerated by Johnson
/// on the *induced subgraph* over the variables that participate in
/// any `CrossElementOrMixed` variable-level cycle. When no such cycles
/// exist the slow path is empty -- that's the headline win for pure
/// A2A or pure scalar models.
///
/// `slow_path_largest_scc` reports the largest SCC of the slow-path
/// subgraph (computed via Tarjan, cheap), regardless of whether
/// Johnson actually ran on it. Callers gate auto-flip on this value
/// instead of the *full* element-graph SCC -- the pure-A2A and
/// pure-scalar cycles never inflate the slow-path subgraph, so this
/// number is the structurally correct upper bound on the cost of
/// running slow-path Johnson.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TieredCircuitsResult {
    /// Variable-level cycles that the classifier resolved to a single
    /// Loop without element-level Johnson.
    pub fast_path: Vec<FastPathCircuit>,
    /// Element-level circuits from the slow-path subgraph. Empty when
    /// no variable-level cycle classifies as `CrossElementOrMixed` or
    /// when the subgraph SCC exceeds the auto-flip threshold and
    /// Johnson was skipped to avoid the cost cliff.
    /// Indexed in the same canonical (lex-sorted) form as
    /// `model_element_loop_circuits` so downstream grouping logic in
    /// `build_element_level_loops` can be reused unchanged.
    pub slow_path: LoopCircuitsResult,
    /// Largest SCC in the slow-path element-level subgraph. 0 when no
    /// cycle classifies as `CrossElementOrMixed`. Callers compare
    /// this against `MAX_LTM_SCC_NODES` to decide auto-flip.
    pub slow_path_largest_scc: usize,
    /// `true` when either Johnson run (variable-level or slow-path
    /// element-level) abandoned enumeration at
    /// [`crate::ltm::MAX_LTM_CIRCUITS`]: the model's cycle structure is
    /// too dense for exhaustive analysis even though its SCCs pass the
    /// node-count gates. `fast_path`/`slow_path` are unreliable
    /// (incomplete) in that case; `model_ltm_mode` flips such models to
    /// discovery, exactly like an oversized SCC.
    pub truncated: bool,
}

/// Tiered loop enumeration: variable-level Johnson first, then
/// element-level Johnson only on the slow-path subgraph.
///
/// Replaces the cost asymmetry of running Johnson on the full element
/// graph for pure-A2A models. With V variables over N elements:
///
/// - Today (`model_element_loop_circuits`): a pure-A2A cycle of size K
///   inflates to N element-level circuits, costing O(K * N) per cycle.
/// - With tiered enumeration: pure-A2A cycles are emitted in the
///   fast path with no per-element expansion, costing O(K). Slow-path
///   Johnson runs only on the induced subgraph, which is bounded by
///   the variables in `CrossElementOrMixed` cycles times their
///   dimension elements -- a strict subset of the full element graph.
///
/// See `docs/design-plans/2026-05-06-ltm-482-variable-level-loop-enumeration.md`
/// for the cost model and fixture-by-fixture impact predictions.
#[salsa::tracked(returns(ref))]
pub fn model_loop_circuits_tiered(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> TieredCircuitsResult {
    use std::collections::HashSet;

    let var_circuits = model_loop_circuits(db, model, project);

    // Variable-level enumeration blew the circuit budget: the model is too
    // dense for any exhaustive analysis (see `MAX_LTM_CIRCUITS`). Propagate
    // the truncation so `model_ltm_mode` flips to discovery; classifying an
    // empty circuit list below would instead report "no loops", which the
    // exhaustive pipeline reads as "nothing to score" -- silently wrong.
    if var_circuits.truncated {
        return TieredCircuitsResult {
            fast_path: Vec::new(),
            slow_path: LoopCircuitsResult {
                names: Vec::new(),
                circuits: Vec::new(),
                truncated: false,
            },
            slow_path_largest_scc: 0,
            truncated: true,
        };
    }

    let edge_shapes = model_edge_shapes(db, model, project);

    // Per-variable dimension lookup. Cached locally because a variable
    // can appear in many cycles; the salsa-tracked `variable_dimensions`
    // is itself memoized but the per-call HashMap lookup avoids
    // repeated salsa cache hits.
    let mut dim_cache: HashMap<String, Vec<simlin_base::dimensions::Dimension>> = HashMap::new();
    let mut lookup_dims = |name: &str| -> Vec<simlin_base::dimensions::Dimension> {
        if let Some(dims) = dim_cache.get(name) {
            return dims.clone();
        }
        let dims = super::ltm::endpoint_dimensions(db, model, project, name).unwrap_or_default();
        dim_cache.insert(name.to_string(), dims.clone());
        dims
    };

    let mut fast_path: Vec<FastPathCircuit> = Vec::new();
    let mut slow_path_var_nodes: HashSet<String> = HashSet::new();

    for circuit in &var_circuits.circuits {
        let cycle: Vec<String> = circuit
            .iter()
            .map(|i| var_circuits.names[*i as usize].clone())
            .collect();

        // The cycle classifier needs a closure that doesn't capture
        // the mutable `dim_cache` borrow during classification. We
        // pre-fetch every cycle node's dimensions into a small map
        // first, then hand the classifier a closure that reads it.
        let mut cycle_dims: HashMap<String, Vec<simlin_base::dimensions::Dimension>> =
            HashMap::new();
        for v in &cycle {
            cycle_dims.insert(v.clone(), lookup_dims(v));
        }
        let cycle_lookup = |name: &str| -> Vec<simlin_base::dimensions::Dimension> {
            cycle_dims.get(name).cloned().unwrap_or_default()
        };

        match classify_cycle(&cycle, edge_shapes, &cycle_lookup) {
            CycleClass::PureScalar => fast_path.push(FastPathCircuit {
                variables: cycle,
                dimensions: vec![],
            }),
            CycleClass::PureSameElementA2A { dimensions } => fast_path.push(FastPathCircuit {
                variables: cycle,
                dimensions,
            }),
            CycleClass::CrossElementOrMixed => {
                for v in cycle {
                    slow_path_var_nodes.insert(v);
                }
            }
        }
    }

    // Slow-path subgraph: project the element graph onto every variable
    // that appears in *any* `CrossElementOrMixed` cycle. The induction
    // is intentionally broad -- a variable that participates in even one
    // cross-element cycle must keep its element nodes in the subgraph so
    // Johnson can re-discover the cross-element traversal -- but the
    // breadth has a side effect: a pure-A2A cycle that *shares variables*
    // with a cross-element cycle (typical when a small "aux ring" feeds
    // both a same-element loop and a longer cross-element loop) gets
    // dragged into the subgraph too. Johnson then re-finds the per-element
    // reflections of that pure-A2A cycle, which `build_element_level_loops`
    // would collapse back into an A2A `Loop` -- the same `Loop` the fast
    // path already emitted. To prevent the duplicate, we dedupe slow-path
    // circuits below against the fast-path emissions before returning.
    //
    // We compute the subgraph's largest SCC via Tarjan (cheap) before
    // running Johnson, so the caller can auto-flip on huge cross-element
    // subgraphs without paying for circuit enumeration. Johnson is
    // skipped (and `slow_path` returned empty) when the SCC exceeds
    // `MAX_LTM_SCC_NODES`; the SCC count is exposed on
    // `slow_path_largest_scc` either way.
    let (slow_path, slow_path_largest_scc) = if slow_path_var_nodes.is_empty() {
        (
            LoopCircuitsResult {
                names: Vec::new(),
                circuits: Vec::new(),
                truncated: false,
            },
            0,
        )
    } else {
        let element_edges = model_element_causal_edges(db, model, project);
        // A node is kept in the slow-path subgraph if its variable name is
        // in the cross-element/mixed set OR it is a synthetic aggregate node
        // (`$⁚ltm⁚agg⁚{n}`). Aggregate nodes have no variable-level
        // counterpart -- `strip_element_subscript` is a no-op on them -- but
        // a cross-element loop through a hoisted reducer genuinely traverses
        // the agg node (twice), so dropping it would hide that loop.
        // Including a stray agg whose neighbors are not slow-path vars just
        // adds an isolated node, harmless.
        let keep_node = |name: &str| -> bool {
            slow_path_var_nodes.contains(strip_element_subscript(name))
                || crate::ltm_agg::is_synthetic_agg_name(name)
        };
        let mut sub_edges: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (from, tos) in &element_edges.edges {
            if !keep_node(from) {
                continue;
            }
            let mut filtered: BTreeSet<String> = BTreeSet::new();
            for to in tos {
                if keep_node(to) {
                    filtered.insert(to.clone());
                }
            }
            if !filtered.is_empty() {
                sub_edges.insert(from.clone(), filtered);
            }
        }
        // Stocks restricted to slow-path variables. Same projection rule:
        // keep an element-stock node only if its variable name is in
        // the slow-path set. (Agg nodes are never stocks.)
        let sub_stocks: IdentSet<simlin_base::common::Ident<simlin_base::common::Canonical>> =
            element_edges
                .stocks
                .iter()
                .filter(|s| slow_path_var_nodes.contains(strip_element_subscript(s.as_str())))
                .map(|s| simlin_base::common::Ident::new(s))
                .collect();
        let sub_edge_idents: IdentMap<
            simlin_base::common::Ident<simlin_base::common::Canonical>,
            Vec<simlin_base::common::Ident<simlin_base::common::Canonical>>,
        > = sub_edges
            .into_iter()
            .map(|(from, tos)| {
                (
                    simlin_base::common::Ident::new(&from),
                    tos.into_iter()
                        .map(|t| simlin_base::common::Ident::new(&t))
                        .collect(),
                )
            })
            .collect();
        let graph = crate::ltm::CausalGraph::new(sub_edge_idents, sub_stocks);
        let scc = graph.largest_scc_size();
        if scc > crate::ltm::MAX_LTM_SCC_NODES {
            // Skip Johnson on a huge cross-element subgraph; the
            // caller will auto-flip on the SCC count.
            (
                LoopCircuitsResult {
                    names: Vec::new(),
                    circuits: Vec::new(),
                    truncated: false,
                },
                scc,
            )
        } else if let Ok((names, circuits)) =
            graph.find_indexed_circuits_with_limit(crate::ltm::ltm_circuit_budget())
        {
            // Dedup slow-path circuits whose stripped variable-level
            // node sequence matches a fast-path circuit. This drops the
            // per-element reflections of pure-A2A cycles that share
            // variables with a cross-element cycle (see the slow-path
            // subgraph-induction comment above for the topology). Each
            // dropped circuit would otherwise be re-collapsed into an
            // A2A `Loop` by `build_element_level_loops`, duplicating the
            // `Loop` the fast path already emitted.
            //
            // The match is rotation-invariant: both fast-path
            // (variable-level) and slow-path (element-level) Johnson
            // emit each cycle starting from its lex-smallest node, but
            // the rotations might still differ when two distinct slow-
            // path nodes happen to strip to the same variable name
            // (impossible for the simple-cycle case we dedupe here,
            // but we re-canonicalize defensively). Slow-path cycles
            // whose stripped names contain repeats cannot collapse onto
            // a fast-path cycle (Johnson emits simple cycles, so fast-
            // path entries always have distinct nodes); we skip the key
            // computation for those circuits.
            let fast_path_keys: HashSet<Vec<String>> = fast_path
                .iter()
                .map(|fp| canonical_cycle_rotation(&fp.variables))
                .collect();
            let mut filtered_circuits: Vec<Vec<u32>> = Vec::with_capacity(circuits.len());
            for circuit in circuits {
                // `names` holds element-suffixed labels (e.g. `a[nyc]`).
                // Stripping recovers the variable-level sequence used
                // to build fast-path keys.
                let stripped: Vec<String> = circuit
                    .iter()
                    .map(|i| strip_element_subscript(&names[*i as usize]).to_string())
                    .collect();
                let mut seen: HashSet<&str> = HashSet::with_capacity(stripped.len());
                let unique = stripped.iter().all(|s| seen.insert(s.as_str()));
                if unique {
                    let key = canonical_cycle_rotation(&stripped);
                    if fast_path_keys.contains(&key) {
                        continue;
                    }
                }
                filtered_circuits.push(circuit);
            }
            (
                LoopCircuitsResult {
                    names,
                    circuits: filtered_circuits,
                    truncated: false,
                },
                scc,
            )
        } else {
            // The slow-path element subgraph passed the SCC node gate but
            // its circuit count blew the budget (dense ≤50-node element
            // SCCs exist; see `MAX_LTM_CIRCUITS`). Propagate via the
            // slow-path `truncated` flag so the mode gate flips to
            // discovery instead of scoring an incomplete loop set.
            (
                LoopCircuitsResult {
                    names: Vec::new(),
                    circuits: Vec::new(),
                    truncated: true,
                },
                scc,
            )
        }
    };

    let truncated = slow_path.truncated;
    TieredCircuitsResult {
        fast_path,
        slow_path,
        slow_path_largest_scc,
        truncated,
    }
}

/// Return the rotation of `nodes` that starts at the lex-smallest entry.
///
/// The fast-path / slow-path dedup needs a rotation-invariant key for a
/// directed cycle. Johnson's algorithm emits each cycle starting at its
/// lex-smallest node, so for fast-path circuits and the stripped form of
/// slow-path circuits with all-distinct entries the input is already in
/// canonical form. We re-canonicalize defensively here so the dedup
/// remains correct if Johnson's emission order ever shifts.
///
/// `nodes` with repeated entries are returned as-is: such sequences are
/// only produced by cross-element cycles visiting the same variable at
/// multiple elements, and those cannot match any fast-path entry (which
/// always has distinct nodes). Callers that compute the dedup key must
/// pre-check that the stripped sequence is unique.
fn canonical_cycle_rotation(nodes: &[String]) -> Vec<String> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let mut best = 0;
    for i in 1..nodes.len() {
        if nodes[i] < nodes[best] {
            best = i;
        }
    }
    let mut rotated: Vec<String> = Vec::with_capacity(nodes.len());
    rotated.extend(nodes[best..].iter().cloned());
    rotated.extend(nodes[..best].iter().cloned());
    rotated
}

/// Strip an element-subscript suffix from a node name.
///
/// `population[nyc]` -> `population`; `population[nyc,boston]` ->
/// `population`; a name without `[` is returned unchanged. Mirrors
/// `crate::ltm::strip_subscript` (truncates at the last `[`, so a
/// hypothetical nested-bracket name would collapse fully); inlined
/// here to keep the tiered enumerator self-contained.
fn strip_element_subscript(name: &str) -> &str {
    match name.rfind('[') {
        Some(pos) => &name[..pos],
        None => name,
    }
}

/// Compute stock-to-stock cycle partitions at element granularity.
///
/// Element-level stocks like `population[NYC]` and `population[Boston]`
/// may be in the same partition (connected through cross-element feedback
/// like migration) or different partitions (if no cross-element feedback
/// exists). For scalar models, identical to `model_cycle_partitions`.
#[salsa::tracked(returns(ref))]
pub fn model_element_cycle_partitions(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> CyclePartitionsResult {
    let element_edges = model_element_causal_edges(db, model, project);
    let graph = causal_graph_from_element_edges(element_edges);
    let cp = graph.compute_cycle_partitions();
    CyclePartitionsResult {
        partitions: cp
            .partitions
            .into_iter()
            .map(|p| p.into_iter().map(|s| s.to_string()).collect())
            .collect(),
        stock_partition: cp
            .stock_partition
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    }
}

/// Every variable of a model in its lowered `Expr2` form, by canonical name:
/// handles to the per-variable memos, never a second copy of a lowered tree.
///
/// The one map builder for every whole-model consumer -- the unit pass
/// (`db::units::unit_model`) reads it as it is, and the causal graphs, the LTM
/// reference-site IR and aggregate-node enumeration read it through
/// [`model_lowered_variables`] -- so that they cannot disagree about what a
/// name resolves to. Each explicit variable's entry is
/// its `lowered_source_variable` memo's `Arc`; each helper's is its
/// `lowered_implicit_variable` memo's, except an element-scoped helper (a
/// per-element hoisted argument), whose entry is the memo's element-pinned
/// projection: the describers classify a read by its SPELLING, so `x[State]`
/// in a scalar equation would read as a dynamic index and cost the edge its
/// precision. The helper's fragment input spells every read the element pins
/// as the static index the compiler resolves it to
/// (`compiler::fragment::FragmentInput::element_pinned_target`); the compiler
/// is the one resolver, and the LTM edge into the helper names the slot the
/// helper's fragment reads. A helper whose fragment input cannot be built (its
/// body does not lower) keeps its unpinned memo and the errors it carries, as
/// any variable that fails to lower does; so does every helper of a model the
/// project's module graph reaches a cycle from (below). An explicit variable wins a
/// canonical-name collision with a helper -- unreachable today, since helper
/// names carry the reserved `$⁚` prefix, but stated so the two cannot differ.
///
/// Cached because the LTM pipeline reads it once per query that needs
/// polarity or module structure (on a world3 LTM compile, hundreds of times);
/// what it caches is a map of handles, so a memo backdated by an unrelated
/// edit leaves every reader's map equal.
#[salsa::tracked(returns(clone))]
pub(crate) fn model_written_variables(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> std::sync::Arc<crate::variable::LoweredVariableMap> {
    use simlin_base::common::{Canonical, Ident};

    let mut variables: crate::variable::LoweredVariableMap = IdentMap::default();
    for (name, source_var) in model.variables(db) {
        variables.insert(
            Ident::new(name),
            std::sync::Arc::clone(
                &lowered_source_variable(db, *source_var, model, project).variable,
            ),
        );
    }
    // The pinned projection is the helper's FRAGMENT input with its element
    // resolved (`FragmentInput::element_pinned_target`), and a fragment input
    // resolves every head to the compiler's shape -- a subscripted module-output
    // read (`m.outarr[d]`) pins through the instance's sub-model layout
    // (`model_shape`, a recursive query). A module cycle turns that query into
    // salsa's dependency-graph panic, and the unit pass reaches this map on a
    // cyclic project (its scope walk is iterative for that reason), so the
    // projection is taken only where the project's module graph is acyclic
    // from this model -- the same gate every LTM entry point passes before it
    // reads a helper's element -- and a cyclic project holds the memo's
    // unpinned handle, which the unit pass reads identically (a subscript
    // index carries no units).
    let module_graph = crate::db::project_module_graph(db, project);
    let pinning_allowed = module_graph.cycle_error_from(model.name(db)).is_none();
    let implicit_info = model_implicit_var_info(db, model, project);
    let mut helper_names: Vec<&String> = implicit_info.keys().collect();
    helper_names.sort_unstable();
    for name in helper_names {
        let ident: Ident<Canonical> = Ident::new(name);
        if variables.contains_key(&ident) {
            continue;
        }
        let Some(memo) = lowered_implicit_variable(db, model, project, name.clone()) else {
            continue;
        };
        let memo = &memo.variable;
        let entry = if pinning_allowed
            && memo.element_scope().is_some()
            // Only the lowered target is read off the input; the module
            // shapes it also carries do not enter it, so the plain overlay
            // keeps this memo overlay-independent.
            && let Ok(input) = crate::db::fragment_compile::implicit_fragment_input(
                db,
                &implicit_info[name],
                model,
                project,
                &[],
                crate::db::LtmOverlay::Off,
            ) {
            std::sync::Arc::new(input.element_pinned_target())
        } else {
            std::sync::Arc::clone(memo)
        };
        variables.insert(ident, entry);
    }

    std::sync::Arc::new(variables)
}

/// Every variable of a model as loop analysis describes it: the variables as
/// written ([`model_written_variables`]), except an arrayed variable whose
/// elements read one variable in more than one spelling, or read a position
/// the element computes (`c[Age - 1]`, `IF Age = 1`), which is described as
/// the equations of its elements with every read pinned to the element its
/// slot reads (`FragmentInput::elementwise_target`). The causal graphs, the
/// reference-site IR and the aggregate-node enumeration all read this map,
/// so loop analysis follows the reads the run makes and scores such a
/// variable as the same variable written element by element.
///
/// Taken only where the project's module graph is acyclic from this model,
/// as the helpers' pinned projection is. Where nothing is described
/// otherwise than as written, the map is the written one, handle for handle.
#[salsa::tracked(returns(clone))]
pub(crate) fn model_lowered_variables(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
) -> std::sync::Arc<crate::variable::LoweredVariableMap> {
    use simlin_base::common::Ident;

    let written = model_written_variables(db, model, project);
    if crate::db::project_module_graph(db, project)
        .cycle_error_from(model.name(db))
        .is_some()
    {
        return written;
    }
    let mut views = Vec::new();
    for (name, source_var) in model.variables(db) {
        let ident = Ident::new(name);
        let arrayed = written.get(&ident).is_some_and(|var| {
            [var.ast(), var.init_ast()]
                .into_iter()
                .flatten()
                .any(|ast| !matches!(ast, simlin_base::ast::Ast::Scalar(_)))
        });
        if !arrayed {
            continue;
        }
        let fragment = crate::db::var_fragment::explicit_fragment_input(
            db,
            *source_var,
            model,
            project,
            &[],
            crate::db::LtmOverlay::Off,
        );
        if let Some(view) = fragment.input.and_then(|input| input.elementwise_target()) {
            views.push((ident, std::sync::Arc::new(view)));
        }
    }
    if views.is_empty() {
        return written;
    }
    let mut variables = (*written).clone();
    variables.extend(views);
    std::sync::Arc::new(variables)
}

/// One lowered variable of `model` by name -- an explicit variable or a
/// helper, as [`model_lowered_variables`] holds it -- or `None` when the model
/// declares neither. A `&str`-taking wrapper over the tracked projection
/// below, so no caller has to own its name to ask.
pub(super) fn lowered_variable_by_name(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    var_name: &str,
) -> Option<std::sync::Arc<crate::variable::Variable>> {
    lowered_variable_named(db, model, project, var_name.to_string())
}

/// The salsa FIREWALL over [`model_lowered_variables`], and the reason this
/// is a tracked query rather than a plain map lookup.
///
/// The map is whole-model: any variable's equation edit changes it. A caller
/// that read it directly would depend on every variable in the model -- which
/// for `shaped_link_score` (tracked per `(from, to, shape)`, and
/// documented as "recomputed only when the involved variables change") means
/// one unrelated edit regenerating EVERY link score, on C-LEARN 6,721 of them
/// per keystroke. This query still reads the whole map and so re-executes on
/// any edit, but its VALUE is one handle, so salsa backdates it whenever that
/// variable's lowered form is unchanged and no reader re-runs. Same shape, and
/// the same reason, as `db::query::model_variable_by_name` over
/// `SourceModel::variables`.
///
/// Pinned by `db::ltm_tests::an_unrelated_equation_edit_does_not_regenerate_
/// every_link_score`, which counts query-body entries -- pointer equality
/// cannot see this, since backdating leaves the memo in place either way.
#[salsa::tracked(returns(clone))]
fn lowered_variable_named(
    db: &dyn Db,
    model: SourceModel,
    project: SourceProject,
    var_name: String,
) -> Option<std::sync::Arc<crate::variable::Variable>> {
    model_lowered_variables(db, model, project)
        .get(&simlin_base::common::Ident::<simlin_base::common::Canonical>::new(&var_name))
        .cloned()
}

#[cfg(test)]
mod emit_edges_for_reference_tests {
    use super::*;
    use simlin_base::common::{CanonicalDimensionName, CanonicalElementName};
    use simlin_base::dimensions::{Dimension, NamedDimension};

    /// Build a single-dim `Named` dimension from raw element names.
    /// Mirrors `make_named_dimension` in `ltm_augment.rs::tests` -- inlined
    /// here because that helper is private to the other test module.
    fn make_named_dimension(name: &str, elements: &[&str]) -> Dimension {
        let canonical_elements: Vec<CanonicalElementName> = elements
            .iter()
            .map(|e| CanonicalElementName::from_raw(e))
            .collect();
        let indexed: simlin_base::common::IdentMap<CanonicalElementName, usize> =
            canonical_elements
                .iter()
                .enumerate()
                .map(|(i, e)| (e.clone(), i + 1))
                .collect();
        Dimension::Named(
            CanonicalDimensionName::from_raw(name),
            NamedDimension {
                elements: canonical_elements,
                indexed_elements: indexed,
                maps_to: None,
                mappings: vec![],
            },
        )
    }

    /// An empty `DimensionsContext` for tests that don't exercise the
    /// mapped-dimension correspondence.
    fn empty_dim_ctx() -> simlin_base::dimensions::DimensionsContext {
        simlin_base::dimensions::DimensionsContext::from(&[])
    }

    /// Scalar source -> scalar target with `Bare` shape: a single
    /// from -> to edge, no expansion.
    #[test]
    fn scalar_to_scalar_bare_passthrough() {
        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();
        emit_edges_for_reference(
            "a",
            "b",
            &[],
            &[],
            &RefShape::Bare,
            None,
            &empty_dim_ctx(),
            BareSpelling::Equation,
            &mut edges,
        );

        let from = edges.get("a").expect("expected 'a' as a source key");
        assert_eq!(from.len(), 1);
        assert!(from.contains("b"));
    }

    /// Arrayed source -> arrayed target with `FixedIndex(["nyc"])`: only
    /// `pop[nyc]` should appear as a source key, and it must connect to
    /// every target element. `pop[boston]` must NOT appear as a source.
    #[test]
    fn fixed_index_to_arrayed_target() {
        let region = make_named_dimension("Region", &["NYC", "Boston"]);
        let dims = std::slice::from_ref(&region);
        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();

        emit_edges_for_reference(
            "pop",
            "rel",
            dims,
            dims,
            &RefShape::FixedIndex(vec!["nyc".to_string()]),
            None,
            &empty_dim_ctx(),
            BareSpelling::Equation,
            &mut edges,
        );

        let from = edges.get("pop[nyc]").expect("from key 'pop[nyc]'");
        assert!(from.contains("rel[nyc]"), "missing rel[nyc] in {from:?}");
        assert!(
            from.contains("rel[boston]"),
            "missing rel[boston] in {from:?}"
        );
        assert_eq!(from.len(), 2, "expected exactly 2 outgoing edges");
        assert!(
            !edges.contains_key("pop[boston]"),
            "pop[boston] must not appear as a source for FixedIndex(nyc)"
        );
    }

    /// Arrayed source -> arrayed target with `Bare` shape on identical
    /// dimensions: per-element diagonal `pop[d] -> rel[d]`. No off-diagonal
    /// edges.
    #[test]
    fn bare_same_dim_diagonal() {
        let region = make_named_dimension("Region", &["NYC", "Boston"]);
        let dims = std::slice::from_ref(&region);
        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();

        emit_edges_for_reference(
            "pop",
            "rel",
            dims,
            dims,
            &RefShape::Bare,
            None,
            &empty_dim_ctx(),
            BareSpelling::Equation,
            &mut edges,
        );

        let nyc = edges.get("pop[nyc]").expect("from key 'pop[nyc]'");
        assert_eq!(nyc.len(), 1, "diagonal: one outgoing edge");
        assert!(nyc.contains("rel[nyc]"));

        let boston = edges.get("pop[boston]").expect("from key 'pop[boston]'");
        assert_eq!(boston.len(), 1, "diagonal: one outgoing edge");
        assert!(boston.contains("rel[boston]"));
    }

    /// `target_element` narrows the FixedIndex emission to the pinned target.
    /// With `target_element = Some("boston")`, only `pop[nyc] -> rel[boston]`
    /// is emitted; the NYC target broadcast is suppressed. This mirrors the
    /// per-element `Ast::Arrayed` case used by the cross-element fixture.
    #[test]
    fn fixed_index_with_target_element_pins_to_one_target() {
        let region = make_named_dimension("Region", &["NYC", "Boston"]);
        let dims = std::slice::from_ref(&region);
        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();

        emit_edges_for_reference(
            "pop",
            "rel",
            dims,
            dims,
            &RefShape::FixedIndex(vec!["nyc".to_string()]),
            Some("boston"),
            &empty_dim_ctx(),
            BareSpelling::Equation,
            &mut edges,
        );

        let from = edges.get("pop[nyc]").expect("from key 'pop[nyc]'");
        assert_eq!(from.len(), 1, "expected exactly 1 outgoing edge");
        assert!(from.contains("rel[boston]"));
        assert!(!from.contains("rel[nyc]"));
    }

    /// `RefShape::Bare` with `target_element = Some("boston")` on identical
    /// dimensions: only the diagonal edge `pop[boston] -> rel[boston]` survives;
    /// the other diagonal edge `pop[nyc] -> rel[nyc]` is excluded because it
    /// does not reach the pinned target. This exercises the scratch-map +
    /// intersection path in the `Bare` branch of `emit_edges_for_reference`.
    #[test]
    fn bare_with_target_element_keeps_only_pinned_diagonal_edge() {
        let region = make_named_dimension("Region", &["NYC", "Boston"]);
        let dims = std::slice::from_ref(&region);
        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();

        emit_edges_for_reference(
            "pop",
            "rel",
            dims,
            dims,
            &RefShape::Bare,
            Some("boston"),
            &empty_dim_ctx(),
            BareSpelling::Equation,
            &mut edges,
        );

        // Only the boston diagonal edge should be present.
        let from_boston = edges
            .get("pop[boston]")
            .expect("pop[boston] must be a source");
        assert_eq!(
            from_boston.len(),
            1,
            "expected exactly one outgoing edge from pop[boston]"
        );
        assert!(
            from_boston.contains("rel[boston]"),
            "expected pop[boston] -> rel[boston]"
        );

        // pop[nyc] should either be absent or have no edges into rel[boston];
        // the diagonal for nyc is rel[nyc], which is not the pinned target.
        if let Some(from_nyc) = edges.get("pop[nyc]") {
            assert!(
                !from_nyc.contains("rel[boston]"),
                "pop[nyc] must not reach rel[boston] via Bare diagonal"
            );
            assert!(
                !from_nyc.contains("rel[nyc]"),
                "pop[nyc] -> rel[nyc] must be excluded when target_element = boston"
            );
        }
    }

    /// GH #527 / GH #997: a `Bare` edge between dimensions related by a
    /// declared mapping projects the executed correspondence's rows -- the
    /// diagonal under a positional `maps_to`, the map's rows under an explicit
    /// element map -- through [`bare_axis_pairing`].
    ///
    /// Exercised directly (no salsa pipeline) so the emitter-level projection
    /// is pinned on its own. The 2-element permuted map is the row where the
    /// map's answer and the ordinal's differ on every element; the 3-element
    /// 3-cycle after it separates "the map's row" from every other pairing, so
    /// a describer emitting the ordinal's row, a union of both, or a broadcast
    /// fails a different assertion each.
    #[test]
    fn bare_mapped_dims_project_the_executed_correspondence() {
        // Positional mapping: diagonal.
        let mut state = simlin_base::datamodel::Dimension::named(
            "State".to_string(),
            vec!["s1".to_string(), "s2".to_string()],
        );
        state.set_maps_to("Region".to_string());
        let region = simlin_base::datamodel::Dimension::named(
            "Region".to_string(),
            vec!["a".to_string(), "b".to_string()],
        );
        let dim_ctx =
            simlin_base::dimensions::DimensionsContext::from(&[state.clone(), region.clone()]);
        let from_dims = vec![simlin_base::dimensions::Dimension::from(&region)];
        let to_dims = vec![simlin_base::dimensions::Dimension::from(&state)];

        let mut edges: HashMap<String, BTreeSet<String>> = HashMap::new();
        emit_edges_for_reference(
            "x",
            "target",
            &from_dims,
            &to_dims,
            &RefShape::Bare,
            None,
            &dim_ctx,
            BareSpelling::Equation,
            &mut edges,
        );
        assert_eq!(
            edges.get("x[a]"),
            Some(&BTreeSet::from(["target[s1]".to_string()])),
            "positional mapping: x[a] feeds only its positional twin"
        );
        assert_eq!(
            edges.get("x[b]"),
            Some(&BTreeSet::from(["target[s2]".to_string()])),
            "positional mapping: x[b] feeds only its positional twin"
        );

        // Explicit element map (permuted s1↦b, s2↦a): the map's rows.
        let mut state_em = simlin_base::datamodel::Dimension::named(
            "State".to_string(),
            vec!["s1".to_string(), "s2".to_string()],
        );
        state_em.mappings = vec![simlin_base::datamodel::DimensionMapping {
            target: "Region".to_string(),
            element_map: vec![
                ("s1".to_string(), "b".to_string()),
                ("s2".to_string(), "a".to_string()),
            ],
        }];
        let dim_ctx_em =
            simlin_base::dimensions::DimensionsContext::from(&[state_em.clone(), region.clone()]);
        let to_dims_em = vec![simlin_base::dimensions::Dimension::from(&state_em)];

        let mut edges_em: HashMap<String, BTreeSet<String>> = HashMap::new();
        emit_edges_for_reference(
            "x",
            "target",
            &from_dims,
            &to_dims_em,
            &RefShape::Bare,
            None,
            &dim_ctx_em,
            BareSpelling::Equation,
            &mut edges_em,
        );
        assert_eq!(
            edges_em.get("x[a]"),
            Some(&BTreeSet::from(["target[s2]".to_string()])),
            "element map: x[a] feeds the target the map sends to it"
        );
        assert_eq!(
            edges_em.get("x[b]"),
            Some(&BTreeSet::from(["target[s1]".to_string()])),
            "element map: x[b] feeds the target the map sends to it"
        );

        // Three elements under the 3-cycle s1->b, s2->c, s3->a (the positional
        // diagonal would be s1->a, s2->b, s3->c): each source element feeds
        // exactly the ONE target the map names, never its ordinal twin and
        // never the third.
        let mut state3 = simlin_base::datamodel::Dimension::named(
            "State".to_string(),
            vec!["s1".to_string(), "s2".to_string(), "s3".to_string()],
        );
        state3.mappings = vec![simlin_base::datamodel::DimensionMapping {
            target: "Region".to_string(),
            element_map: vec![
                ("s1".to_string(), "b".to_string()),
                ("s2".to_string(), "c".to_string()),
                ("s3".to_string(), "a".to_string()),
            ],
        }];
        let region3 = simlin_base::datamodel::Dimension::named(
            "Region".to_string(),
            vec!["a".to_string(), "b".to_string(), "c".to_string()],
        );
        let dim_ctx3 =
            simlin_base::dimensions::DimensionsContext::from(&[state3.clone(), region3.clone()]);
        let mut edges3: HashMap<String, BTreeSet<String>> = HashMap::new();
        emit_edges_for_reference(
            "x",
            "target",
            &[simlin_base::dimensions::Dimension::from(&region3)],
            &[simlin_base::dimensions::Dimension::from(&state3)],
            &RefShape::Bare,
            None,
            &dim_ctx3,
            BareSpelling::Equation,
            &mut edges3,
        );
        for (src, mapped) in [("a", "s3"), ("b", "s1"), ("c", "s2")] {
            assert_eq!(
                edges3.get(&format!("x[{src}]")),
                Some(&BTreeSet::from([format!("target[{mapped}]")])),
                "x[{src}] must feed exactly the target the map names"
            );
        }
    }
}

#[cfg(test)]
mod loop_circuits_result_tests {
    use super::*;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::test_common::TestProject;

    fn compute_loop_circuits(project: &TestProject) -> LoopCircuitsResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;
        model_loop_circuits(&db, source_model, source_project).clone()
    }

    /// The shared name table should contain no duplicates and be sorted
    /// lexicographically -- the enumerator relies on lex-sorted indices
    /// for its small-start dedup, so the exposed table must preserve
    /// that invariant.
    #[test]
    fn test_loop_circuits_result_names_are_unique_and_sorted() {
        let project = TestProject::new("multi_node_loop")
            .stock("a", "10", &["f1"], &[], None)
            .flow("f1", "a * 0.1", None)
            .stock("b", "20", &["f2"], &[], None)
            .flow("f2", "b * 0.2", None);
        let result = compute_loop_circuits(&project);

        let mut sorted = result.names.clone();
        sorted.sort();
        assert_eq!(
            result.names, sorted,
            "names should be in lex-sorted order (the enumerator's canonical ordering)"
        );

        let mut dedup = result.names.clone();
        dedup.sort();
        dedup.dedup();
        assert_eq!(
            dedup.len(),
            result.names.len(),
            "names should contain no duplicates"
        );
    }

    /// A pure DAG produces zero circuits and an empty names table.
    /// Trimming names to cycle-participating nodes is what keeps the
    /// salsa LoopCircuitsResult stable under renames of acyclic
    /// variables -- see the `find_indexed_circuits_trims_names_to_cycle_participants`
    /// regression test in `ltm.rs::tests` for the positive-side invariant.
    #[test]
    fn test_loop_circuits_result_empty_on_dag() {
        let project = TestProject::new("dag_only")
            .scalar_const("a", 1.0)
            .scalar_aux("b", "a + 1")
            .scalar_aux("c", "b * 2");
        let result = compute_loop_circuits(&project);

        assert!(result.is_empty(), "pure DAG must produce zero circuits");
        assert_eq!(result.len(), 0);
        assert_eq!(result.to_named_circuits().len(), 0);
        assert!(
            result.names.is_empty(),
            "empty circuits must produce empty names table so salsa stays stable under acyclic-variable renames"
        );
    }
}

#[cfg(test)]
mod detected_loops_scc_gate_tests {
    use super::*;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::test_common::TestProject;

    /// Build a project whose causal graph contains an SCC of size
    /// `2 * stocks_in_cycle` by wiring `stocks_in_cycle` stocks in a
    /// ring: each `f_i` depends on `s_{i-1}` and feeds `s_i`.  The
    /// resulting SCC contains both the stocks and the flows.
    fn ring_project(stocks_in_cycle: usize) -> TestProject {
        let mut p = TestProject::new("ring").with_sim_time(0.0, 1.0, 1.0);
        for i in 0..stocks_in_cycle {
            let prev = (i + stocks_in_cycle - 1) % stocks_in_cycle;
            let stock = format!("s_{i}");
            let flow = format!("f_{i}");
            let prev_stock = format!("s_{prev}");
            p = p
                .stock(&stock, "0", &[flow.as_str()], &[], None)
                .flow(&flow, &prev_stock, None);
        }
        p
    }

    fn detect_loops(project: &TestProject) -> DetectedLoopsResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        model_detected_loops(&db, source_model, sync.project)
    }

    /// A small feedback loop must still be detected -- the SCC-size
    /// gate only fires when the largest SCC exceeds
    /// `MAX_LTM_SCC_NODES`.
    #[test]
    fn small_feedback_loop_is_detected() {
        let project = ring_project(2); // 2 stocks + 2 flows = 4-node SCC
        let result = detect_loops(&project);
        assert!(
            !result.loops.is_empty(),
            "4-node SCC is well under the 50-node gate; loops must still be returned"
        );
    }

    /// An SCC larger than `MAX_LTM_SCC_NODES` must short-circuit to
    /// an empty result without paying for Johnson's enumeration.
    /// This matches the behaviour of `model_ltm_variables`'s
    /// auto-flip gate on the element-level graph, so FFI and layout
    /// consumers of `model_detected_loops` do not force full
    /// enumeration on WRLD3-shape models (166-node SCC, 1.86M
    /// circuits, seconds-to-minutes of Johnson's work) before the
    /// LTM pipeline's own gate gets a chance to fire.
    #[test]
    fn oversized_scc_short_circuits_to_empty() {
        // Ring of 30 stocks + 30 flows = 60-node SCC, comfortably
        // above the 50-node threshold.
        let project = ring_project(30);
        let result = detect_loops(&project);
        assert!(
            result.loops.is_empty(),
            "60-node SCC must trip the MAX_LTM_SCC_NODES = 50 gate, got {} loops",
            result.loops.len()
        );
    }

    /// Important #1 (unit level): `model_detected_loops` must consult the
    /// SHARED `model_ltm_mode` gate, so forcing `ltm_discovery_mode` true on a
    /// SMALL model (whose SCC is well under the threshold) flips it to
    /// discovery and suppresses exhaustive enumeration -- it does NOT keep
    /// running Johnson and reporting enumerated loops the way the pre-fix gate
    /// (which read only the `causal_graph_with_modules` SCC size) did. The pin
    /// transfer is exercised end-to-end in `simulate_ltm_pinned.rs`; here we
    /// pin nothing, so user-forced discovery yields an empty loop list.
    #[test]
    fn user_forced_discovery_suppresses_enumeration_on_small_model() {
        let project = ring_project(2); // 4-node SCC, far under the 50 gate
        let datamodel = project.build_datamodel();
        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;

        // Default (exhaustive): the small loop is enumerated and the two
        // surfaces agree on Exhaustive.
        assert_eq!(
            model_ltm_mode(&db, source_model, sync.project),
            LtmMode::Exhaustive
        );
        assert!(
            !model_detected_loops(&db, source_model, sync.project)
                .loops
                .is_empty(),
            "a 4-node SCC must enumerate loops in exhaustive mode"
        );

        // Force discovery: both the shared gate and the FFI loop surface honor
        // it even though the SCC is tiny.
        crate::db::set_project_ltm_discovery_mode(&mut db, sync.project, true);
        assert_eq!(
            model_ltm_mode(&db, source_model, sync.project),
            LtmMode::Discovery,
            "user-forced discovery must be honored by the shared gate"
        );
        let detected = model_detected_loops(&db, source_model, sync.project);
        assert!(
            detected.loops.is_empty(),
            "user-forced discovery must suppress exhaustive enumeration (no pins here); got {} loops",
            detected.loops.len()
        );
    }
}

/// Tests for the `polarity_confidence` field surfaced on `DetectedLoop`
/// (issue #485).  The structural pipeline can only assign 1.0 or 0.0,
/// so these tests pin both ends of that boundary; the runtime-aware
/// classification (Rux/Bux) is covered by the
/// `LoopPolarity::from_runtime_scores` unit tests in `ltm/tests.rs`.
#[cfg(test)]
mod polarity_confidence_tests {
    use super::*;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::ltm::POLARITY_CONFIDENCE_THRESHOLD;
    use crate::test_common::TestProject;

    /// Helper: detect loops for a TestProject and return the result.
    fn detect_loops(project: &TestProject) -> DetectedLoopsResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        model_detected_loops(&db, source_model, sync.project)
    }

    /// A textbook reinforcing population loop has every link with a known
    /// positive polarity, so structural detection assigns confidence 1.0.
    #[test]
    fn structural_reinforcing_loop_has_full_confidence() {
        let project = TestProject::new("pop_growth")
            .stock("population", "100", &["births"], &[], None)
            .flow("births", "population * birth_rate", None)
            .aux("birth_rate", "0.02", None);
        let result = detect_loops(&project);
        assert_eq!(result.loops.len(), 1, "exactly one loop expected");
        let loop_item = &result.loops[0];
        assert_eq!(loop_item.polarity, DetectedLoopPolarity::Reinforcing);
        assert!(
            (loop_item.polarity_confidence - 1.0).abs() < f64::EPSILON,
            "fully-determined R loops must surface confidence 1.0, got {}",
            loop_item.polarity_confidence
        );
    }

    /// A goal-seeking balancing loop with all-known link polarities also
    /// gets confidence 1.0 from the structural pipeline.
    #[test]
    fn structural_balancing_loop_has_full_confidence() {
        let project = TestProject::new("goal_seek")
            .stock("level", "100", &["adjustment"], &[], None)
            .flow("adjustment", "gap / adjustment_time", None)
            .aux("gap", "goal - level", None)
            .aux("goal", "200", None)
            .aux("adjustment_time", "5", None);
        let result = detect_loops(&project);
        let balancing = result
            .loops
            .iter()
            .find(|l| l.polarity == DetectedLoopPolarity::Balancing)
            .expect("balancing loop must be present");
        assert!(
            (balancing.polarity_confidence - 1.0).abs() < f64::EPSILON,
            "fully-determined B loops must surface confidence 1.0, got {}",
            balancing.polarity_confidence
        );
    }

    /// A loop whose link polarity cannot be determined statically yields
    /// `Undetermined` with confidence 0.0 -- the structural pipeline has
    /// no signed runtime evidence at this point.  This pins the U-side
    /// of the binary structural confidence rule.  We use a non-monotonic
    /// graphical function (lookup table) on the feedback edge to force
    /// `LinkPolarity::Unknown`; the conservative loop-polarity rule then
    /// upgrades the loop to Undetermined.
    #[test]
    fn structural_undetermined_loop_has_zero_confidence() {
        use crate::testutils::{sim_specs_with_units, x_aux, x_flow, x_model, x_project, x_stock};
        use simlin_base::datamodel;

        let mut model_vars = vec![
            x_stock("water", "100", &[], &["outflow"], None),
            x_flow("outflow", "water * lookup(rate, water)", None),
        ];
        let mut lookup_var = x_aux("rate", "0", None);
        if let datamodel::Variable::Aux(aux) = &mut lookup_var {
            // Increasing then decreasing: monotonicity-inferring polarity
            // analysis must concede `Unknown` here.
            aux.gf = Some(datamodel::GraphicalFunction {
                kind: datamodel::GraphicalFunctionKind::Continuous,
                x_points: Some(vec![0.0, 50.0, 100.0, 150.0]),
                y_points: vec![0.1, 0.5, 0.2, 0.6],
                x_scale: datamodel::GraphicalFunctionScale {
                    min: 0.0,
                    max: 150.0,
                },
                y_scale: datamodel::GraphicalFunctionScale { min: 0.1, max: 0.6 },
            });
        }
        model_vars.push(lookup_var);

        let model = x_model("main", model_vars);
        let datamodel = x_project(sim_specs_with_units("months"), &[model]);
        let db = SimlinDb::default();
        let sync = crate::db::sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let result = model_detected_loops(&db, source_model, sync.project);
        assert!(!result.loops.is_empty(), "should detect at least one loop");
        let undetermined = result
            .loops
            .iter()
            .find(|l| l.polarity == DetectedLoopPolarity::Undetermined)
            .expect("loop containing non-monotone lookup must be Undetermined");
        assert!(
            undetermined.polarity_confidence.abs() < f64::EPSILON,
            "structural Undetermined loops carry confidence 0.0, got {}",
            undetermined.polarity_confidence
        );
    }

    /// End-to-end check: when LTM is enabled and a small model is
    /// simulated, runtime classification of single-sign loop scores
    /// is consistent with what an LTM consumer would derive from the
    /// simulated loop_score series for unambiguous loops.
    /// End-to-end check that `reclassify_loops_from_results` actually
    /// *changes* a loop's classification, not merely confirms an
    /// already-determined one.  The fixture carries two structurally
    /// determined loops (R births, B carrying-capacity) AND one loop whose
    /// structural polarity is `Undetermined` because its feedback runs through
    /// a parabola (the stock appears with conflicting signs, so the static
    /// analyzer concedes `Unknown`), but whose simulated loop score is
    /// single-signed because the stock stays on the rising arm of the
    /// parabola.  The helper must flip that loop from `Undetermined` to a
    /// determined polarity; neutering the helper would leave it `Undetermined`
    /// and fail the assertion.
    #[test]
    fn reclassify_changes_undetermined_loop_to_runtime_polarity() {
        use crate::db::{
            compile_project_incremental, model_ltm_variables, sync_from_datamodel_incremental,
        };
        use crate::vm::Vm;

        let datamodel_project = TestProject::new("mixed_polarity_confidence")
            .with_sim_time(0.0, 8.0, 1.0)
            // Two structurally determined loops.
            .stock("population", "10", &["births"], &["deaths"], None)
            .flow("births", "population * birth_rate", None)
            .flow("deaths", "population * population / capacity", None)
            .aux("birth_rate", "0.1", None)
            .aux("capacity", "100", None)
            // A structurally-Undetermined loop: the tank stock appears with
            // conflicting signs in `tank_effect` (positive in the first factor,
            // negative in the second), so the static polarity of the
            // tank -> tank_effect link is Unknown.  The parabola peaks at
            // tank == 500; the stock starts at 100 and grows slowly, staying on
            // the rising arm, so the runtime loop score is single-signed
            // positive.
            .stock("tank", "100", &["tank_growth"], &[], None)
            .aux("tank_effect", "tank * (1000 - tank) / 100000", None)
            .flow("tank_growth", "tank_effect", None)
            .build_datamodel();

        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel_incremental(&mut db, &datamodel_project, None);
        let source_model = sync.models["main"].source_model;
        let detected = model_detected_loops(&db, source_model, sync.project);

        // The tank loop is structurally Undetermined (confidence 0.0); the two
        // population loops are determined (confidence 1.0).
        let tank_loop_id = detected
            .loops
            .iter()
            .find(|l| {
                l.polarity == DetectedLoopPolarity::Undetermined
                    && l.variables.iter().any(|v| v.contains("tank"))
            })
            .map(|l| l.id.clone())
            .expect("the tank loop must be structurally Undetermined");
        let structural_tank_confidence = detected
            .loops
            .iter()
            .find(|l| l.id == tank_loop_id)
            .map(|l| l.polarity_confidence)
            .unwrap();
        assert!(
            structural_tank_confidence.abs() < f64::EPSILON,
            "structural Undetermined loop must carry confidence 0.0, got {structural_tank_confidence}"
        );

        let compiled =
            compile_project_incremental(&db, sync.project, "main", crate::db::LtmOverlay::On)
                .unwrap();
        let mut vm = Vm::new(compiled).unwrap();
        vm.run_to_end().unwrap();
        let results = vm.into_results();

        let loop_partitions = model_ltm_variables(&db, source_model, sync.project)
            .loop_partitions
            .clone();
        let mut reclassified = detected.loops.clone();
        reclassify_loops_from_results(&mut reclassified, &results, &loop_partitions);

        // The tank loop must flip from Undetermined to Reinforcing (its runtime
        // loop score is single-signed positive).  This is the assertion that
        // fails if the helper is neutered.
        let tank_after = reclassified
            .iter()
            .find(|l| l.id == tank_loop_id)
            .expect("tank loop survives reclassification with the same id");
        assert_eq!(
            tank_after.polarity,
            DetectedLoopPolarity::Reinforcing,
            "the structurally-Undetermined tank loop has a single-signed positive runtime \
             score, so reclassification must flip it to Reinforcing"
        );
        assert!(
            tank_after.polarity_confidence >= POLARITY_CONFIDENCE_THRESHOLD,
            "the reclassified tank loop's confidence {} should clear the {} threshold",
            tank_after.polarity_confidence,
            POLARITY_CONFIDENCE_THRESHOLD
        );

        // The two structurally determined loops keep their single sign.
        for loop_item in &reclassified {
            if loop_item.id == tank_loop_id {
                continue;
            }
            let var_name = format!("$\u{205A}ltm\u{205A}loop_score\u{205A}{}", loop_item.id);
            if !results.offsets.contains_key(var_name.as_str()) {
                continue;
            }
            assert!(
                !matches!(loop_item.polarity, DetectedLoopPolarity::Undetermined),
                "simulated single-sign loop {} must not classify as Undetermined",
                loop_item.id
            );
            assert!(
                loop_item.polarity_confidence >= POLARITY_CONFIDENCE_THRESHOLD,
                "loop {} runtime confidence {} should clear the {} threshold",
                loop_item.id,
                loop_item.polarity_confidence,
                POLARITY_CONFIDENCE_THRESHOLD
            );
        }
    }
}

/// Tests for the cycle-partition metadata surfaced on the exhaustive/pinned
/// loop surface (`DetectedLoop::partition` + `DetectedLoopsResult::partitions`,
/// GH #685).  Partition indices are result-scoped on both the exhaustive and
/// the discovery surface, so the cross-surface tests key on the partition's
/// stock-name SET, not the dense index.  Both surfaces partition stocks at
/// ELEMENT granularity (GH #746), so the stock set is a usable cross-surface
/// key for scalar and arrayed models alike -- pinned by
/// `exhaustive_and_discovery_partitions_agree_..._scalar` and
/// `exhaustive_and_discovery_partitions_agree_on_stock_sets_arrayed`.
/// `loop_node_sequence` reads the circuit off each link's `to`. The link
/// shapes here are the documented output of `build_element_level_loops`
/// for the hops named, not free inventions: a same-element A2A hop keeps
/// `to[e]` and strips `from`, a cross-dimensional hop keeps `from[e]` and
/// a bare `to`, an A2A loop's links are bare, and a hoisted reducer's agg
/// hop names the agg. `ltm_loop_nodes` (integration) pins the same
/// sequences through the real pipeline.
#[cfg(test)]
mod loop_node_sequence_tests {
    use super::loop_node_sequence;
    use crate::ltm::{Link, LinkPolarity, Loop, LoopPolarity};
    use simlin_base::common::Ident;

    fn link(from: &str, to: &str) -> Link {
        Link {
            from: Ident::new(from),
            to: Ident::new(to),
            polarity: LinkPolarity::Positive,
        }
    }

    fn loop_of(links: Vec<Link>) -> Loop {
        Loop {
            id: String::new(),
            links,
            stocks: vec![],
            polarity: LoopPolarity::Reinforcing,
            dimensions: vec![],
            slot_links: vec![],
        }
    }

    /// The mixed circuit `growth[boston] -> pop[boston] -> total`: the first
    /// link's `from` is the stripped `growth`, so a `from`-led reading would
    /// report `growth, pop[boston], total, growth[boston]`.
    #[test]
    fn a_mixed_loop_through_a_reducer_is_its_element_circuit() {
        let l = loop_of(vec![
            link("growth", "pop[boston]"),
            link("pop[boston]", "total"),
            link("total", "growth[boston]"),
        ]);
        assert_eq!(
            loop_node_sequence(&l),
            vec!["growth[boston]", "pop[boston]", "total"]
        );
    }

    /// Bare A2A links and cross-element links read the same either way; the
    /// sequence starts at the first link's source node.
    #[test]
    fn bare_and_cross_element_loops_start_at_the_first_source() {
        let a2a = loop_of(vec![link("pop", "growth"), link("growth", "pop")]);
        assert_eq!(loop_node_sequence(&a2a), vec!["pop", "growth"]);
        let cross = loop_of(vec![
            link("pop[nyc]", "migration[boston]"),
            link("migration[boston]", "pop[boston]"),
            link("pop[boston]", "migration[nyc]"),
            link("migration[nyc]", "pop[nyc]"),
        ]);
        assert_eq!(
            loop_node_sequence(&cross),
            vec![
                "pop[nyc]",
                "migration[boston]",
                "pop[boston]",
                "migration[nyc]"
            ]
        );
    }

    /// A synthetic agg hop is trimmed, including its slot suffix, and an
    /// empty loop reports no nodes.
    #[test]
    fn agg_hops_are_trimmed_and_an_empty_loop_is_empty() {
        let agg = format!("{}[nyc]", crate::ltm_agg::synthetic_agg_name(3));
        let l = loop_of(vec![
            link("pop[nyc]", &agg),
            link(&agg, "growth[nyc]"),
            link("growth", "pop[nyc]"),
        ]);
        assert_eq!(loop_node_sequence(&l), vec!["pop[nyc]", "growth[nyc]"]);
        assert!(loop_node_sequence(&loop_of(vec![])).is_empty());
    }
}

#[cfg(test)]
mod detected_loop_partition_tests {
    use super::*;
    use crate::analysis::analyze_model;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::test_common::TestProject;
    use std::collections::BTreeSet;

    fn detect_loops(project: &TestProject) -> DetectedLoopsResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        model_detected_loops(&db, source_model, sync.project)
    }

    /// Each returned `DetectedLoopsResult.partitions[k]` as a sorted stock set.
    fn partition_stock_sets(result: &DetectedLoopsResult) -> Vec<BTreeSet<String>> {
        result
            .partitions
            .iter()
            .map(|p| p.stocks.iter().cloned().collect())
            .collect()
    }

    /// Two independent reinforcing loops -- two disjoint stocks, each with its
    /// own self-feeding flow -- form two distinct stock-to-stock SCCs and so
    /// must land in two distinct partitions, each loop keyed to its own
    /// partition with `loop_count == 1`.
    #[test]
    fn two_independent_loops_get_distinct_partitions() {
        let project = TestProject::new("two_loops")
            .stock("pop_a", "100", &["births_a"], &[], None)
            .flow("births_a", "pop_a * 0.02", None)
            .stock("pop_b", "50", &["births_b"], &[], None)
            .flow("births_b", "pop_b * 0.03", None);
        let result = detect_loops(&project);

        assert_eq!(result.loops.len(), 2, "two independent loops expected");
        assert_eq!(
            result.partitions.len(),
            2,
            "two disjoint stock SCCs => two partitions"
        );

        // Every loop carries a partition, and the two partitions are distinct.
        let p0 = result.loops[0]
            .partition
            .expect("loop 0 must resolve a partition");
        let p1 = result.loops[1]
            .partition
            .expect("loop 1 must resolve a partition");
        assert_ne!(p0, p1, "independent loops must be in different partitions");

        // Each partition is exactly one stock with one loop.
        for part in &result.partitions {
            assert_eq!(part.loop_count, 1);
            assert_eq!(part.stocks.len(), 1);
        }
        let sets = partition_stock_sets(&result);
        assert!(sets.iter().any(|s| s.contains("pop_a")));
        assert!(sets.iter().any(|s| s.contains("pop_b")));
    }

    /// A coupled predator-prey core -- two stocks mutually reachable through
    /// their flows -- forms ONE stock-to-stock SCC.  Every enumerated loop
    /// through that core must therefore share a single partition index, and
    /// that partition's stock set is both stocks.
    #[test]
    fn coupled_core_loops_share_one_partition() {
        // prey grows on its own and is eaten (depends on predator); predator
        // grows by eating prey and dies on its own.  prey<->predator are
        // mutually reachable => one SCC.
        let project = TestProject::new("pred_prey")
            .stock("prey", "100", &["prey_births"], &["predation"], None)
            .stock("predator", "20", &["pred_births"], &["pred_deaths"], None)
            .flow("prey_births", "prey * 0.1", None)
            .flow("predation", "prey * predator * 0.01", None)
            .flow("pred_births", "prey * predator * 0.005", None)
            .flow("pred_deaths", "predator * 0.1", None);
        let result = detect_loops(&project);

        assert!(
            !result.loops.is_empty(),
            "coupled core must enumerate loops"
        );
        assert_eq!(
            result.partitions.len(),
            1,
            "one coupled SCC => exactly one partition, got {:?}",
            result.partitions
        );
        // Every loop shares the single partition index 0.
        for l in &result.loops {
            assert_eq!(
                l.partition,
                Some(0),
                "every loop in the coupled core must share partition 0"
            );
        }
        assert_eq!(result.partitions[0].loop_count, result.loops.len());
        let set: BTreeSet<&str> = result.partitions[0]
            .stocks
            .iter()
            .map(|s| s.as_str())
            .collect();
        assert!(set.contains("prey") && set.contains("predator"));
    }

    /// For a SCALAR model the exhaustive and discovery surfaces must agree on
    /// the partition STOCK SETS.  Indices are result-scoped and may differ; the
    /// stock-name sets must not -- a scalar stock's variable-level name and
    /// its (sole) element-level name coincide.  The arrayed counterpart
    /// (`..._agree_on_stock_sets_arrayed`) pins the same agreement at element
    /// granularity (GH #746).
    #[test]
    fn exhaustive_and_discovery_partitions_agree_on_stock_sets_scalar() {
        let project = TestProject::new("two_loops_xsurface")
            .with_sim_time(0.0, 5.0, 1.0)
            .stock("pop_a", "100", &["births_a"], &[], None)
            .flow("births_a", "pop_a * 0.02", None)
            .stock("pop_b", "50", &["births_b"], &[], None)
            .flow("births_b", "pop_b * 0.03", None);
        let datamodel = project.build_datamodel();
        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;

        let exhaustive = model_detected_loops(&db, source_model, sync.project);
        let exhaustive_sets: BTreeSet<BTreeSet<String>> =
            partition_stock_sets(&exhaustive).into_iter().collect();

        let analysis = analyze_model(&datamodel, &mut db, sync.project, "main", None)
            .expect("analyze_model must succeed");
        let discovery_sets: BTreeSet<BTreeSet<String>> = analysis
            .partitions
            .iter()
            .map(|p| p.stocks.iter().cloned().collect())
            .collect();

        assert!(
            !exhaustive_sets.is_empty(),
            "exhaustive must report partitions"
        );
        assert!(
            !discovery_sets.is_empty(),
            "discovery must report partitions"
        );
        assert_eq!(
            exhaustive_sets, discovery_sets,
            "exhaustive and discovery must report the same partition stock sets"
        );
    }

    /// For an ARRAYED (A2A) model the two surfaces now partition stocks at the
    /// SAME (element-level) granularity (GH #746): `model_detected_loops`
    /// resolves partitions over `model_element_cycle_partitions` -- the same
    /// element-keyed map the scored surface's `loop_partitions` and the
    /// discovery surface's `attach_partition_metadata` use -- so the partition
    /// STOCK SETS (the durable cross-surface identity) agree for arrayed
    /// models too, naming the per-element stocks `population[nyc]` /
    /// `population[boston]` on both surfaces.  (Before GH #746 the exhaustive
    /// surface partitioned the VARIABLE-level stock graph, naming a bare
    /// `population`, so the stock set was a reliable cross-surface key only
    /// for scalar models -- the divergence this test used to pin.)
    #[test]
    fn exhaustive_and_discovery_partitions_agree_on_stock_sets_arrayed() {
        // population[Region] coupled to itself through SUM(population[*]) is the
        // canonical cross-element A2A loop: one variable-level SCC ({population})
        // that the element graph expands into per-region element stocks.
        let project = TestProject::new("a2a_xsurface")
            .with_sim_time(0.0, 5.0, 1.0)
            .named_dimension("Region", &["NYC", "Boston"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "SUM(population[*]) * 0.01", None);
        let datamodel = project.build_datamodel();
        let mut db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;

        let exhaustive = model_detected_loops(&db, source_model, sync.project);
        let exhaustive_stocks: BTreeSet<String> = exhaustive
            .partitions
            .iter()
            .flat_map(|p| p.stocks.iter().cloned())
            .collect();

        let analysis = analyze_model(&datamodel, &mut db, sync.project, "main", None)
            .expect("analyze_model must succeed");
        let discovery_stocks: BTreeSet<String> = analysis
            .partitions
            .iter()
            .flat_map(|p| p.stocks.iter().cloned())
            .collect();

        assert!(
            !exhaustive_stocks.is_empty(),
            "exhaustive must report a partition for the A2A loop"
        );
        assert!(
            !discovery_stocks.is_empty(),
            "discovery must report a partition for the A2A loop"
        );

        // Both surfaces are element-level: subscripted `population[nyc]` etc.,
        // and no bare variable-level `population`.
        for (label, stocks) in [
            ("exhaustive", &exhaustive_stocks),
            ("discovery", &discovery_stocks),
        ] {
            assert!(
                stocks.iter().any(|s| s.starts_with("population[")),
                "{label} partition must name element-level stocks like `population[nyc]`, got {stocks:?}"
            );
            assert!(
                !stocks.contains("population"),
                "{label} partition must NOT carry the bare variable-level `population`, got {stocks:?}"
            );
        }

        // The granularities now match, so the stock SETS are a usable
        // cross-surface key for arrayed models too.
        assert_eq!(
            exhaustive_stocks, discovery_stocks,
            "exhaustive and discovery must report the same element-level partition stock sets"
        );
    }
}

#[cfg(test)]
#[path = "element_graph_tests.rs"]
mod element_graph_tests;

#[cfg(test)]
mod tiered_circuits_tests {
    //! Integration tests for `model_loop_circuits_tiered`. Exercises
    //! the salsa pipeline on small synthetic fixtures and pins the
    //! fast-path / slow-path partition.
    use super::*;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::test_common::TestProject;

    fn tiered(project: &TestProject) -> TieredCircuitsResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;
        model_loop_circuits_tiered(&db, source_model, source_project).clone()
    }

    /// Pure-A2A model: `population[r] -> births[r] -> population[r]`
    /// (with N=3) classifies as one fast-path PureSameElementA2A
    /// cycle with `dimensions = [Region]`. The slow-path subgraph is
    /// empty -- no element-level Johnson runs.
    #[test]
    fn pure_a2a_model_emits_one_fast_path_cycle_no_slow_path() {
        let project = TestProject::new("pure_a2a")
            .named_dimension("Region", &["NYC", "Boston", "LA"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "population * 0.1", None);

        let result = tiered(&project);

        assert_eq!(
            result.fast_path.len(),
            1,
            "expected one fast-path circuit for pure-A2A loop, got {result:?}"
        );
        let fp = &result.fast_path[0];
        let var_set: BTreeSet<&str> = fp.variables.iter().map(|s| s.as_str()).collect();
        assert_eq!(var_set, ["births", "population"].iter().copied().collect());
        assert_eq!(
            fp.dimensions.len(),
            1,
            "PureSameElementA2A cycle must carry shared dimension list"
        );
        assert_eq!(fp.dimensions[0], "region");

        assert_eq!(
            result.slow_path.len(),
            0,
            "pure-A2A model must produce no slow-path circuits"
        );
    }

    /// A dense SCC can defeat the node-count gate (`MAX_LTM_SCC_NODES`):
    /// elementary-circuit count is super-exponential in density, so
    /// Johnson carries a circuit budget (`MAX_LTM_CIRCUITS`). When it
    /// trips (here via the test override on a 2-loop model), the tiered
    /// result must report `truncated` -- with empty circuit lists, NOT a
    /// partial set that downstream code would read as "all loops" -- and
    /// the shared mode gate must flip to Discovery so the exhaustive
    /// pipeline (and `model_detected_loops`) never consumes it.
    #[test]
    fn circuit_budget_truncation_propagates_and_flips_mode() {
        let _guard = crate::ltm::LtmCircuitBudgetGuard::new(1);

        let project = TestProject::new("budget_trip")
            .stock("s", "100", &["in_f"], &["out_f"], None)
            .flow("in_f", "s * 0.1", None)
            .flow("out_f", "s * 0.05", None);
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;

        let result = model_loop_circuits_tiered(&db, source_model, source_project);
        assert!(
            result.truncated,
            "a 2-circuit model under a budget of 1 must report truncation, got {result:?}"
        );
        assert!(
            result.fast_path.is_empty() && result.slow_path.is_empty(),
            "truncated tiered result must carry no (unreliable) circuits, got {result:?}"
        );

        assert_eq!(
            crate::db::model_ltm_mode(&db, source_model, source_project),
            crate::db::LtmMode::Discovery,
            "circuit-budget truncation must flip the shared mode gate to Discovery"
        );

        // `model_detected_loops` consults the same gate: in discovery mode it
        // reports pins only (none here), never a partial enumeration.
        let detected = model_detected_loops(&db, source_model, source_project);
        assert!(
            detected.loops.is_empty(),
            "model_detected_loops must agree with the flipped mode gate, got {:?}",
            detected.loops
        );
    }

    /// End-to-end pin of the dense-SCC OOM fix at the PRODUCTION budget
    /// (no test override): a near-complete digraph of 10 auxes + flow +
    /// stock stays far under `MAX_LTM_SCC_NODES` (12-node SCC) but holds
    /// over a million elementary circuits. Uncapped Johnson allocated
    /// tens of GB on graphs like this before any gate could fire; with
    /// `MAX_LTM_CIRCUITS` the enumeration aborts at the budget (bounded
    /// time and memory) and the model flips to Discovery.
    #[test]
    fn dense_scc_under_node_gate_flips_to_discovery_at_production_budget() {
        let mut project = TestProject::new("dense_scc");
        const N: usize = 10;
        for i in 0..N {
            let others: Vec<String> = (0..N)
                .filter(|j| *j != i)
                .map(|j| format!("a_{j}"))
                .collect();
            let eqn = format!("{} + s", others.join(" + "));
            project = project.scalar_aux(&format!("a_{i}"), &eqn);
        }
        let project = project
            .flow("f", "a_0", None)
            .stock("s", "100", &["f"], &[], None);
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;

        assert!(
            model_loop_circuits_tiered(&db, source_model, source_project).truncated,
            "a 12-node dense SCC must trip the production circuit budget"
        );
        assert_eq!(
            crate::db::model_ltm_mode(&db, source_model, source_project),
            crate::db::LtmMode::Discovery,
        );
    }

    /// Pure-scalar model: a closed feedback loop between scalar
    /// variables. Classifies as one fast-path PureScalar cycle. The
    /// slow-path subgraph is empty.
    #[test]
    fn pure_scalar_loop_emits_one_fast_path_cycle_no_slow_path() {
        let project = TestProject::new("scalar_loop")
            .stock("x", "100", &["inflow"], &[], None)
            .flow("inflow", "x * 0.1", None);

        let result = tiered(&project);

        assert_eq!(
            result.fast_path.len(),
            1,
            "expected one scalar fast-path cycle, got {result:?}"
        );
        assert!(
            result.fast_path[0].dimensions.is_empty(),
            "scalar cycle must carry empty dimensions"
        );

        assert_eq!(
            result.slow_path.len(),
            0,
            "scalar model must produce no slow-path circuits"
        );
    }

    /// Wildcard reducer in a feedback loop forces the cycle into the
    /// slow-path subgraph. Pure-A2A cycles in the same model still
    /// land in the fast path.
    #[test]
    fn wildcard_reducer_lands_in_slow_path_a2a_in_fast_path() {
        // `population -> share -> population` would close a cycle, but
        // in this minimal model `share` doesn't feed back. So the only
        // cycle is the population's stock self-loop via births. We need
        // a scenario where the wildcard reducer is part of a feedback
        // loop, which requires the reducer's output to influence the
        // source.
        //
        // Build: population[r] (stock with births[r] inflow) +
        // births[r] = population * SUM(population[*]) / 100
        // (births depends on both population[r] bare and SUM(population[*])).
        // The cycle is population -> births -> population, but the
        // population->births edge has both Bare and Wildcard shapes,
        // so the cycle classifier returns CrossElementOrMixed.
        let project = TestProject::new("mixed")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow(
                "births[Region]",
                "population * SUM(population[*]) * 0.0001",
                None,
            );

        let result = tiered(&project);

        // No fast-path cycle for this model -- the only structural
        // cycle (population -> births -> population) classifies as
        // cross-element/mixed.
        assert_eq!(
            result.fast_path.len(),
            0,
            "wildcard-mixed model must produce no fast-path cycles, got {result:?}"
        );
        // Slow-path subgraph contains population, births element-level
        // nodes; Johnson on that subgraph must find at least one
        // element-level circuit.
        assert!(
            !result.slow_path.is_empty(),
            "wildcard-mixed model must produce slow-path circuits"
        );
    }

    /// Mixed model: a pure-A2A loop AND a cross-element loop coexist.
    /// The pure-A2A loop lands in the fast path; the cross-element
    /// loop variables drive the slow-path subgraph.
    #[test]
    fn mixed_model_partitions_correctly() {
        let project = TestProject::new("split")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "population * 0.05", None)
            .scalar_aux("total", "SUM(population[*])");

        let result = tiered(&project);

        // The pure-A2A population<->births cycle is a fast-path entry.
        assert_eq!(
            result.fast_path.len(),
            1,
            "expected one fast-path entry, got {result:?}"
        );
        // total isn't part of any cycle (no variable references back to
        // population from total), so the slow-path is empty.
        assert_eq!(
            result.slow_path.len(),
            0,
            "no cross-element cycle exists; slow path must be empty"
        );
    }

    /// Structural-win demonstration: pure-A2A model with N elements.
    ///
    /// Today's `model_element_loop_circuits` enumerates one circuit
    /// per element (N circuits) even though `build_element_level_loops`
    /// collapses them all back into one A2A Loop. The tiered
    /// enumerator emits exactly one fast-path circuit and runs zero
    /// element-level Johnson on the slow-path subgraph -- O(1) work
    /// instead of O(N).
    ///
    /// This test pins the circuit-count inequality and the empty
    /// slow-path subgraph in a single fixture. The post-2026-04-25
    /// per-reference refactor already broke up the element graph into
    /// N independent SCCs of size 2 each (one per element); the new
    /// win is that we no longer pay for Johnson on each of those
    /// N SCCs.
    ///
    /// Calls the legacy `model_element_loop_circuits` (now
    /// `#[deprecated]` for new LTM callers) to compare the legacy
    /// circuit count against the tiered enumerator's fast-path output;
    /// that's the load-bearing comparison this test exists to pin.
    #[allow(deprecated)]
    #[test]
    fn pure_a2a_eliminates_per_element_circuit_redundancy() {
        const N: usize = 30;
        let elements: Vec<String> = (0..N).map(|i| format!("e{i}")).collect();
        let elem_refs: Vec<&str> = elements.iter().map(String::as_str).collect();
        let project = TestProject::new("dense_a2a_circuits")
            .named_dimension("Region", &elem_refs)
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "population * 0.1", None);

        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;

        // Legacy element-level Johnson: one circuit per element
        // because the per-reference refactor produces N independent
        // SCCs of size 2.
        let legacy = model_element_loop_circuits(&db, source_model, source_project);
        assert_eq!(
            legacy.len(),
            N,
            "legacy element-level Johnson must enumerate {N} circuits for N-element pure-A2A model"
        );

        // Tiered enumerator: one fast-path cycle, zero slow-path
        // circuits, zero slow-path SCC. The element-level Johnson is
        // skipped entirely.
        let tiered = model_loop_circuits_tiered(&db, source_model, source_project);
        assert_eq!(
            tiered.fast_path.len(),
            1,
            "tiered enumerator must emit exactly one fast-path A2A cycle"
        );
        assert_eq!(
            tiered.slow_path.len(),
            0,
            "tiered enumerator must run zero element-level Johnson on pure-A2A model"
        );
        assert_eq!(
            tiered.slow_path_largest_scc, 0,
            "slow-path subgraph SCC must be 0 (no cross-element / mixed cycles)"
        );

        // Variable-level SCC: 2 (population, births). The new gate
        // keys on this value, well under the 50-node threshold.
        let var_edges = model_causal_edges(&db, source_model, source_project);
        let var_scc = causal_graph_from_edges(var_edges).largest_scc_size();
        assert_eq!(
            var_scc, 2,
            "variable-level SCC must be 2 (population, births), got {var_scc}"
        );
    }
}

#[cfg(test)]
mod classify_cycle_tests {
    //! Pure-function tests for `classify_cycle`. The classifier reads
    //! a per-edge shape map and a per-variable dim lookup; we build
    //! both inputs directly without going through the salsa pipeline
    //! so the tests are fast and self-contained.
    use super::*;
    use simlin_base::common::{CanonicalDimensionName, CanonicalElementName};
    use simlin_base::dimensions::{Dimension, NamedDimension};

    /// Helper: build a single-dim Named dimension whose elements are
    /// `["a", "b"]`. The `name` is the canonical dimension name.
    fn make_dim(name: &str) -> Dimension {
        let elements = vec![
            CanonicalElementName::from_raw("a"),
            CanonicalElementName::from_raw("b"),
        ];
        let indexed: simlin_base::common::IdentMap<CanonicalElementName, usize> = elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.clone(), i + 1))
            .collect();
        Dimension::Named(
            CanonicalDimensionName::from_raw(name),
            NamedDimension {
                elements,
                indexed_elements: indexed,
                maps_to: None,
                mappings: vec![],
            },
        )
    }

    /// Helper: closure that maps every name in `arrayed` to `dims`,
    /// every other name to scalar (empty Vec).
    fn dim_lookup<'a>(
        arrayed: &'a [&'a str],
        dims: &'a [Dimension],
    ) -> impl Fn(&str) -> Vec<Dimension> + 'a {
        move |name| {
            if arrayed.contains(&name) {
                dims.to_vec()
            } else {
                Vec::new()
            }
        }
    }

    fn shapes_with(edges: &[(&str, &str, &[RefShape])]) -> EdgeShapesResult {
        let mut edge_shapes: HashMap<(String, String), BTreeSet<RefShape>> = HashMap::new();
        for (from, to, shapes) in edges {
            let set: BTreeSet<RefShape> = shapes.iter().cloned().collect();
            edge_shapes.insert((from.to_string(), to.to_string()), set);
        }
        EdgeShapesResult {
            edge_shapes,
            agg_routed_edges: BTreeSet::new(),
            target_restricted_edges: BTreeSet::new(),
        }
    }

    #[test]
    fn pure_scalar_two_node_cycle() {
        let cycle = vec!["a".to_string(), "b".to_string()];
        let edges = shapes_with(&[("a", "b", &[RefShape::Bare]), ("b", "a", &[RefShape::Bare])]);
        let lookup = dim_lookup(&[], &[]);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::PureScalar
        );
    }

    /// GH #737, rule 1b: an all-scalar, all-Bare cycle whose edge is
    /// ThroughAgg-routed (a scalar feeder of a hoisted reducer) must NOT
    /// classify PureScalar -- the loop has to be built from the element
    /// circuit that traverses the synthetic agg node.
    #[test]
    fn agg_routed_bare_edge_forces_slow_path() {
        let cycle = vec!["total".to_string(), "scale".to_string(), "grow".to_string()];
        let mut edges = shapes_with(&[
            ("total", "scale", &[RefShape::Bare]),
            ("scale", "grow", &[RefShape::Bare]),
            ("grow", "total", &[RefShape::Bare]),
        ]);
        let lookup = dim_lookup(&[], &[]);
        // Without the routing marker the cycle is PureScalar (sanity check
        // that the marker, not the shapes, drives the reclassification).
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::PureScalar
        );
        edges
            .agg_routed_edges
            .insert(("scale".to_string(), "grow".to_string()));
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    /// Rule 2's other marker: an all-Bare cycle over one shared dimension
    /// whose edge is target-restricted (the target reads the source in a
    /// strict subset of its `Ast::Arrayed` slots) must NOT classify
    /// PureSameElementA2A -- a fast-path loop over the whole dimension would
    /// claim slots no circuit exists at.
    #[test]
    fn target_restricted_bare_edge_forces_slow_path() {
        let dim = make_dim("region");
        let cycle = vec!["population".to_string(), "births".to_string()];
        let mut edges = shapes_with(&[
            ("population", "births", &[RefShape::Bare]),
            ("births", "population", &[RefShape::Bare]),
        ]);
        let dims = vec![dim];
        let lookup = dim_lookup(&["population", "births"], &dims);
        // Without the marker the cycle is the A2A fast path (sanity check
        // that the marker, not the shapes or dimensions, reclassifies it).
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::PureSameElementA2A {
                dimensions: vec!["region".to_string()],
            }
        );
        edges
            .target_restricted_edges
            .insert(("population".to_string(), "births".to_string()));
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    /// The plain-`Ast::Arrayed` form of a target-restricted edge, end to
    /// end: `births` reads `population` in its NYC slot only, so the loop
    /// exists at NYC and nowhere else. On shapes and dimensions alone
    /// (`{Bare}`, both variables over `[Region]`) the cycle would take the
    /// fast path as one A2A loop over every element, scoring two loops that
    /// do not exist; `model_edge_shapes` records the restriction, the tiered
    /// enumerator takes the element-level slow path, which finds the NYC
    /// circuit alone, and the loop builder emits it as ONE scalar loop whose
    /// score is live in the simulation.
    #[test]
    fn partial_slot_arrayed_reference_takes_the_slow_path() {
        use crate::db::{
            DiagnosticError, SimlinDb, collect_all_diagnostics, model_ltm_variables,
            sync_from_datamodel,
        };
        use crate::test_common::TestProject;

        let project = TestProject::new("partial_slot")
            .with_sim_time(0.0, 4.0, 1.0)
            .named_dimension("Region", &["NYC", "Boston", "LA"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow_with_ranges(
                "births[Region]",
                vec![("NYC", "population * 0.1"), ("Boston", "0"), ("LA", "0")],
            );
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let (model, source_project) = (sync.models["main"].source, sync.project);

        let shapes = model_edge_shapes(&db, model, source_project);
        assert_eq!(
            shapes.target_restricted_edges,
            [("population".to_string(), "births".to_string())]
                .into_iter()
                .collect::<BTreeSet<_>>(),
            "the NYC-only read is the one restricted edge; got {shapes:?}"
        );

        let result = model_loop_circuits_tiered(&db, model, source_project);
        assert!(
            result.fast_path.is_empty(),
            "a restricted edge must keep the cycle off the A2A fast path, got {result:?}"
        );
        let circuits: Vec<BTreeSet<&str>> = (0..result.slow_path.circuits.len())
            .map(|i| result.slow_path.circuit_names(i).collect())
            .collect();
        assert_eq!(
            circuits,
            vec![
                ["births[nyc]", "population[nyc]"]
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            ],
            "the element graph holds the NYC circuit and no other"
        );

        let ltm = model_ltm_variables(&db, model, source_project);
        let loop_scores: Vec<&crate::db::LtmSyntheticVar> = ltm
            .vars
            .iter()
            .filter(|v| v.name.starts_with("$\u{205A}ltm\u{205A}loop_score\u{205A}"))
            .collect();
        assert_eq!(
            loop_scores.len(),
            1,
            "one loop, at NYC; got {:?}",
            loop_scores.iter().map(|v| &v.name).collect::<Vec<_>>()
        );
        assert!(
            loop_scores[0].dimensions.is_empty(),
            "the NYC loop is one scalar loop, not an A2A loop over Region: {:?}",
            loop_scores[0]
        );

        let failures: Vec<String> =
            collect_all_diagnostics(&db, source_project, crate::db::LtmOverlay::On)
                .iter()
                .filter_map(|d| match &d.error {
                    DiagnosticError::Assembly(msg) if msg.contains("failed to compile") => {
                        Some(format!("{:?}: {msg}", d.variable))
                    }
                    _ => None,
                })
                .collect();
        assert!(
            failures.is_empty(),
            "LTM fragments failed to compile:\n{failures:?}"
        );

        let compiled = crate::db::compile_project_incremental(
            &db,
            source_project,
            "main",
            crate::db::LtmOverlay::On,
        )
        .expect("the LTM-enabled fixture compiles");
        let mut vm = crate::vm::Vm::new(compiled.clone()).expect("VM creation succeeds");
        vm.run_to_end().expect("the simulation runs to completion");
        let results = vm.into_results();
        let name = &loop_scores[0].name;
        let offset = *compiled
            .offsets
            .get(name.as_str())
            .unwrap_or_else(|| panic!("{name} has no results offset"));
        let series: Vec<f64> = (0..results.step_count)
            .map(|step| results.data[step * results.step_size + offset])
            .collect();
        assert!(
            series.iter().any(|v| v.is_finite() && *v != 0.0),
            "{name} is identically zero across the run, which is what a dropped \
             fragment looks like: {series:?}"
        );
    }

    #[test]
    fn pure_a2a_two_node_cycle_emits_dims() {
        let dim = make_dim("region");
        let cycle = vec!["pop".to_string(), "births".to_string()];
        let edges = shapes_with(&[
            ("pop", "births", &[RefShape::Bare]),
            ("births", "pop", &[RefShape::Bare]),
        ]);
        let dims = vec![dim.clone()];
        let lookup = dim_lookup(&["pop", "births"], &dims);
        match classify_cycle(&cycle, &edges, &lookup) {
            CycleClass::PureSameElementA2A { dimensions } => {
                assert_eq!(dimensions, vec!["region".to_string()]);
            }
            other => panic!("expected PureSameElementA2A, got {other:?}"),
        }
    }

    #[test]
    fn wildcard_edge_makes_cycle_cross_element() {
        let dim = make_dim("region");
        let cycle = vec!["pop".to_string(), "share".to_string()];
        // share -> pop is Bare; pop -> share is {Bare, Wildcard}. The
        // Wildcard alone forces CrossElementOrMixed regardless of any
        // co-existing Bare on the same edge.
        let edges = shapes_with(&[
            ("pop", "share", &[RefShape::Bare, RefShape::Wildcard]),
            ("share", "pop", &[RefShape::Bare]),
        ]);
        let dims = vec![dim];
        let lookup = dim_lookup(&["pop", "share"], &dims);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    #[test]
    fn fixed_index_edge_makes_cycle_cross_element() {
        let dim = make_dim("region");
        let cycle = vec!["pop".to_string(), "mig".to_string()];
        // mig -> pop is Bare; pop -> mig is FixedIndex(["nyc"]).
        let edges = shapes_with(&[
            (
                "pop",
                "mig",
                &[RefShape::FixedIndex(vec!["nyc".to_string()])],
            ),
            ("mig", "pop", &[RefShape::Bare]),
        ]);
        let dims = vec![dim];
        let lookup = dim_lookup(&["pop", "mig"], &dims);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    #[test]
    fn dynamic_index_edge_makes_cycle_cross_element() {
        let dim = make_dim("region");
        let cycle = vec!["pop".to_string(), "shifted".to_string()];
        let edges = shapes_with(&[
            ("pop", "shifted", &[RefShape::DynamicIndex]),
            ("shifted", "pop", &[RefShape::Bare]),
        ]);
        let dims = vec![dim];
        let lookup = dim_lookup(&["pop", "shifted"], &dims);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    #[test]
    fn mixed_scalar_and_arrayed_with_bare_only_is_cross_element() {
        // A cycle that mixes a scalar node with an arrayed node, even
        // when every edge is Bare, is not a single A2A loop: the
        // arrayed-to-scalar edge is a reduction, the scalar-to-arrayed
        // edge is a broadcast, and the cycle requires element-level
        // enumeration to enumerate the truthful shape.
        let dim = make_dim("region");
        let cycle = vec!["pop".to_string(), "scalar_state".to_string()];
        let edges = shapes_with(&[
            ("pop", "scalar_state", &[RefShape::Bare]),
            ("scalar_state", "pop", &[RefShape::Bare]),
        ]);
        let dims = vec![dim];
        let lookup = dim_lookup(&["pop"], &dims);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    #[test]
    fn arrayed_with_different_dims_is_cross_element() {
        // Two arrayed variables over different dimensions: the cycle
        // can't be A2A because there's no single shared dimension list
        // to expand over.
        let region = make_dim("region");
        let category = make_dim("category");
        let cycle = vec!["a".to_string(), "b".to_string()];
        let edges = shapes_with(&[("a", "b", &[RefShape::Bare]), ("b", "a", &[RefShape::Bare])]);
        // a -> region; b -> category.
        let lookup = move |name: &str| -> Vec<Dimension> {
            match name {
                "a" => vec![region.clone()],
                "b" => vec![category.clone()],
                _ => Vec::new(),
            }
        };
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::CrossElementOrMixed
        );
    }

    #[test]
    fn missing_edge_in_shape_map_treated_as_bare() {
        // Defensive: if an edge is somehow absent from the shape map,
        // the classifier defaults to treating it as Bare (matches the
        // model_edge_shapes fallback for unable-to-reconstruct edges).
        // The cycle should still classify as PureScalar / PureA2A
        // depending on the variable dims.
        let cycle = vec!["a".to_string(), "b".to_string()];
        let edges = shapes_with(&[("a", "b", &[RefShape::Bare])]);
        // b -> a edge missing from the shape map.
        let lookup = dim_lookup(&[], &[]);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::PureScalar
        );
    }

    #[test]
    fn empty_cycle_is_pure_scalar() {
        let cycle: Vec<String> = vec![];
        let edges = shapes_with(&[]);
        let lookup = dim_lookup(&[], &[]);
        assert_eq!(
            classify_cycle(&cycle, &edges, &lookup),
            CycleClass::PureScalar
        );
    }
}

#[cfg(test)]
mod edge_shapes_tests {
    //! Tests for `model_edge_shapes`: per-edge `RefShape` classification
    //! used as input to tiered loop enumeration. Verifies that the
    //! salsa-tracked function produces a deterministic
    //! `BTreeSet<RefShape>` per `(from, to)` variable-level edge.
    use super::*;
    use crate::db::{SimlinDb, sync_from_datamodel};
    use crate::test_common::TestProject;

    fn edge_shapes(project: &TestProject) -> EdgeShapesResult {
        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;
        model_edge_shapes(&db, source_model, source_project).clone()
    }

    /// Helper: assert that the edge `(from, to)` has exactly the given
    /// shape set in the result.
    fn assert_shapes(result: &EdgeShapesResult, from: &str, to: &str, expected: &[RefShape]) {
        let key = (from.to_string(), to.to_string());
        let actual = result
            .edge_shapes
            .get(&key)
            .unwrap_or_else(|| panic!("missing edge {from} -> {to}"));
        let expected_set: BTreeSet<RefShape> = expected.iter().cloned().collect();
        assert_eq!(
            actual, &expected_set,
            "edge {from} -> {to}: expected {expected_set:?}, got {actual:?}"
        );
    }

    /// Pure-A2A model: `births[r] = population * 0.1` produces a single
    /// Bare reference. The structural flow->stock edge `births -> population`
    /// also classifies as Bare.
    #[test]
    fn pure_a2a_edges_are_all_bare() {
        let project = TestProject::new("pure_a2a")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "population * 0.1", None);

        let result = edge_shapes(&project);
        assert_shapes(&result, "population", "births", &[RefShape::Bare]);
        assert_shapes(&result, "births", "population", &[RefShape::Bare]);
    }

    /// Wildcard reducer in target produces `{Wildcard}` on the edge.
    #[test]
    fn wildcard_reducer_edge_is_wildcard() {
        let project = TestProject::new("wild")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_aux("population[Region]", "100")
            .scalar_aux("total", "SUM(population[*])");

        let result = edge_shapes(&project);
        assert_shapes(&result, "population", "total", &[RefShape::Wildcard]);
    }

    /// Mixed Bare + Wildcard target: `share[r] = pop / SUM(pop[*])` gives
    /// the edge `{Bare, Wildcard}`. The cycle classifier reads exactly
    /// this set to decide that any cycle through this edge cannot be
    /// pure-A2A (both shapes have different broadcast semantics).
    #[test]
    fn mixed_bare_and_wildcard_target() {
        let project = TestProject::new("mixed")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_aux("population[Region]", "100")
            .array_aux("share[Region]", "population / SUM(population[*])");

        let result = edge_shapes(&project);
        assert_shapes(
            &result,
            "population",
            "share",
            &[RefShape::Bare, RefShape::Wildcard],
        );
    }

    /// Fixed-index reference: `mig[NYC] = pop[NYC]`-style targets pin
    /// the source to a literal element. The shape set carries a
    /// `FixedIndex` entry with the resolved canonical element.
    #[test]
    fn fixed_index_target_records_resolved_element() {
        let project = TestProject::new("fixed")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_aux("population[Region]", "100")
            .scalar_aux("nyc_pop", "population[NYC]");

        let result = edge_shapes(&project);
        assert_shapes(
            &result,
            "population",
            "nyc_pop",
            &[RefShape::FixedIndex(vec!["nyc".to_string()])],
        );
    }

    /// Multiple shape kinds on one edge: `denom[r] = pop[NYC] + SUM(pop[*])`
    /// yields `{FixedIndex([nyc]), Wildcard}` (no bare ref to `pop`).
    #[test]
    fn fixed_index_plus_wildcard_no_bare() {
        let project = TestProject::new("fxw")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_aux("population[Region]", "100")
            .array_aux("denom[Region]", "population[NYC] + SUM(population[*])");

        let result = edge_shapes(&project);
        assert_shapes(
            &result,
            "population",
            "denom",
            &[
                RefShape::FixedIndex(vec!["nyc".to_string()]),
                RefShape::Wildcard,
            ],
        );
    }

    /// Pure-scalar model: every edge is `{Bare}`. No arrayed source ->
    /// every reference parses as `Expr2::Var(...)`.
    #[test]
    fn pure_scalar_edges_are_bare() {
        let project = TestProject::new("scalar")
            .stock("x", "10", &["inflow"], &[], None)
            .flow("inflow", "rate", None)
            .scalar_const("rate", 0.5);

        let result = edge_shapes(&project);
        assert_shapes(&result, "rate", "inflow", &[RefShape::Bare]);
        assert_shapes(&result, "inflow", "x", &[RefShape::Bare]);
    }

    /// Edge keys come from `model_causal_edges`. Verify every variable
    /// edge has a shape entry (no edge gets dropped) and no extra
    /// entries are produced.
    #[test]
    fn edge_keys_match_variable_edges() {
        let project = TestProject::new("coverage")
            .named_dimension("Region", &["NYC", "Boston"])
            .array_stock("population[Region]", "100", &["births"], &[], None)
            .array_flow("births[Region]", "population * 0.1", None)
            .scalar_aux("total", "SUM(population[*])");

        let datamodel = project.build_datamodel();
        let db = SimlinDb::default();
        let sync = sync_from_datamodel(&db, &datamodel);
        let source_model = sync.models["main"].source;
        let source_project = sync.project;

        let var_edges = model_causal_edges(&db, source_model, source_project);
        let shape_result = model_edge_shapes(&db, source_model, source_project);

        let mut expected_keys: BTreeSet<(String, String)> = BTreeSet::new();
        for (from, tos) in &var_edges.edges {
            for to in tos {
                expected_keys.insert((from.clone(), to.clone()));
            }
        }
        let actual_keys: BTreeSet<(String, String)> =
            shape_result.edge_shapes.keys().cloned().collect();
        assert_eq!(
            actual_keys, expected_keys,
            "model_edge_shapes keys must match model_causal_edges (from, to) pairs"
        );
    }
}
