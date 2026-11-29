// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What layout reads of a model: what depends on what, its stock-and-flow
//! chains, and -- for the tools that analyze rather than draw -- its feedback
//! loops.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use simlin_base::common::canonicalize;
use simlin_base::datamodel;
use simlin_engine::ltm_dominance::{DominantPeriod, FeedbackLoop, LoopPolarity, PartitionSurface};

use super::detect_ltm_loops::try_detect_ltm_loops;

/// A stock-flow chain: one or more stocks connected by flows.
#[derive(Clone, serde::Serialize)]
pub struct StockFlowChain {
    pub stocks: Vec<String>,
    pub flows: Vec<String>,
    pub all_vars: Vec<String>,
    pub importance: f64,
}

/// Pre-computed metadata for driving layout.
#[derive(Clone, serde::Serialize)]
pub struct ComputedMetadata {
    pub chains: Vec<StockFlowChain>,
    pub feedback_loops: Vec<FeedbackLoop>,
    pub dominant_periods: Vec<DominantPeriod>,
    pub dep_graph: BTreeMap<String, BTreeSet<String>>,
    pub reverse_dep_graph: BTreeMap<String, BTreeSet<String>>,
    pub constants: BTreeSet<String>,
    pub stock_to_inflows: HashMap<String, Vec<String>>,
    pub stock_to_outflows: HashMap<String, Vec<String>>,
    pub flow_to_stocks: HashMap<String, (Option<String>, Option<String>)>,
}

impl ComputedMetadata {
    pub fn new_empty() -> Self {
        Self {
            chains: Vec::new(),
            feedback_loops: Vec::new(),
            dominant_periods: Vec::new(),
            dep_graph: BTreeMap::new(),
            reverse_dep_graph: BTreeMap::new(),
            constants: BTreeSet::new(),
            stock_to_inflows: HashMap::new(),
            stock_to_outflows: HashMap::new(),
            flow_to_stocks: HashMap::new(),
        }
    }

    /// Check if a variable is a constant (no dependencies).
    pub fn is_constant(&self, ident: &str) -> bool {
        self.constants.contains(ident)
    }

    /// Get the stocks connected by a flow: (from_stock, to_stock).
    pub fn connected_stocks(&self, flow_ident: &str) -> (Option<&str>, Option<&str>) {
        self.flow_to_stocks
            .get(flow_ident)
            .map(|(from, to)| (from.as_deref(), to.as_deref()))
            .unwrap_or((None, None))
    }
}

/// Try to compile the project and return the compiled model for AST-based
/// dependency extraction. Returns `None` if compilation fails or the model
/// isn't found, in which case callers should fall back to string heuristics.
/// Resolve the canonical model name, handling the "main" alias for
/// unnamed models (empty name).
fn resolve_model_name<'a>(project: &'a datamodel::Project, model_name: &'a str) -> &'a str {
    project
        .get_model(model_name)
        .map(|m| m.name.as_str())
        .unwrap_or(model_name)
}

/// The salsa db the layout reads and the project synced into it: the
/// caller's, or a temporary one synced from `project` into `local_db`.
/// Everything the layout asks of the db is a shared query (dependencies,
/// parses, the LTM compile and simulation under the `On` overlay), so the
/// db is borrowed, never written: a caller holding a lock on it needs no
/// exclusive access for a layout.
fn ensure_db_state<'a>(
    project: &datamodel::Project,
    db_state: Option<(
        &'a simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
    local_db: &'a mut Option<simlin_engine::db::SimlinDb>,
) -> (
    &'a simlin_engine::db::SimlinDb,
    simlin_engine::db::SourceProject,
) {
    match db_state {
        Some((db, sp)) => (db, sp),
        None => {
            let db: &simlin_engine::db::SimlinDb =
                local_db.insert(simlin_engine::db::SimlinDb::default());
            let source_project = simlin_engine::db::sync_from_datamodel(db, project).project;
            (db, source_project)
        }
    }
}

