// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Stock and flow linking methods for MDL to datamodel conversion.

use std::collections::HashMap;

use simlin_base::builtins::ArgKind;
use simlin_base::common::{CanonicalDimensionName, CanonicalElementName};
use simlin_base::datamodel::{Equation, GraphicalFunction};
use simlin_base::dimensions::{Dimension, Pairing};

use super::ConversionContext;
use super::control::Control;
use super::dimensions::DefinedElements;
use super::helpers::{canonical_name, equation_is_stock, extract_first_units, get_lhs};
use super::types::{SyntheticFlow, VariableType};
use crate::mdl::ast::{
    BinaryOp, CallKind, Equation as MdlEquation, Expr, FullEquation, Subscript, UnaryOp,
};
use crate::mdl::builtins::eq_lower_space;
use crate::mdl::implied_subscripts::{Implied, LhsSubscript, implied_subscripts};

/// What a stock's equation is over, as its rate's flows are held to it.
struct StockShape<'a> {
    /// The equation's own left-hand subscripts, canonicalized.
    subscripts: Vec<String>,
    /// The dimensions of the stock, by all of its equations.
    dims: &'a [String],
}

impl<'input> ConversionContext<'input> {
    /// Pass 3: Mark variable types based on equation content.
    pub(super) fn mark_variable_types(&mut self) {
        self.read_controls();

        // Extract time_units using xmutil's priority chain:
        // TIME STEP > FINAL TIME > INITIAL TIME > "Months"
        let time_units = self
            .symbols
            .get(Control::TimeStep.key())
            .and_then(|info| extract_first_units(&info.equations))
            .or_else(|| {
                self.symbols
                    .get(Control::FinalTime.key())
                    .and_then(|info| extract_first_units(&info.equations))
            })
            .or_else(|| {
                self.symbols
                    .get(Control::InitialTime.key())
                    .and_then(|info| extract_first_units(&info.equations))
            })
            .unwrap_or_else(|| "Months".to_string());
        self.sim_specs.time_units = Some(time_units);

        // The control variables are the sim specs, not variables. A macro has none:
        // one of its parameters may be named like one, and is what the call gives.
        for control in Control::ALL.iter().filter(|_| !self.is_macro_body) {
            if let Some(info) = self.symbols.get_mut(control.key()) {
                info.unwanted = true;
            }
        }

        // Mark stocks (have top-level INTEG calls)
        let stock_names: Vec<String> = self
            .symbols
            .iter()
            .filter(|(_, info)| {
                info.equations
                    .iter()
                    .any(|eq| equation_is_stock(&eq.equation))
            })
            .map(|(name, _)| name.clone())
            .collect();

        for name in stock_names {
            if let Some(info) = self.symbols.get_mut(&name) {
                info.var_type = VariableType::Stock;
            }
        }
    }

    /// Pass 4: Scan for `TABXL` calls and flag the lookups they name as
    /// extrapolating. `LOOKUP EXTRAPOLATE` is a call's own reading and flags none.
    pub(super) fn scan_for_extrapolate_lookups(&mut self) {
        // Collect all expressions first to avoid borrow conflict
        let equations: Vec<_> = self
            .symbols
            .values()
            .flat_map(|info| info.equations.iter())
            .filter_map(|eq| {
                if let MdlEquation::Regular(_, expr) = &eq.equation {
                    Some(expr.clone())
                } else {
                    None
                }
            })
            .collect();

        for expr in &equations {
            self.scan_expr_for_extrapolate(expr);
        }
    }

    fn scan_expr_for_extrapolate(&mut self, expr: &Expr<'_>) {
        match expr {
            Expr::App(name, _, args, CallKind::Builtin, _, _) => {
                // Only TABXL marks the lookup table as extrapolating.
                // LOOKUP EXTRAPOLATE performs extrapolation at call time without
                // permanently marking the table (matching xmutil behavior).
                if eq_lower_space(name, "tabxl") && !args.is_empty() {
                    // First arg must be a simple variable reference to a lookup
                    if let Expr::Var(lookup_name, _, _) = &args[0] {
                        self.extrapolate_lookups.insert(canonical_name(lookup_name));
                    }
                    // If first arg is not a simple var (e.g., expression), ignore
                }
                // Recurse into args
                for arg in args {
                    self.scan_expr_for_extrapolate(arg);
                }
            }
            Expr::Op2(_, left, right, _) => {
                self.scan_expr_for_extrapolate(left);
                self.scan_expr_for_extrapolate(right);
            }
            Expr::Op1(_, inner, _) | Expr::Paren(inner, _) => {
                self.scan_expr_for_extrapolate(inner);
            }
            _ => {}
        }
    }

