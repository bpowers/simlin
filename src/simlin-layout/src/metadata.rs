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
/// Its loops are detected by simulating it with their scores, in a database
/// made for that.
pub fn compute_metadata(
    project: &datamodel::Project,
    model_name: &str,
) -> Option<ComputedMetadata> {
    compute_metadata_parts(project, model_name, true)
}

/// `compute_metadata` without the feedback loops and dominant periods: the
/// dependencies a diagram draws, the stock-flow chains and the stock lists.
/// Loop detection simulates the model, which a reader of the dependency
/// structure alone (the edit audit, the edit scenarios) does not need.
pub fn compute_dependency_metadata(
    project: &datamodel::Project,
    model_name: &str,
) -> Option<ComputedMetadata> {
    compute_metadata_parts(project, model_name, false)
}

fn compute_metadata_parts(
    project: &datamodel::Project,
    model_name: &str,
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

    let reads = simlin_engine::simulation::reads(project, model_name)?;

    for var in &model.variables {
        let var_ident = canonicalize(var.get_ident()).into_owned();
        dep_graph.entry(var_ident.clone()).or_default();

        // A diagram draws an arrow from each name an equation has, whatever
        // that is there: a table that something is looked up in, what is given
        // to a `SMTH1`, and for what a module has inside the module's box. A
        // variable that reads itself has none.
        let deps: BTreeSet<String> = reads
            .get(&var_ident)
            .into_iter()
            .flat_map(|of| &of.reads)
            .map(|read| read.name.clone())
            .filter(|name| *name != var_ident)
            .collect();

        // A module's inputs are its wiring, and no equation.
        if matches!(var, datamodel::Variable::Module(_)) {
            for dep in deps {
                dep_graph
                    .entry(var_ident.clone())
                    .or_default()
                    .insert(dep.clone());
                reverse_dep_graph
                    .entry(dep)
                    .or_default()
                    .insert(var_ident.clone());
            }
            continue;
        }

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
        match try_detect_ltm_loops(project, &model.name) {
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
) -> Option<ComputedMetadata> {
    compute_metadata(project, model_name)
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