/// Extract variable dependencies from an equation using word-boundary
/// matching on the equation text. This is a heuristic that avoids requiring
/// full model compilation; it can produce false positives for identifiers
/// that collide with builtin function names and doesn't handle subscripted
/// references. Used as a fallback when compilation fails or a variable has
/// a parse error and no AST is available.
fn extract_equation_deps(var: &datamodel::Variable, all_idents: &HashSet<String>) -> Vec<String> {
    let equation = match var.get_equation() {
        Some(eq) => eq,
        None => return Vec::new(),
    };

    let equation_texts: Vec<&str> = match equation {
        datamodel::Equation::Scalar(text) => vec![text.as_str()],
        datamodel::Equation::ApplyToAll(_, text) => vec![text.as_str()],
        datamodel::Equation::Arrayed(_, entries, _, _) => entries
            .iter()
            .map(|(_, text, _, _)| text.as_str())
            .collect(),
    };
    if equation_texts.is_empty() {
        return Vec::new();
    }

    let mut deps = Vec::new();
    let lowered_texts: Vec<String> = equation_texts
        .iter()
        .map(|text| text.to_lowercase())
        .collect();
    let var_ident = canonicalize(var.get_ident());

    for ident in all_idents {
        if ident == var_ident.as_ref() {
            continue;
        }
        if lowered_texts
            .iter()
            .any(|equation_lower| contains_ident(equation_lower, ident))
        {
            deps.push(ident.clone());
        }
    }

    deps
}

/// Check if an identifier appears as a word boundary match in equation text.
fn contains_ident(equation_lower: &str, ident: &str) -> bool {
    let ident_lower = ident.to_lowercase();
    let mut search_from = 0;
    while let Some(pos) = equation_lower[search_from..].find(&ident_lower) {
        let abs_pos = search_from + pos;
        let end_pos = abs_pos + ident_lower.len();

        let before_ok = abs_pos == 0
            || !equation_lower.as_bytes()[abs_pos - 1].is_ascii_alphanumeric()
                && equation_lower.as_bytes()[abs_pos - 1] != b'_';
        let after_ok = end_pos >= equation_lower.len()
            || !equation_lower.as_bytes()[end_pos].is_ascii_alphanumeric()
                && equation_lower.as_bytes()[end_pos] != b'_';

        if before_ok && after_ok {
            return true;
        }
        search_from = abs_pos + 1;
    }
    false
}

fn rendered_dependency_ident(
    dep: &str,
    dependent: &str,
    all_idents: &HashSet<String>,
) -> Option<String> {
    let mut mapped = None;

    if let Some(root_ident) = dep.strip_prefix('·').or_else(|| dep.strip_prefix('.'))
        && all_idents.contains(root_ident)
    {
        mapped = Some(root_ident.to_string());
    }

    if mapped.is_none() && all_idents.contains(dep) {
        mapped = Some(dep.to_string());
    }

    if mapped.is_none()
        && let Some(prefix) = dep.split('·').next()
        && !prefix.is_empty()
        && prefix != dep
        && all_idents.contains(prefix)
    {
        mapped = Some(prefix.to_string());
    }

    mapped.filter(|ident| ident != dependent)
}

/// The names a variable's diagram links come from: the head of every read (a
/// module read is drawn to the module box), with each read of a helper the
/// parse synthesized -- a builtin module instance such as `SMTH1`'s, a hoisted
/// call argument, a captured `PREVIOUS`/`INIT` argument -- replaced by what
/// that helper reads, plus every lookup table the variable or its helpers call.
/// A modeler writes `SMTH1(input, delay)` or `LOOKUP(table, x)` and expects an
/// arrow from each name they typed; the synthesized helpers are invisible, and
/// a table is a layout reference (not a data-flow read), so neither shows up
/// among the plain heads (#650). Sorted and deduplicated.
fn drawn_reads(var_deps: &simlin_engine::db::VariableDeps) -> Vec<String> {
    let helpers: HashMap<&str, _> = var_deps
        .implicit_vars
        .iter()
        .map(|helper| (helper.name.as_str(), helper))
        .collect();
    let mut reads: BTreeSet<String> = var_deps
        .referenced_tables
        .iter()
        .map(|table| table.as_str().to_string())
        .collect();
    let mut expanded: HashSet<&str> = HashSet::new();
    let mut pending = vec![&var_deps.deps];
    while let Some(deps) = pending.pop() {
        for head in deps.heads() {
            let name = head.as_str();
            match helpers.get(name) {
                Some(helper) => {
                    // A helper can be read by several siblings (an instance
                    // reads the argument hoisted for it); expand it once.
                    if expanded.insert(name) {
                        pending.push(&helper.deps);
                        reads.extend(
                            helper
                                .referenced_tables
                                .iter()
                                .map(|table| table.as_str().to_string()),
                        );
                    }
                }
                None => {
                    reads.insert(name.to_string());
                }
            }
        }
    }
    reads.into_iter().collect()
}