    /// Pass 5: Link stocks and flows by analyzing INTEG rate expressions.
    ///
    /// For each stock:
    /// 1. Collect flow lists from ALL equations (not just the first)
    /// 2. If all flow lists match, use those flows
    /// 3. If any flow list differs or is invalid, synthesize a net flow
    ///
    /// This matches xmutil's MarkStockFlows algorithm (Variable.cpp:210-276).
    pub(super) fn link_stocks_and_flows(&mut self) {
        // Collect stock names first to avoid borrowing issues
        let stock_names: Vec<String> = self
            .symbols
            .iter()
            .filter(|(_, info)| info.var_type == VariableType::Stock)
            .map(|(name, _)| name.clone())
            .collect();

        // A flow list extracted from a single equation
        struct FlowList {
            inflows: Vec<String>,
            outflows: Vec<String>,
            valid: bool,
        }

        impl FlowList {
            fn matches(&self, other: &FlowList) -> bool {
                if !self.valid || !other.valid {
                    return false;
                }
                if self.inflows.len() != other.inflows.len()
                    || self.outflows.len() != other.outflows.len()
                {
                    return false;
                }
                // Check same flows (order doesn't matter per xmutil)
                for inf in &self.inflows {
                    if !other.inflows.contains(inf) {
                        return false;
                    }
                }
                for outf in &self.outflows {
                    if !other.outflows.contains(outf) {
                        return false;
                    }
                }
                true
            }
        }

        // Information about each stock's flows and any synthetic flows to create
        struct StockFlowInfo {
            stock_name: String,
            inflows: Vec<String>,
            outflows: Vec<String>,
            synthetic_flow: Option<(String, Equation)>, // (name, equation)
        }

        let mut flow_info: Vec<StockFlowInfo> = Vec::new();

        for stock_name in &stock_names {
            let info = match self.symbols.get(stock_name) {
                Some(info) => info,
                None => continue,
            };

            // Collect flow lists from ALL valid stock equations (skip EmptyRhs/AFO)
            let stock_equations: Vec<&FullEquation<'_>> = info
                .equations
                .iter()
                .filter(|eq| !self.is_empty_rhs(&eq.equation))
                .filter(|eq| !self.is_afo_expr_in_eq(&eq.equation))
                .filter(|eq| equation_is_stock(&eq.equation))
                .collect();

            if stock_equations.is_empty() {
                continue;
            }

            // Extract flow lists from each equation
            let stock_dims = self.dimensions_of(&info.equations).unwrap_or_default();
            let flow_lists: Vec<FlowList> = stock_equations
                .iter()
                .map(|eq| {
                    if let Some((inflows, outflows)) =
                        self.extract_flows_from_equation(&eq.equation, &stock_dims)
                    {
                        FlowList {
                            inflows,
                            outflows,
                            valid: true,
                        }
                    } else {
                        // Flow decomposition failed
                        FlowList {
                            inflows: vec![],
                            outflows: vec![],
                            valid: false,
                        }
                    }
                })
                .collect();

            // Check if all flow lists match the first one
            let all_match = flow_lists
                .iter()
                .skip(1)
                .all(|fl| flow_lists[0].matches(fl));

            if all_match && flow_lists[0].valid {
                // All equations decompose to the same flows - use them
                flow_info.push(StockFlowInfo {
                    stock_name: stock_name.clone(),
                    inflows: flow_lists[0].inflows.clone(),
                    outflows: flow_lists[0].outflows.clone(),
                    synthetic_flow: None,
                });
            } else {
                // Flow lists don't match or are invalid - synthesize a net flow
                // Build the synthetic flow equation from stock equations
                if let Some(equation) = self.build_synthetic_flow_equation(&stock_equations) {
                    let flow_name = self.generate_net_flow_name(stock_name);
                    flow_info.push(StockFlowInfo {
                        stock_name: stock_name.clone(),
                        inflows: vec![flow_name.clone()],
                        outflows: vec![],
                        synthetic_flow: Some((flow_name, equation)),
                    });
                }
            }
        }

        // Check for unique flow usage across stocks.
        // A flow can only be inflow to one stock and outflow from one stock.
        // If a flow is used by multiple stocks, both stocks get synthetic flows.
        let mut flow_inflow_stock: HashMap<String, String> = HashMap::new(); // flow -> stock
        let mut flow_outflow_stock: HashMap<String, String> = HashMap::new(); // flow -> stock
        let mut stocks_needing_synthetic: std::collections::HashSet<String> =
            std::collections::HashSet::new();

        // First pass: find conflicts
        for info in &flow_info {
            if info.synthetic_flow.is_some() {
                // Already using synthetic flow
                continue;
            }
            for inflow in &info.inflows {
                if let Some(existing_stock) = flow_inflow_stock.get(inflow) {
                    // Conflict: same flow used as inflow by multiple stocks
                    stocks_needing_synthetic.insert(existing_stock.clone());
                    stocks_needing_synthetic.insert(info.stock_name.clone());
                } else {
                    flow_inflow_stock.insert(inflow.clone(), info.stock_name.clone());
                }
            }
            for outflow in &info.outflows {
                if let Some(existing_stock) = flow_outflow_stock.get(outflow) {
                    // Conflict: same flow used as outflow from multiple stocks
                    stocks_needing_synthetic.insert(existing_stock.clone());
                    stocks_needing_synthetic.insert(info.stock_name.clone());
                } else {
                    flow_outflow_stock.insert(outflow.clone(), info.stock_name.clone());
                }
            }
        }

        // Second pass: apply flow information, converting to synthetic where needed
        for mut info in flow_info {
            if stocks_needing_synthetic.contains(&info.stock_name) && info.synthetic_flow.is_none()
            {
                // This stock had a conflict - create synthetic flow
                // Get rate expression from first stock equation
                if let Some(sym) = self.symbols.get(&info.stock_name) {
                    let stock_equations: Vec<&FullEquation<'_>> = sym
                        .equations
                        .iter()
                        .filter(|eq| equation_is_stock(&eq.equation))
                        .collect();
                    if let Some(equation) = self.build_synthetic_flow_equation(&stock_equations) {
                        let flow_name = self.generate_net_flow_name(&info.stock_name);
                        info.synthetic_flow = Some((flow_name.clone(), equation));
                        info.inflows = vec![flow_name];
                        info.outflows = vec![];
                    }
                }
            }

            // Mark existing inflows as flows (skip the synthetic flow itself)
            for inflow in &info.inflows {
                let is_synthetic = info
                    .synthetic_flow
                    .as_ref()
                    .is_some_and(|(n, _)| n == inflow);
                if !is_synthetic && let Some(sym) = self.symbols.get_mut(inflow) {
                    sym.var_type = VariableType::Flow;
                }
            }
            // Mark existing outflows as flows
            for outflow in &info.outflows {
                if let Some(sym) = self.symbols.get_mut(outflow) {
                    sym.var_type = VariableType::Flow;
                }
            }

            // Record synthetic flow if needed
            if let Some((flow_name, equation)) = info.synthetic_flow {
                self.synthetic_flows.push(SyntheticFlow {
                    name: flow_name,
                    equation,
                });
            }

            // Update stock info
            if let Some(sym) = self.symbols.get_mut(&info.stock_name) {
                sym.inflows = info.inflows;
                sym.outflows = info.outflows;
            }
        }
    }

    /// Whether a rate that writes `flow` with the subscripts `written` reads
    /// it as the stock's own flow, the one a stock lists by name alone: over
    /// the stock's dimensions, with the equation's left-hand side's subscripts
    /// or the ones the writer writes for the name there ([`implied_subscripts`]).
    ///
    /// A flow over a dimension the stock's is only a part of, or over another
    /// of the same elements, is not: the engine holds a stock and its flows to
    /// the same dimensions, though Vensim, which matches elements by name,
    /// runs both (`flow_dimension_tests`).
    fn is_the_stocks_flow(&self, flow: &str, written: &[String], stock: &StockShape<'_>) -> bool {
        let dims = self.dimensions_context();
        let known = |names: &[String]| -> Option<Vec<Dimension>> {
            names
                .iter()
                .map(|name| dims.get(&CanonicalDimensionName::from_raw(name)).cloned())
                .collect()
        };
        let equations = self.symbols.get(flow).map(|info| &info.equations);
        let flow_dims = equations.and_then(|equations| self.dimensions_of(equations));
        let (Some(source), Some(over)) = (flow_dims.and_then(|d| known(&d)), known(stock.dims))
        else {
            // Dimensions nothing settles: the names alone decide.
            return written == stock.subscripts;
        };
        let lhs: Vec<LhsSubscript> = stock
            .subscripts
            .iter()
            .map(|name| {
                let range = CanonicalDimensionName::from_raw(name);
                match dims.get(&range) {
                    Some(_) => LhsSubscript::Range(range),
                    None => LhsSubscript::Element(CanonicalElementName::from_raw(name)),
                }
            })
            .collect();
        let element = CanonicalElementName::from_raw;
        // What the engine takes for a stock's flow is one whose every axis pairs
        // with one of the stock's.
        if dims.pair(&source, &over, Pairing::Flow).contains(&None) {
            return false;
        }
        // A dimension's name reads the element the flow's name alone does,
        // whichever way a mapping between the two runs; an element's need not.
        let of_dimensions = lhs.iter().all(|s| matches!(s, LhsSubscript::Range(_)));
        if of_dimensions && written == stock.subscripts {
            return true;
        }
        let implied = implied_subscripts(&source, &over, &lhs, ArgKind::Scalar, dims);
        let Some(implied) = implied else {
            return false;
        };
        implied.len() == written.len()
            && implied
                .iter()
                .zip(&source)
                .zip(written)
                .all(|((implied, source), written)| match implied {
                    Implied::AsOnTheLeft(at) => *written == stock.subscripts[*at],
                    Implied::OwnDimension => {
                        CanonicalDimensionName::from_raw(written) == *source.canonical_name()
                    }
                    Implied::Element(read) => element(written) == *read,
                    Implied::Whole => false,
                })
    }