/// Build feedback loops from the persisted model loop_metadata (UIDs only,
/// no LTM simulation). Used as a fallback when LTM detection fails.
fn build_feedback_loops_from_metadata(
    model: &datamodel::Model,
    uid_to_ident: &HashMap<i32, String>,
) -> Vec<FeedbackLoop> {
    let mut feedback_loops = Vec::new();
    for (idx, loop_md) in model.loop_metadata.iter().enumerate() {
        if loop_md.deleted {
            continue;
        }
        let mut variables: Vec<String> = loop_md
            .uids
            .iter()
            .filter_map(|uid| uid_to_ident.get(uid).cloned())
            .collect();
        if variables.len() < 2 {
            continue;
        }
        if variables.first() != variables.last()
            && let Some(first) = variables.first().cloned()
        {
            variables.push(first);
        }

        feedback_loops.push(FeedbackLoop {
            name: if loop_md.name.is_empty() {
                format!("loop_{}", idx + 1)
            } else {
                loop_md.name.clone()
            },
            polarity: LoopPolarity::Undetermined,
            variables,
            importance_series: Vec::new(),
            dominant_period: None,
            // Persisted loop metadata carries no partition information;
            // the None loops share one dominance group (GH #998).
            partition: None,
        });
    }
    feedback_loops
}

/// Compute metadata for a model from its variable definitions and dependency structure.
///
/// Uses the salsa incremental compilation path for dependency extraction and
/// LTM loop detection. When `db_state` is `None`, creates a temporary salsa
/// db internally.
pub fn compute_metadata(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Option<ComputedMetadata> {
    compute_metadata_parts(project, model_name, db_state, true)
}

/// `compute_metadata` without the feedback loops and dominant periods: the
/// dependencies a diagram draws, the stock-flow chains and the stock lists.
/// Loop detection simulates the model, which a reader of the dependency
/// structure alone (the edit audit, the edit scenarios) does not need.
pub fn compute_dependency_metadata(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Option<ComputedMetadata> {
    compute_metadata_parts(project, model_name, db_state, false)
}

fn compute_metadata_parts(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
    with_loops: bool,
) -> Option<ComputedMetadata> {
    let model = project.get_model(model_name)?;
    let mut dep_graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut reverse_dep_graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut constants: BTreeSet<String> = BTreeSet::new();
    let mut stock_to_inflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_to_outflows: HashMap<String, Vec<String>> = HashMap::new();
    let mut flow_to_stocks: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut all_flows: BTreeSet<String> = BTreeSet::new();
    let mut uid_to_ident: HashMap<i32, String> = HashMap::new();

    // Collect stock inflows/outflows and known flow identities.
    for var in &model.variables {
        match var {
            datamodel::Variable::Stock(stock) => {
                let stock_ident = canonicalize(&stock.ident).into_owned();
                if let Some(uid) = stock.uid {
                    uid_to_ident.insert(uid, stock_ident.clone());
                }

                // The sets the model integrates: a repeated entry is one flow
                // with one pipe (`datamodel::distinct_stock_flows`).
                let inflows: Vec<String> = datamodel::distinct_stock_flows(&stock.inflows)
                    .flows
                    .iter()
                    .map(|f| canonicalize(f).into_owned())
                    .collect();
                let outflows: Vec<String> = datamodel::distinct_stock_flows(&stock.outflows)
                    .flows
                    .iter()
                    .map(|f| canonicalize(f).into_owned())
                    .collect();

                for f in &inflows {
                    let entry = flow_to_stocks.entry(f.clone()).or_insert((None, None));
                    entry.1 = Some(stock_ident.clone());
                    all_flows.insert(f.clone());
                }
                for f in &outflows {
                    let entry = flow_to_stocks.entry(f.clone()).or_insert((None, None));
                    entry.0 = Some(stock_ident.clone());
                    all_flows.insert(f.clone());
                }

                stock_to_inflows.insert(stock_ident.clone(), inflows);
                stock_to_outflows.insert(stock_ident, outflows);
            }
            datamodel::Variable::Flow(flow) => {
                let flow_ident = canonicalize(&flow.ident).into_owned();
                all_flows.insert(flow_ident.clone());
                flow_to_stocks
                    .entry(flow_ident.clone())
                    .or_insert((None, None));
                if let Some(uid) = flow.uid {
                    uid_to_ident.insert(uid, flow_ident);
                }
            }
            datamodel::Variable::Aux(aux) => {
                if let Some(uid) = aux.uid {
                    uid_to_ident.insert(uid, canonicalize(&aux.ident).into_owned());
                }
            }
            datamodel::Variable::Module(module) => {
                if let Some(uid) = module.uid {
                    uid_to_ident.insert(uid, canonicalize(&module.ident).into_owned());
                }
            }
        }
    }

    // Use a salsa db for dependency extraction and LTM detection, creating
    // a temporary one if the caller didn't provide one.
    let mut local_db: Option<simlin_engine::db::SimlinDb> = None;
    let (db, source_project) = ensure_db_state(project, db_state, &mut local_db);

    let actual_model_name = resolve_model_name(project, model_name);
    let canonical_model_name = canonicalize(actual_model_name);
    let source_model = source_project
        .models(db)
        .get(canonical_model_name.as_ref())
        .copied();

    let all_idents: HashSet<String> = model
        .variables
        .iter()
        .map(|v| canonicalize(v.get_ident()).into_owned())
        .collect();

    for var in &model.variables {
        let var_ident = canonicalize(var.get_ident()).into_owned();
        dep_graph.entry(var_ident.clone()).or_default();

        // Modules derive dependencies from their reference bindings
        // rather than from equation parsing.
        if let datamodel::Variable::Module(module) = var {
            for reference in &module.references {
                let src_ident = canonicalize(&reference.src).into_owned();
                if let Some(src_ident) =
                    rendered_dependency_ident(&src_ident, &var_ident, &all_idents)
                {
                    dep_graph
                        .entry(var_ident.clone())
                        .or_default()
                        .insert(src_ident.clone());
                    reverse_dep_graph
                        .entry(src_ident)
                        .or_default()
                        .insert(var_ident.clone());
                }
            }
            continue;
        }

        // Use salsa dependency extraction when the source model and
        // variable are available. Only fall back to string heuristics
        // when the variable is not in the source model, or when the
        // equation failed to parse (no AST). If parsing succeeded but
        // deps are empty, the variable is a genuine constant.
        let deps: Vec<String> = source_model
            .and_then(|sm| {
                let sv = sm.variables(db).get(&var_ident)?.to_owned();
                // The input-agnostic dependency set: a diagram has no module
                // instance in hand, and the memo is the one the compiler's
                // own dependency graph reads for an uninstantiated model.
                let empty_inputs = simlin_engine::db::ModuleInputSet::empty(db);
                let var_deps = simlin_engine::db::variable_direct_dependencies(
                    db,
                    sv,
                    source_project,
                    empty_inputs,
                );
                let combined = drawn_reads(var_deps);
                if combined.is_empty() {
                    // Check whether the equation actually parsed. If the AST
                    // is None, the equation has syntax errors and we fall back
                    // to string heuristics for approximate layout deps.
                    let parsed = simlin_engine::db::parse_source_variable(db, sv, source_project);
                    if parsed.variable.ast().is_none() {
                        return Some(extract_equation_deps(var, &all_idents));
                    }
                }
                Some(combined)
            })
            .unwrap_or_else(|| extract_equation_deps(var, &all_idents));

        // Filter to only include deps that are actual rendered model
        // variables. AST extraction can yield module-internal identifiers
        // (e.g. "m·out") that don't correspond to any rendered element.
        // For dotted identifiers like "module·output", map back to the
        // module name when that prefix is in all_idents -- the module
        // is the rendered element, not the qualified output port.
        // Also exclude self-references: the string heuristic skips them,
        // but AST extraction doesn't (stocks reference themselves through
        // init expressions, SMOOTH/DELAY patterns, etc.).
        let deps: Vec<String> = deps
            .into_iter()
            .filter_map(|d| rendered_dependency_ident(&d, &var_ident, &all_idents))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        if deps.is_empty() && !matches!(var, datamodel::Variable::Stock(_)) {
            constants.insert(var_ident.clone());
        }

        for dep in &deps {
            dep_graph
                .entry(var_ident.clone())
                .or_default()
                .insert(dep.clone());
            reverse_dep_graph
                .entry(dep.clone())
                .or_default()
                .insert(var_ident.clone());
        }

        // Add structural stock-flow dependencies. In this metadata shape,
        // dep_graph stores var -> dependencies, so stocks depend on their
        // inflow/outflow variables.
        if let datamodel::Variable::Stock(stock) = var {
            for inflow in &stock.inflows {
                let flow_ident = canonicalize(inflow).into_owned();
                dep_graph
                    .entry(var_ident.clone())
                    .or_default()
                    .insert(flow_ident.clone());
                reverse_dep_graph
                    .entry(flow_ident)
                    .or_default()
                    .insert(var_ident.clone());
            }
            for outflow in &stock.outflows {
                let flow_ident = canonicalize(outflow).into_owned();
                dep_graph
                    .entry(var_ident.clone())
                    .or_default()
                    .insert(flow_ident.clone());
                reverse_dep_graph
                    .entry(flow_ident)
                    .or_default()
                    .insert(var_ident.clone());
            }
        }
    }

    // Detect stock-flow chains
    let chains = detect_chains(
        &stock_to_inflows,
        &stock_to_outflows,
        &flow_to_stocks,
        &all_flows,
    );

    if !with_loops {
        return Some(ComputedMetadata {
            chains,
            feedback_loops: Vec::new(),
            dominant_periods: Vec::new(),
            dep_graph,
            reverse_dep_graph,
            constants,
            stock_to_inflows,
            stock_to_outflows,
            flow_to_stocks,
        });
    }

    // Try LTM-based loop detection. Falls back to persisted loop_metadata
    // if LTM detection or simulation fails. The branch decides the
    // partition surface: detected loops carry partition metadata (a None
    // partition is a module-internal loop), the persisted-metadata fallback
    // carries none at all.
    // Persisted loop metadata carries no importance series, so it has no
    // rows and no times for them.
    let (mut feedback_loops, times, partition_surface) =
        match try_detect_ltm_loops(db, source_project, actual_model_name) {
            Some((loops, times)) => (loops, times, PartitionSurface::PartitionBearing),
            None => (
                build_feedback_loops_from_metadata(model, &uid_to_ident),
                Vec::new(),
                PartitionSurface::NoMetadata,
            ),
        };
    feedback_loops.sort_by(|a, b| {
        b.average_importance()
            .partial_cmp(&a.average_importance())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let dominant_periods = simlin_engine::ltm_dominance::calculate_dominant_periods(
        &feedback_loops,
        &times,
        partition_surface,
    );

    Some(ComputedMetadata {
        chains,
        feedback_loops,
        dominant_periods,
        dep_graph,
        reverse_dep_graph,
        constants,
        stock_to_inflows,
        stock_to_outflows,
        flow_to_stocks,
    })
}

/// Detect stock-flow chains using union-find over stock/flow connections.
fn detect_chains(
    stock_to_inflows: &HashMap<String, Vec<String>>,
    stock_to_outflows: &HashMap<String, Vec<String>>,
    flow_to_stocks: &HashMap<String, (Option<String>, Option<String>)>,
    all_flows: &BTreeSet<String>,
) -> Vec<StockFlowChain> {
    // Collect all stocks
    let all_stocks: BTreeSet<String> = stock_to_inflows
        .keys()
        .chain(stock_to_outflows.keys())
        .cloned()
        .collect();

    if all_stocks.is_empty() {
        let mut chains = Vec::new();
        for flow_ident in all_flows {
            chains.push(StockFlowChain {
                stocks: Vec::new(),
                flows: vec![flow_ident.clone()],
                all_vars: vec![flow_ident.clone()],
                importance: 5.0,
            });
        }
        return chains;
    }

    // Build connected components via BFS
    let mut visited: HashSet<String> = HashSet::new();
    let mut flows_in_chains: HashSet<String> = HashSet::new();
    let mut chains = Vec::new();

    for start_stock in &all_stocks {
        if visited.contains(start_stock) {
            continue;
        }

        let mut chain_stocks = Vec::new();
        let mut chain_flows = Vec::new();
        let mut seen_flows: HashSet<String> = HashSet::new();
        let mut queue = VecDeque::from([start_stock.clone()]);

        while let Some(stock) = queue.pop_front() {
            if !visited.insert(stock.clone()) {
                continue;
            }
            chain_stocks.push(stock.clone());

            // A stock claims a flow for its chain only when the metadata names
            // it as that flow's sink (for an inflow) or source (for an
            // outflow). A flow has one element and one attachment per side, so
            // when two stocks list the same flow on one side (degenerate input)
            // only the stock `flow_to_stocks` chose lays it out; claiming it in
            // both chains would emit a second, detached copy.
            if let Some(inflows) = stock_to_inflows.get(&stock) {
                for flow in inflows {
                    let Some((from_stock, to_stock)) = flow_to_stocks.get(flow) else {
                        continue;
                    };
                    if to_stock.as_deref() != Some(stock.as_str()) {
                        continue;
                    }
                    if seen_flows.insert(flow.clone()) {
                        chain_flows.push(flow.clone());
                        flows_in_chains.insert(flow.clone());
                    }
                    if let Some(from_stock) = from_stock
                        && !visited.contains(from_stock)
                    {
                        queue.push_back(from_stock.clone());
                    }
                }
            }
            if let Some(outflows) = stock_to_outflows.get(&stock) {
                for flow in outflows {
                    let Some((from_stock, to_stock)) = flow_to_stocks.get(flow) else {
                        continue;
                    };
                    if from_stock.as_deref() != Some(stock.as_str()) {
                        continue;
                    }
                    if seen_flows.insert(flow.clone()) {
                        chain_flows.push(flow.clone());
                        flows_in_chains.insert(flow.clone());
                    }
                    if let Some(to_stock) = to_stock
                        && !visited.contains(to_stock)
                    {
                        queue.push_back(to_stock.clone());
                    }
                }
            }
        }

        let mut all_vars: Vec<String> = chain_stocks
            .iter()
            .chain(chain_flows.iter())
            .cloned()
            .collect();
        all_vars.sort();

        chains.push(StockFlowChain {
            stocks: chain_stocks.clone(),
            flows: chain_flows.clone(),
            all_vars,
            importance: (chain_stocks.len() * 10 + chain_flows.len() * 5) as f64,
        });
    }

    // Append isolated flows that are not connected to any stock chain.
    for flow_ident in all_flows {
        if flows_in_chains.contains(flow_ident) {
            continue;
        }
        chains.push(StockFlowChain {
            stocks: Vec::new(),
            flows: vec![flow_ident.clone()],
            all_vars: vec![flow_ident.clone()],
            importance: 5.0,
        });
    }

    chains.sort_by(|a, b| {
        b.importance
            .partial_cmp(&a.importance)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    chains
}

/// Compute and return layout metadata (dependency graph, chains, feedback loops,
/// dominant periods) for a model without generating a diagram layout, for
/// analysis tools that want those alone.
pub fn compute_layout_metadata(
    project: &datamodel::Project,
    model_name: &str,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Option<ComputedMetadata> {
    compute_metadata(project, model_name, db_state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_constant() {
        let mut meta = ComputedMetadata::new_empty();
        meta.constants.insert("gravity".to_string());
        meta.constants.insert("pi".to_string());

        assert!(meta.is_constant("gravity"));
        assert!(meta.is_constant("pi"));
        assert!(!meta.is_constant("population"));
    }

    #[test]
    fn test_connected_stocks() {
        let mut meta = ComputedMetadata::new_empty();
        meta.flow_to_stocks.insert(
            "birth_flow".to_string(),
            (None, Some("population".to_string())),
        );
        meta.flow_to_stocks.insert(
            "transfer".to_string(),
            (Some("source".to_string()), Some("sink".to_string())),
        );

        let (from, to) = meta.connected_stocks("birth_flow");
        assert_eq!(from, None);
        assert_eq!(to, Some("population"));

        let (from, to) = meta.connected_stocks("transfer");
        assert_eq!(from, Some("source"));
        assert_eq!(to, Some("sink"));

        let (from, to) = meta.connected_stocks("nonexistent");
        assert_eq!(from, None);
        assert_eq!(to, None);
    }
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod metadata_tests;