    /// Generate a unique net flow variable name for a stock.
    /// Returns the canonical name (lowercase with spaces) to match symbol table keys.
    fn generate_net_flow_name(&self, stock_name: &str) -> String {
        let base_name = format!("{} net flow", stock_name);
        let canonical_base = canonical_name(&base_name);
        if !self.symbols.contains_key(&canonical_base) {
            return canonical_base;
        }
        // Add suffix for collision avoidance
        let mut suffix = 1;
        loop {
            let name = format!("{} {}", canonical_base, suffix);
            let canonical = canonical_name(&name);
            if !self.symbols.contains_key(&canonical) {
                return canonical;
            }
            suffix += 1;
        }
    }

    /// Build a synthetic flow equation from stock equations.
    /// Returns the appropriate Equation variant (Scalar, ApplyToAll, or Arrayed)
    /// based on whether the stock is arrayed.
    fn build_synthetic_flow_equation(
        &self,
        stock_equations: &[&FullEquation<'_>],
    ) -> Option<Equation> {
        if stock_equations.is_empty() {
            return None;
        }

        // Check if any stock equation has subscripts (arrayed stock)
        let first_eq = stock_equations.first()?;
        let first_lhs = get_lhs(&first_eq.equation)?;

        if first_lhs.subscripts.is_empty() {
            // Scalar stock - extract rate and return Scalar equation
            let rate_str = self
                .extract_integ_rate(&first_eq.equation)
                .map(|e| self.formatter.format_expr(e))?;
            return Some(Equation::Scalar(rate_str));
        }

        // Arrayed stock - need to build arrayed equation
        // Collect rate expressions from each equation with their subscripts

        // Expand LHS subscripts to get dimensions and element keys
        let mut all_defined: Vec<DefinedElements> = Vec::new();
        let mut element_rates: HashMap<Vec<String>, String> = HashMap::new();

        for eq in stock_equations {
            let lhs = match get_lhs(&eq.equation) {
                Some(l) => l,
                None => continue,
            };

            // Keep the rate EXPRESSION (not a raw formatted string): a
            // synthetic net-flow must resolve it PER ELEMENT via the same
            // subscript-range-mapping the regular arrayed-equation path
            // uses (#559), not clone the raw subrange-sliced text.
            let rate_expr = match self.extract_integ_rate(&eq.equation) {
                Some(e) => e,
                None => continue,
            };

            if lhs.subscripts.is_empty() {
                // Mixed scalar/arrayed - shouldn't happen, but fall back to first scalar
                continue;
            }

            // An equation the stock's own reading does not expand either.
            let Some(defined) = self.defined_elements(lhs).ok()? else {
                continue;
            };

            // The rate is resolved PER ELEMENT through the shared per-element
            // context (subrange shift-mapping included), as the regular
            // arrayed-equation conversion resolves an equation: the rate's
            // text names subranges (`dflux[scenario, upper] - dflux[scenario,
            // lower]`), and one element's equation holds that element's
            // slice of it, else `<stock>_net_flow` is MismatchedDimensions
            // (#559; C-LEARN's `c_in_deep_ocean_net_flow`).
            for key in &defined.keys {
                let ctx = self.build_element_context(&defined.subscripts, key);
                let rate = self.formatter.format_expr_with_context(rate_expr, &ctx);
                element_rates.insert(key.clone(), rate);
            }
            all_defined.push(defined);
        }

        // The dimensions the stock's own equations are held to.
        let formatted_dims = self.agreed_dimensions(&all_defined.iter().collect::<Vec<_>>())?;

        // Convert to elements vector for Arrayed equation
        let mut elements: Vec<(String, String, Option<String>, Option<GraphicalFunction>)> =
            element_rates
                .into_iter()
                .map(|(key, rate)| {
                    (
                        super::variables::canonical_element_key(&key),
                        rate,
                        None,
                        None,
                    )
                })
                .collect();
        elements.sort_by(|a, b| a.0.cmp(&b.0));

        if elements.is_empty() {
            return None;
        }

        Some(Equation::Arrayed(formatted_dims, elements, None, false))
    }

    /// Extract the rate expression from an INTEG call.
    fn extract_integ_rate<'a>(&self, eq: &'a MdlEquation<'input>) -> Option<&'a Expr<'input>> {
        match eq {
            MdlEquation::Regular(_, expr) => self.extract_integ_rate_expr(expr),
            _ => None,
        }
    }

    fn extract_integ_rate_expr<'a>(&self, expr: &'a Expr<'input>) -> Option<&'a Expr<'input>> {
        match expr {
            Expr::App(name, _, args, CallKind::Builtin, _, _) if eq_lower_space(name, "integ") => {
                if !args.is_empty() {
                    return Some(&args[0]);
                }
                None
            }
            Expr::Paren(inner, _) => self.extract_integ_rate_expr(inner),
            _ => None,
        }
    }

    /// Extract flow variable names from a stock's equation.
    /// Returns (inflows, outflows) if the rate expression can be decomposed.
    fn extract_flows_from_equation(
        &self,
        eq: &MdlEquation<'_>,
        stock_dims: &[String],
    ) -> Option<(Vec<String>, Vec<String>)> {
        // The stock equation's own LHS subscripts (canonicalized). A flow
        // reference pinned/sliced to a DIFFERENT shape than this is not a
        // plain named flow (#559) -- see `collect_flows`.
        let subscripts: Vec<String> = get_lhs(eq)
            .map(|lhs| {
                lhs.subscripts
                    .iter()
                    .map(|s| match s {
                        Subscript::Element(n, _) | Subscript::BangElement(n, _) => {
                            canonical_name(n)
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let stock = StockShape {
            subscripts,
            dims: stock_dims,
        };
        match eq {
            MdlEquation::Regular(_, expr) => self.extract_flows_from_integ(expr, &stock),
            _ => None,
        }
    }

    /// Extract flows from an INTEG expression's rate argument.
    fn extract_flows_from_integ(
        &self,
        expr: &Expr<'_>,
        stock: &StockShape<'_>,
    ) -> Option<(Vec<String>, Vec<String>)> {
        match expr {
            Expr::App(name, _, args, CallKind::Builtin, _, _) if eq_lower_space(name, "integ") => {
                if !args.is_empty() {
                    return self.analyze_rate_expression(&args[0], stock);
                }
                None
            }
            Expr::Paren(inner, _) => self.extract_flows_from_integ(inner, stock),
            _ => None,
        }
    }

    /// Analyze a rate expression to identify inflows and outflows.
    /// Uses the is_all_plus_minus algorithm from xmutil.
    fn analyze_rate_expression(
        &self,
        rate: &Expr<'_>,
        stock: &StockShape<'_>,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let mut inflows = Vec::new();
        let mut outflows = Vec::new();

        // A rate of the number zero is a stock with no flows (how the writer
        // writes one), not a flow to make up.
        if is_zero(rate) {
            return Some((inflows, outflows));
        }

        if self.collect_flows(rate, true, &mut inflows, &mut outflows, stock) {
            Some((inflows, outflows))
        } else {
            // Complex expression - can't decompose into simple flows
            None
        }
    }

    /// Recursively collect flow variable names from a rate expression.
    /// Returns false if the expression is too complex (contains mul/div/functions),
    /// or if validity checks fail (duplicates, stock-as-flow, unknown symbols).
    ///
    /// A subscripted flow reference is a flow of the stock only when its
    /// subscripts are the ones the flow's name alone stands for there
    /// ([`Self::is_the_stocks_flow`]); see the `Var` arm below. A reference
    /// with no subscripts is the flow over the stock's subscripts, and a
    /// genuine mismatch is the dimension checker's to report.
    fn collect_flows(
        &self,
        expr: &Expr<'_>,
        positive: bool,
        inflows: &mut Vec<String>,
        outflows: &mut Vec<String>,
        stock: &StockShape<'_>,
    ) -> bool {
        match expr {
            Expr::Var(name, subscripts, _) => {
                let canonical = canonical_name(name);

                // A flow is listed on a stock by its name alone, which
                // means the flow over the stock's own subscripts. So a
                // reference with other subscripts than those -- one that pins
                // or slices the flow to another shape (`flux2d[scenario, L1]`
                // feeding `stock1d[scenario]`) -- is not a flow of the stock:
                // listing it by name would wire the whole higher-rank variable
                // into the lower-rank stock, `MismatchedDimensions` (#559).
                // The decomposition fails, and the caller makes the stock a
                // net flow, which keeps the sliced rate exactly.
                if !subscripts.is_empty() {
                    let ref_subs: Vec<String> = subscripts
                        .iter()
                        .map(|s| match s {
                            Subscript::Element(n, _) | Subscript::BangElement(n, _) => {
                                canonical_name(n)
                            }
                        })
                        .collect();
                    if !self.is_the_stocks_flow(&canonical, &ref_subs, stock) {
                        return false;
                    }
                }

                // Duplicate check: same variable appearing twice in same direction
                if positive && inflows.contains(&canonical) {
                    return false;
                }
                if !positive && outflows.contains(&canonical) {
                    return false;
                }

                // Cross-direction check: same variable in both inflows and outflows (e.g., a - a)
                // This is invalid and should trigger synthetic net flow
                if positive && outflows.contains(&canonical) {
                    return false;
                }
                if !positive && inflows.contains(&canonical) {
                    return false;
                }

                // Stock-as-flow check: if this is a stock, can't use as flow
                if let Some(info) = self.symbols.get(&canonical)
                    && info.var_type == VariableType::Stock
                {
                    return false;
                }

                // A control variable has an equation in the file but is no
                // variable of the project's, which holds its number.
                if self
                    .symbols
                    .get(&canonical)
                    .is_some_and(|info| info.unwanted)
                {
                    return false;
                }

                // Unknown symbol check: if we don't know about this symbol,
                // treat as invalid for flow decomposition (could be a constant or error)
                if !self.symbols.contains_key(&canonical) {
                    return false;
                }

                if positive {
                    inflows.push(canonical);
                } else {
                    outflows.push(canonical);
                }
                true
            }
            Expr::Op1(crate::mdl::ast::UnaryOp::Negative, inner, _) => {
                self.collect_flows(inner, !positive, inflows, outflows, stock)
            }
            Expr::Op1(crate::mdl::ast::UnaryOp::Positive, inner, _) => {
                self.collect_flows(inner, positive, inflows, outflows, stock)
            }
            Expr::Op2(BinaryOp::Add, left, right, _) => {
                self.collect_flows(left, positive, inflows, outflows, stock)
                    && self.collect_flows(right, positive, inflows, outflows, stock)
            }
            Expr::Op2(BinaryOp::Sub, left, right, _) => {
                self.collect_flows(left, positive, inflows, outflows, stock)
                    && self.collect_flows(right, !positive, inflows, outflows, stock)
            }
            Expr::Paren(inner, _) => self.collect_flows(inner, positive, inflows, outflows, stock),
            // Anything else (mul, div, functions, constants) means we can't decompose
            _ => false,
        }
    }

    /// Check if an equation is an empty RHS.
    pub(super) fn is_empty_rhs(&self, eq: &MdlEquation<'_>) -> bool {
        matches!(eq, MdlEquation::EmptyRhs(_, _))
    }

    /// Check if an equation is an A FUNCTION OF placeholder.
    pub(super) fn is_afo_expr_in_eq(&self, eq: &MdlEquation<'_>) -> bool {
        match eq {
            MdlEquation::Regular(_, expr) => self.is_afo_expr(expr),
            _ => false,
        }
    }

    /// Check if an expression is A FUNCTION OF.
    fn is_afo_expr(&self, expr: &Expr<'_>) -> bool {
        match expr {
            Expr::App(name, _, _, CallKind::Builtin, _, _) => eq_lower_space(name, "a function of"),
            Expr::Paren(inner, _) => self.is_afo_expr(inner),
            _ => false,
        }
    }
}

/// True for the number zero, written with any sign or parentheses.
fn is_zero(expr: &Expr<'_>) -> bool {
    match expr {
        Expr::Const(value, _) => *value == 0.0,
        Expr::Paren(inner, _) => is_zero(inner),
        Expr::Op1(UnaryOp::Negative | UnaryOp::Positive, inner, _) => is_zero(inner),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::control::Control;
    use super::super::convert_mdl;
    use simlin_base::datamodel::{Equation, GraphicalFunctionKind, Variable};

    #[test]
    fn test_top_level_integ_detected_as_stock() {
        // A top-level INTEG should be detected as a stock
        let mdl = "Stock = INTEG(rate, 100)
~ Units
~ A stock |
rate = 10
~ Units/Time
~ A rate |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock");
        assert!(
            matches!(stock, Some(Variable::Stock(_))),
            "Top-level INTEG should be a Stock"
        );
    }

    #[test]
    fn test_nested_integ_not_detected_as_stock() {
        // A variable with INTEG nested inside another function should NOT be a stock
        let mdl = "aux = MAX(INTEG(a, 0), INTEG(b, 0))
~ Units
~ An auxiliary with nested INTEGs |
a = 1
~ Units
~ |
b = 2
~ Units
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let aux = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "aux");
        assert!(
            matches!(aux, Some(Variable::Aux(_))),
            "Nested INTEG should NOT make this a Stock, got: {:?}",
            aux
        );
    }

    #[test]
    fn test_parenthesized_integ_detected_as_stock() {
        // INTEG wrapped in parens should still be detected as a stock
        let mdl = "Stock = (INTEG(rate, 100))
~ Units
~ A stock |
rate = 10
~ Units/Time
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock");
        assert!(
            matches!(stock, Some(Variable::Stock(_))),
            "Parenthesized INTEG should be a Stock"
        );
    }

    #[test]
    fn test_integ_in_binary_op_not_detected_as_stock() {
        // A variable with INTEG in a binary operation should NOT be a stock
        // This is because x + INTEG(...) is not just INTEG(...) - it's an expression
        // that includes INTEG as part of a larger computation
        let mdl = "aux = x + INTEG(a, 0)
~ Units
~ An auxiliary |
x = 1
~ Units
~ |
a = 1
~ Units
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let aux = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "aux");
        // Only a top-level INTEG makes a stock.
        assert!(
            matches!(aux, Some(Variable::Aux(_))),
            "INTEG in binary op should NOT make this a Stock, got: {:?}",
            aux
        );
    }

    #[test]
    fn test_integ_in_if_then_else_not_detected_as_stock() {
        // IF THEN ELSE(cond, INTEG(a, 0), INTEG(b, 0)) should NOT be a stock
        // Only top-level INTEG creates stocks
        let mdl = "aux = IF THEN ELSE(cond, INTEG(a, 0), INTEG(b, 0))
~ Units
~ An auxiliary with conditional INTEGs |
cond = 1
~ ~|
a = 1
~ Units
~ |
b = 2
~ Units
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let aux = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "aux");
        assert!(
            matches!(aux, Some(Variable::Aux(_))),
            "INTEG in IF THEN ELSE should NOT make this a Stock, got: {:?}",
            aux
        );
    }

    #[test]
    fn test_stock_with_constant_rate_synthesizes_net_flow() {
        // Stock = INTEG(10, 0) -> creates "stock net flow" with equation 10
        let mdl = "stock = INTEG(10, 0)
~ Units
~ A stock with constant rate |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        // The stock should have a synthesized net flow
        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock");
        assert!(
            matches!(stock, Some(Variable::Stock(_))),
            "Should be a Stock"
        );

        if let Some(Variable::Stock(s)) = stock {
            assert!(
                !s.inflows.is_empty() || !s.outflows.is_empty(),
                "Stock should have synthesized flow: inflows={:?}, outflows={:?}",
                s.inflows,
                s.outflows
            );
        }

        // There should be a synthetic flow variable
        let net_flow = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow"));
        assert!(
            net_flow.is_some(),
            "Should have synthesized net flow variable, got: {:?}",
            project.models[0]
                .variables
                .iter()
                .map(|v| v.get_ident())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_stock_with_complex_rate_synthesizes_net_flow() {
        // Stock = INTEG(a * b, init) -> creates "stock net flow" with equation a * b
        let mdl = "stock = INTEG(a * b, 0)
~ Units
~ A stock with complex rate |
a = 2
~ Units
~ |
b = 3
~ Units
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock");
        if let Some(Variable::Stock(s)) = stock {
            assert!(
                !s.inflows.is_empty() || !s.outflows.is_empty(),
                "Stock should have synthesized flow for complex rate"
            );
        } else {
            panic!("Expected Stock variable");
        }
    }

    #[test]
    fn test_stock_with_decomposable_rate_uses_named_flows() {
        // Stock = INTEG(inflow - outflow, 100) -> uses existing named flows
        let mdl = "stock = INTEG(inflow - outflow, 100)
~ Units
~ A stock |
inflow = 10
~ Units/Time
~ |
outflow = 5
~ Units/Time
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let stock = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock");
        if let Some(Variable::Stock(s)) = stock {
            assert_eq!(s.inflows, vec!["inflow"]);
            assert_eq!(s.outflows, vec!["outflow"]);
        } else {
            panic!("Expected Stock variable");
        }
    }

    #[test]
    fn test_duplicate_flow_in_rate_fails_decomposition() {
        // INTEG(x + x, 0) has duplicate flow 'x' - should synthesize net flow
        let mdl = "stock = INTEG(x + x, 0)
~ Units
~ Stock with duplicate flow in rate |
x = 1
~ Units/Time
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        // Should have a synthesized net flow because x appears twice
        let net_flow = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow"));
        assert!(
            net_flow.is_some(),
            "Should synthesize net flow for duplicate flow in rate"
        );
    }

    #[test]
    fn test_stock_as_flow_fails_decomposition() {
        // INTEG(other_stock, 0) where other_stock is itself a stock - should fail decomposition
        let mdl = "stock1 = INTEG(stock2, 0)
~ Units
~ Stock using another stock as rate |
stock2 = INTEG(rate, 100)
~ Units
~ |
rate = 1
~ Units/Time
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        // stock1 should have a synthesized net flow because stock2 is a stock, not a flow
        let stock1 = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock1");
        if let Some(Variable::Stock(s)) = stock1 {
            // The inflows should contain a synthesized flow, not "stock2"
            assert!(
                !s.inflows.contains(&"stock2".to_string()),
                "stock2 should not be used as inflow since it's a stock"
            );
        }
    }

    #[test]
    fn a_control_variable_as_a_rate_is_a_net_flow() {
        for (control, name) in
            Control::ALL
                .into_iter()
                .zip(["STARTTIME", "STOPTIME", "DT", "SAVEPER"])
        {
            let project = convert_mdl(&format!(
                "s = INTEG({}, 0) ~~|
INITIAL TIME = 1 ~~|
FINAL TIME = 5 ~~|
TIME STEP = 0.5 ~~|
SAVEPER = 1 ~~|
",
                control.name()
            ))
            .unwrap();
            let main = &project.models[0];
            let Some(Variable::Stock(stock)) = main.get_variable("s") else {
                panic!("no stock");
            };
            let [flow] = &stock.inflows[..] else {
                panic!("{name}: {:?}", stock.inflows);
            };
            let flow = main.get_variable(flow).expect("the stock's flow is there");
            assert_eq!(
                flow.get_equation(),
                Some(&Equation::Scalar(name.to_string()))
            );
        }
    }

    #[test]
    fn test_lookup_extrapolate_does_not_mark_table() {
        // LOOKUP EXTRAPOLATE performs extrapolation at call time but does NOT mark
        // the table itself as extrapolating (per xmutil behavior).
        // Only TABXL marks the table as extrapolating.
        let mdl = "my_table(
 [(0,0)-(10,10)],(0,0),(10,10))
~ ~|
result = LOOKUP EXTRAPOLATE(my_table, TIME)
~ Units
~ Uses extrapolate at call time |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let my_table = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "my_table");
        assert!(my_table.is_some(), "Should have my_table variable");

        if let Some(Variable::Aux(a)) = my_table {
            assert!(a.gf.is_some(), "my_table should have graphical function");
            let gf = a.gf.as_ref().unwrap();
            // LOOKUP EXTRAPOLATE does NOT mark the table as extrapolating
            assert_eq!(
                gf.kind,
                GraphicalFunctionKind::Continuous,
                "LOOKUP EXTRAPOLATE should not mark table as Extrapolate"
            );
        } else {
            panic!("Expected Aux variable for my_table");
        }
    }

    #[test]
    fn test_tabxl_marks_table_as_extrapolate() {
        // TABXL marks the referenced table as extrapolating (per xmutil behavior).
        let mdl = "my_table(
 [(0,0)-(10,10)],(0,0),(10,10))
~ ~|
result = TABXL(my_table, TIME)
~ Units
~ Uses TABXL which marks table |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        assert!(result.is_ok(), "Conversion should succeed: {:?}", result);
        let project = result.unwrap();

        let my_table = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "my_table");
        assert!(my_table.is_some(), "Should have my_table variable");

        if let Some(Variable::Aux(a)) = my_table {
            assert!(a.gf.is_some(), "my_table should have graphical function");
            let gf = a.gf.as_ref().unwrap();
            // TABXL DOES mark the table as extrapolating
            assert_eq!(
                gf.kind,
                GraphicalFunctionKind::Extrapolate,
                "TABXL should mark table as Extrapolate"
            );
        } else {
            panic!("Expected Aux variable for my_table");
        }
    }

    #[test]
    fn test_flow_unique_inflow_enforcement() {
        // Same flow used as inflow to two different stocks should trigger synthetic flows
        let mdl = "Stock1 = INTEG(shared_flow, 0)
~ ~|
Stock2 = INTEG(shared_flow, 0)
~ ~|
shared_flow = 5
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).unwrap();

        // Since shared_flow is used as inflow to both stocks, xmutil would
        // create synthetic net flows for both stocks instead of linking to shared_flow
        let stock1 = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock1")
            .expect("Should have stock1");
        if let Variable::Stock(s) = stock1 {
            // Should have a synthetic flow (contains "net_flow"), not shared_flow
            assert!(
                s.inflows.iter().any(|f| f.contains("net_flow")),
                "stock1 should have synthetic net flow due to shared inflow: {:?}",
                s.inflows
            );
            // Should NOT have shared_flow directly
            assert!(
                !s.inflows.contains(&"shared_flow".to_string()),
                "stock1 should not have shared_flow directly: {:?}",
                s.inflows
            );
        } else {
            panic!("Expected Stock variable");
        }
    }

    #[test]
    fn test_flow_unique_outflow_enforcement() {
        // Same flow used as outflow from two different stocks
        let mdl = "Stock1 = INTEG(-shared_flow, 100)
~ ~|
Stock2 = INTEG(-shared_flow, 100)
~ ~|
shared_flow = 5
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).unwrap();

        // Both stocks use shared_flow as outflow - should trigger synthetic flows
        // The synthetic flow becomes an inflow with negative equation, not outflow
        let stock1 = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident() == "stock1")
            .expect("Should have stock1");
        if let Variable::Stock(s) = stock1 {
            // Should have a synthetic flow (in inflows since we use net flow approach)
            assert!(
                s.inflows.iter().any(|f| f.contains("net_flow")),
                "stock1 should have synthetic net flow due to shared outflow: inflows={:?}, outflows={:?}",
                s.inflows,
                s.outflows
            );
        } else {
            panic!("Expected Stock variable");
        }
    }

    #[test]
    fn test_arrayed_stock_apply_to_all_synthetic_flow() {
        // Stock[Dim] = INTEG(rate * 2, 0) - synthetic flow should be ApplyToAll
        let mdl = "DimA: a1, a2
~ ~|
Stock[DimA] = INTEG(10, 0)
~ Units ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).unwrap();

        let net_flow = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow") || v.get_ident().contains("net flow"))
            .expect("Should have synthetic net flow");

        if let Variable::Flow(f) = net_flow {
            match &f.equation {
                Equation::ApplyToAll(dims, _eq_str) => {
                    assert_eq!(dims, &["DimA"], "Should have stock's dimensions");
                }
                Equation::Arrayed(dims, elements, _default_eq, _) => {
                    assert_eq!(dims, &["DimA"], "Should have stock's dimensions");
                    assert_eq!(elements.len(), 2, "Should have 2 elements");
                }
                Equation::Scalar(_) => {
                    panic!("Should NOT be scalar for arrayed stock")
                }
            }
        } else {
            panic!("Expected Flow variable, got {:?}", net_flow);
        }
    }

    #[test]
    fn test_arrayed_stock_per_element_synthetic_flow() {
        // Per-element stock equations need per-element synthetic flow
        let mdl = "DimA: a1, a2
~ ~|
Stock[a1] = INTEG(10, 0)
~ Units ~|
Stock[a2] = INTEG(20, 0)
~ Units ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).unwrap();

        let net_flow = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow") || v.get_ident().contains("net flow"))
            .expect("Should have synthetic net flow");

        if let Variable::Flow(f) = net_flow {
            match &f.equation {
                Equation::Arrayed(dims, elements, _default_eq, _) => {
                    assert_eq!(dims, &["DimA"]);
                    assert_eq!(elements.len(), 2);

                    let a1_eq = elements.iter().find(|(k, _, _, _)| k == "a1");
                    let a2_eq = elements.iter().find(|(k, _, _, _)| k == "a2");

                    assert_eq!(a1_eq.unwrap().1, "10", "a1 rate should be 10");
                    assert_eq!(a2_eq.unwrap().1, "20", "a2 rate should be 20");
                }
                other => panic!("Expected Arrayed equation, got {:?}", other),
            }
        } else {
            panic!("Expected Flow variable");
        }
    }

    #[test]
    fn test_scalar_stock_scalar_synthetic_flow() {
        // Non-arrayed stock should still get scalar synthetic flow
        let mdl = "stock = INTEG(rate * 2, 0)
~ Units ~|
rate = 5
~ Units/Time ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).unwrap();

        let net_flow = project.models[0]
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow") || v.get_ident().contains("net flow"))
            .expect("Should have synthetic net flow");

        if let Variable::Flow(f) = net_flow {
            assert!(
                matches!(f.equation, Equation::Scalar(_)),
                "Scalar stock should have scalar synthetic flow, got {:?}",
                f.equation
            );
        } else {
            panic!("Expected Flow variable");
        }
    }

    /// Issue #559: a 1D stock whose INTEG rate references a higher-rank
    /// flow PINNED to a single element of the extra dimension
    /// (`flux2d[scenario, L1]` feeding a 1D `stock1d[scenario]`).
    /// `collect_flows` dropped the `[scenario, L1]` subscript and wired
    /// the BARE 2D `flux2d` as a named outflow of the 1D stock; the
    /// dimension checker then flags `mismatched_dimensions` (e.g. C-LEARN's
    /// `c_in_mixed_layer` / `heat_in_atmosphere_and_upper_ocean`). A flow
    /// reference whose subscripts change its effective rank/shape vs the
    /// stock LHS must NOT be accepted as a bare named flow -- the
    /// decomposition must fall through to the synthetic net-flow path,
    /// which preserves the pinned-slice rate expression.
    #[test]
    fn test_rank_changing_subscripted_flow_synthesizes_net_flow() {
        let mdl = "scenario: s1, s2
~ ~|
layers: (L1-L4)
~ ~|
flux2d[scenario, layers] = 1
~ ~|
fluxatm[scenario] = 2
~ ~|
stock1d[scenario] = INTEG(fluxatm[scenario] - flux2d[scenario, L1], 0)
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).expect("conversion should succeed");
        let main = &project.models[0];
        let Some(Variable::Stock(s)) = main.variables.iter().find(|v| v.get_ident() == "stock1d")
        else {
            panic!("expected stock1d as a Stock");
        };
        // The bare 2D `flux2d` must NOT be wired as a named flow of the 1D
        // stock (that is the subscript-drop bug; pre-fix outflows==["flux2d"]).
        assert!(
            !s.outflows.iter().any(|f| f == "flux2d") && !s.inflows.iter().any(|f| f == "flux2d"),
            "bare 2D `flux2d` must not be a named flow of the 1D \
             `stock1d` (subscript-pin dropped). inflows={:?} outflows={:?}",
            s.inflows,
            s.outflows
        );
        // Instead the rank-changing reference forces the synthetic
        // net-flow path (which keeps `flux2d[scenario, L1]` in the rate).
        assert!(
            main.variables
                .iter()
                .any(|v| v.get_ident().contains("net_flow")),
            "rank-changing subscripted flow ref must fall through to \
             a synthetic net-flow; none found. vars={:?}",
            main.variables
                .iter()
                .map(|v| v.get_ident())
                .collect::<Vec<_>>()
        );
    }

    /// Control for the rank-changing-flow rejection (#559): when flows
    /// are the SAME rank/shape as the stock LHS (`[scenario]`), they must
    /// STILL be wired as named flows. The fix must reject only
    /// RANK/SHAPE-CHANGING subscripted refs, never legitimate same-rank
    /// ones.
    #[test]
    fn test_same_rank_subscripted_flows_stay_named() {
        let mdl = "scenario: s1, s2
~ ~|
fluxatm[scenario] = 2
~ ~|
fluxout[scenario] = 1
~ ~|
stock1d[scenario] = INTEG(fluxatm[scenario] - fluxout[scenario], 0)
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).expect("conversion should succeed");
        let main = &project.models[0];
        let Some(Variable::Stock(s)) = main.variables.iter().find(|v| v.get_ident() == "stock1d")
        else {
            panic!("expected stock1d as a Stock");
        };
        assert_eq!(s.inflows, vec!["fluxatm"], "same-rank inflow stays named");
        assert_eq!(s.outflows, vec!["fluxout"], "same-rank outflow stays named");
        assert!(
            !main
                .variables
                .iter()
                .any(|v| v.get_ident().contains("net_flow")),
            "control must NOT synthesize a net-flow (same-rank flows are \
             legitimately named -- the fix must not over-reject)"
        );
    }

    /// Issue #559: a 2-D stock defined per shift-mapped subrange whose
    /// flow lists differ across equations, so the converter synthesizes a
    /// `<stock>_net_flow` aux. The bug: `build_synthetic_flow_equation`
    /// cloned the RAW rate string
    /// (`dflux[scenario, upper] - dflux[scenario, lower]`) into EVERY
    /// cartesian element key instead of applying the per-element
    /// subscript-range-mapping resolution the regular arrayed-equation
    /// path uses. A subrange-sliced expression assigned to each scalar
    /// element -> `MismatchedDimensions` on `stock2d_net_flow` (e.g.
    /// C-LEARN's `c_in_deep_ocean_net_flow` / `heat_in_deep_ocean_net_flow`).
    /// The synthesized per-element equations must instead be resolved per
    /// element (no raw `upper`/`lower` subrange tokens; each
    /// `upper`-subrange element distinct), exactly as
    /// `build_element_context` + `format_expr_with_context` produce on the
    /// regular path. This is the parser-level shape assertion; the
    /// end-to-end check is `simulates_synthetic_net_flow_shape` in
    /// simlin-tests/tests/integration/simulate.rs, and the deep-ocean recurrence's values
    /// are checked by C-LEARN's run (`simulates_clearn`).
    #[test]
    fn test_synthetic_net_flow_resolves_per_element() {
        let mdl = "scenario: s1, s2
~ ~|
layers: (L1-L4)
~ ~|
upper: (L1-L3) -> lower
~ ~|
lower: (L2-L4) -> upper
~ ~|
bottom: L4
~ ~|
dflux[scenario, L1] = 5
~ ~|
dflux[scenario, lower] = 6
~ ~|
stock2d[scenario, upper] = INTEG(dflux[scenario, upper] - dflux[scenario, lower], 0)
~ ~|
stock2d[scenario, bottom] = INTEG(dflux[scenario, bottom], 0)
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).expect("conversion should succeed");
        let main = &project.models[0];
        let net_flow = main
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow"))
            .expect("a synthetic net-flow must be created for stock2d");
        let Variable::Flow(f) = net_flow else {
            panic!("expected the synthetic net-flow to be a Flow");
        };
        let Equation::Arrayed(_dims, elements, None, false) = &f.equation else {
            panic!(
                "expected an Arrayed synthetic net-flow equation, got {:?}",
                f.equation
            );
        };

        // The raw rate carried unresolved subrange dimension names
        // (`upper`/`lower`). Per-element resolution must replace them with
        // concrete elements -- NO element rate may still contain the
        // subrange tokens (pre-fix every `upper` slot is the verbatim
        // `dflux[scenario, upper] - dflux[scenario, lower]`).
        for (key, rate, _, _) in elements {
            for tok in ["upper", "lower"] {
                assert!(
                    !rate
                        .split(|c: char| !c.is_alphanumeric() && c != '_')
                        .any(|w| w == tok),
                    "synthetic net-flow element {key:?} still carries \
                     the unresolved subrange `{tok}` (raw rate cloned, not \
                     per-element resolved): {rate:?}"
                );
            }
        }
        // Per-element resolution makes each `upper`-subrange element read its
        // own layer's flux less the flux of the layer below, and the bottom
        // layer its own.
        let rates: Vec<(&str, &str)> = elements
            .iter()
            .filter(|(key, ..)| key.starts_with("s1,"))
            .map(|(key, rate, ..)| (key.as_str(), rate.as_str()))
            .collect();
        assert_eq!(
            rates,
            [
                ("s1,l1", "dflux[s1, L1] - dflux[s1, L2]"),
                ("s1,l2", "dflux[s1, L2] - dflux[s1, L3]"),
                ("s1,l3", "dflux[s1, L3] - dflux[s1, L4]"),
                ("s1,l4", "dflux[s1, L4]"),
            ]
        );
    }

    /// Issue #908: a stock defined PIECEWISE over subranges of a parent
    /// dimension gets a synthesized `<stock>_net_flow` whose `Arrayed`
    /// entries span elements from ALL arms, so its declared dims must be
    /// widened to the common parent (mirroring the stock's own dims
    /// resolution in `variables.rs`). The bug: the promotion in
    /// `build_synthetic_flow_equation` passed the FORMATTED dimension name
    /// (`Lower_Levels`) to `resolve_subrange_to_parent`, whose lookups are
    /// keyed on canonical names (`lower levels`), so the promotion silently
    /// no-op'd whenever the subrange name contained a space/underscore or
    /// uppercase letter. The net flow then kept the first arm's subrange
    /// dims while carrying entries (e.g. `Factory`) outside them -- entries
    /// the compiler silently drops (the beer-game
    /// `RealBeer4-Sterman13.mdl` repro: `Supply Line[Games,Lower Levels]`
    /// + `Supply Line[Games,Factory]`).
    #[test]
    fn test_piecewise_subrange_net_flow_widens_dims_to_parent() {
        let mdl = "Level: Retailer, Wholesaler, Factory
~ ~|
Lower Levels: Retailer, Wholesaler
~ ~|
stock[Lower Levels] = INTEG(10, 0)
~ ~|
stock[Factory] = INTEG(20, 0)
~ ~|
\\\\\\---///
";
        let project = convert_mdl(mdl).expect("conversion should succeed");
        let main = &project.models[0];

        // Control: the STOCK itself already widens to the parent dimension
        // (the variables.rs path canonicalizes before resolving) -- the net
        // flow must mirror it.
        let Some(Variable::Stock(s)) = main.variables.iter().find(|v| v.get_ident() == "stock")
        else {
            panic!("expected `stock` as a Stock");
        };
        let Equation::Arrayed(stock_dims, _, _, _) = &s.equation else {
            panic!("expected an Arrayed stock equation, got {:?}", s.equation);
        };
        assert_eq!(
            stock_dims,
            &["Level"],
            "the stock's dims must be the parent dimension"
        );

        let net_flow = main
            .variables
            .iter()
            .find(|v| v.get_ident().contains("net_flow"))
            .expect("a synthetic net-flow must be created for the piecewise stock");
        let Variable::Flow(f) = net_flow else {
            panic!("expected the synthetic net-flow to be a Flow");
        };
        let Equation::Arrayed(dims, elements, _, _) = &f.equation else {
            panic!(
                "expected an Arrayed synthetic net-flow equation, got {:?}",
                f.equation
            );
        };

        // The arms span two subranges, so the dims are their parent:
        // `Lower_Levels` alone would leave the `Factory` entry naming no
        // element of the variable's dimension (an implicit 0 net flow).
        assert_eq!(
            dims,
            &["Level"],
            "net-flow dims must widen to the parent dimension covering \
             every arm's entries"
        );
        assert_eq!(elements.len(), 3, "one entry per parent element");
        for (elem, rate) in [("retailer", "10"), ("wholesaler", "10"), ("factory", "20")] {
            let entry = elements
                .iter()
                .find(|(k, _, _, _)| k == elem)
                .unwrap_or_else(|| panic!("missing net-flow entry for {elem}: {elements:?}"));
            assert_eq!(entry.1, rate, "rate for {elem}");
        }
    }

    #[test]
    fn test_time_units_from_range_only() {
        let mdl = "INITIAL TIME = 0
~ [0, 100]
~ |
FINAL TIME = 100
~ [0, 100]
~ |
TIME STEP = 1
~ [0, 10]
~ |
SAVEPER = 1
~ [0, 10]
~ |
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        // Range-only units on control vars should produce "1" for time_units
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("1"));
    }

    #[test]
    fn test_time_units_prefers_explicit_over_range_only() {
        // FINAL TIME has range-only, but TIME STEP has explicit units
        // Should prefer the explicit "Months" over dimensionless "1"
        let mdl = "INITIAL TIME = 0
~ [0, 100]
~ |
FINAL TIME = 100
~ [0, 100]
~ |
TIME STEP = 1
~ Months
~ |
SAVEPER = 1
~ [0, 10]
~ |
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        // Explicit units from TIME STEP should be preferred over range-only from FINAL TIME
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Months"));
    }

    #[test]
    fn test_time_units_time_step_wins_over_final_time() {
        // xmutil priority: TIME STEP > FINAL TIME > INITIAL TIME > "Months"
        // When both TIME STEP and FINAL TIME have units, TIME STEP wins.
        let mdl = "INITIAL TIME = 0
~ [0, 100]
~ |
FINAL TIME = 100
~ Years
~ |
TIME STEP = 1
~ Months
~ |
SAVEPER = 1
~ [0, 10]
~ |
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        // TIME STEP has highest priority, so "Months" wins over "Years"
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Months"));
    }

    #[test]
    fn test_time_units_time_step_only_has_units() {
        // When only TIME STEP has explicit units
        let mdl = "INITIAL TIME = 0
~ [0, 100]
~ |
FINAL TIME = 100
~ ~|
TIME STEP = 1
~ Months
~ |
SAVEPER = 1
~ [0, 10]
~ |
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        // TIME STEP's explicit units are used (FINAL TIME has no units at all)
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Months"));
    }

    #[test]
    fn test_time_units_final_time_only_has_units() {
        // When only FINAL TIME has explicit units
        let mdl = "INITIAL TIME = 0
~ [0, 100]
~ |
FINAL TIME = 100
~ Years
~ |
TIME STEP = 1
~ ~|
SAVEPER = 1
~ [0, 10]
~ |
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        // FINAL TIME's explicit units are used
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Years"));
    }

    #[test]
    fn test_time_units_range_only_time_step_wins() {
        // TIME STEP has range-only "1", FINAL TIME has explicit "Years"
        // TIME STEP still wins because it has higher priority (even with range-only)
        let mdl = "INITIAL TIME = 0
~ ~|
FINAL TIME = 100
~ Years
~ |
TIME STEP = 1
~ [0, 10]
~ |
SAVEPER = 1
~ ~|
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("1"));
    }

    #[test]
    fn test_time_units_no_units_anywhere_defaults_to_months() {
        // No control variable has units at all -> falls back to "Months"
        let mdl = "INITIAL TIME = 0
~ ~|
FINAL TIME = 100
~ ~|
TIME STEP = 1
~ ~|
SAVEPER = 1
~ ~|
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Months"));
    }

    #[test]
    fn test_time_units_initial_time_fallback() {
        // Only INITIAL TIME has units -> used as last resort before "Months"
        let mdl = "INITIAL TIME = 0
~ Days
~ |
FINAL TIME = 100
~ ~|
TIME STEP = 1
~ ~|
SAVEPER = 1
~ ~|
x = 5
~ widgets
~ |
\\\\\\---///
";
        let result = convert_mdl(mdl);
        let project = result.unwrap();
        assert_eq!(project.sim_specs.time_units.as_deref(), Some("Days"));
    }
}
