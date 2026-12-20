// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A builder of small projects for tests, here and in the packages built on this one.

use std::collections::HashMap;

use simlin_base::common::{Canonical, ErrorCode, Ident, IdentMap, UnitError};
use simlin_base::datamodel::{self, Dimension, Equation, Project, SimSpecs, Variable};
use simlin_base::results::Results;

use crate::diagnostic::{Diagnostic, DiagnosticError, DiagnosticSeverity};
use crate::simulation::{build_sim, diagnostics};

/// Builder for creating test projects with support for arrays, units, and all variable types
pub struct TestProject {
    pub name: String,
    pub dimensions: Vec<Dimension>,
    pub variables: Vec<Variable>,
    pub units: Vec<datamodel::Unit>,
    pub sim_specs: SimSpecs,
    /// When `Some`, [`TestProject::build_datamodel`] returns this whole
    /// `datamodel::Project` verbatim instead of synthesizing a single
    /// `"main"` model from `variables`. Used to wrap a `convert_mdl`-produced
    /// multi-model project (e.g. macro-bearing models).
    datamodel_override: Option<Project>,
}

impl TestProject {
    /// Create a new test project builder with default settings
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            dimensions: Vec::new(),
            variables: Vec::new(),
            units: Vec::new(),
            sim_specs: SimSpecs {
                start: 0.0,
                stop: 1.0,
                dt: datamodel::Dt::Dt(1.0),
                save_step: Some(datamodel::Dt::Dt(1.0)),
                sim_method: datamodel::SimMethod::Euler,
                time_units: Some("Month".to_string()),
            },
            datamodel_override: None,
        }
    }

    /// Wrap an already-built `datamodel::Project` (e.g. from `convert_mdl`)
    /// so the `TestProject` compile/run/diagnostic helpers apply to it
    /// directly. The builder methods (`.aux()`, `.stock()`, ...) are not
    /// meaningful on a wrapped project and are ignored by `build_datamodel`.
    pub fn from_datamodel(project: Project) -> Self {
        Self {
            name: project.name.clone(),
            dimensions: Vec::new(),
            variables: Vec::new(),
            units: Vec::new(),
            sim_specs: project.sim_specs.clone(),
            datamodel_override: Some(project),
        }
    }

    /// Create a new test project builder with custom sim specs
    pub fn new_with_specs(name: &str, sim_specs: SimSpecs) -> Self {
        Self {
            name: name.to_string(),
            dimensions: Vec::new(),
            variables: Vec::new(),
            units: Vec::new(),
            sim_specs,
            datamodel_override: None,
        }
    }

    /// Set time units for the simulation
    pub fn with_time_units(mut self, units: &str) -> Self {
        self.sim_specs.time_units = Some(units.to_string());
        self
    }

    /// Set simulation time parameters
    pub fn with_sim_time(mut self, start: f64, stop: f64, dt: f64) -> Self {
        self.sim_specs.start = start;
        self.sim_specs.stop = stop;
        self.sim_specs.dt = datamodel::Dt::Dt(dt);
        // Default save_step to dt so callers don't have to set it separately.
        // If save_step differs from dt, use with_save_step() after this.
        self.sim_specs.save_step = None;
        self
    }

    /// Set the interval between recorded rows. `with_sim_time` resets it to
    /// dt, so call this after it.
    pub fn with_save_step(mut self, save_step: f64) -> Self {
        self.sim_specs.save_step = Some(datamodel::Dt::Dt(save_step));
        self
    }

    /// Set the integration method
    pub fn with_sim_method(mut self, method: datamodel::SimMethod) -> Self {
        self.sim_specs.sim_method = method;
        self
    }

    /// Add a custom unit definition
    pub fn unit(mut self, name: &str, equation: Option<&str>) -> Self {
        self.units.push(datamodel::Unit {
            name: name.to_string(),
            equation: equation.map(|s| s.to_string()),
            disabled: false,
            aliases: vec![],
        });
        self
    }

    /// Add a unit definition with alias names (a Vensim `22:` equivalence
    /// group). The first name is the primary; the rest are aliases.
    pub fn unit_with_aliases(mut self, name: &str, aliases: &[&str]) -> Self {
        self.units.push(datamodel::Unit {
            name: name.to_string(),
            equation: None,
            disabled: false,
            aliases: aliases.iter().map(|s| s.to_string()).collect(),
        });
        self
    }

    /// Add an indexed dimension (e.g., for numeric indices)
    pub fn indexed_dimension(mut self, name: &str, size: u32) -> Self {
        self.dimensions
            .push(Dimension::indexed(name.to_string(), size));
        self
    }

    /// Add an indexed subdimension that is a subset of a parent indexed dimension.
    pub fn indexed_subdimension(mut self, name: &str, size: u32, parent: &str) -> Self {
        let mut dim = Dimension::indexed(name.to_string(), size);
        dim.parent = Some(parent.to_string());
        self.dimensions.push(dim);
        self
    }

    /// Add a named dimension with specific elements
    pub fn named_dimension(mut self, name: &str, elements: &[&str]) -> Self {
        self.dimensions.push(Dimension::named(
            name.to_string(),
            elements.iter().map(|s| s.to_string()).collect(),
        ));
        self
    }

    /// Add an already-built dimension, for a shape the named constructors do
    /// not cover -- a test that varies ONE dimension's mapping across fixtures
    /// while keeping the rest of the model identical builds it directly and
    /// hands it in here.
    pub fn with_dimension(mut self, dim: Dimension) -> Self {
        self.dimensions.push(dim);
        self
    }

    /// Add a named dimension with a dimension mapping (e.g., DimA -> DimB)
    pub fn named_dimension_with_mapping(
        mut self,
        name: &str,
        elements: &[&str],
        maps_to: &str,
    ) -> Self {
        let mut dim = Dimension::named(
            name.to_string(),
            elements.iter().map(|s| s.to_string()).collect(),
        );
        dim.set_maps_to(maps_to.to_string());
        self.dimensions.push(dim);
        self
    }

    /// Add a named dimension with an explicit element-level mapping to a
    /// target dimension. Unlike `named_dimension_with_mapping` (positional,
    /// requires equal cardinality), an element map can be many-to-one
    /// (e.g. `State{s1,s2,s3} -> Region{a,b}` with s1->a, s2->a, s3->b).
    pub fn named_dimension_with_element_mapping(
        mut self,
        name: &str,
        elements: &[&str],
        target: &str,
        element_map: &[(&str, &str)],
    ) -> Self {
        let mut dim = Dimension::named(
            name.to_string(),
            elements.iter().map(|s| s.to_string()).collect(),
        );
        dim.mappings = vec![datamodel::DimensionMapping {
            target: target.to_string(),
            element_map: element_map
                .iter()
                .map(|(s, t)| (s.to_string(), t.to_string()))
                .collect(),
        }];
        self.dimensions.push(dim);
        self
    }

    /// Add a named dimension carrying SEVERAL mappings at once, each an
    /// optional element map (`&[]` means positional correspondence).
    ///
    /// A dimension with two mapping targets is the shape the implicit-axis
    /// allocator's precedence rule is about (GH #996): one target can be
    /// claimed by an earlier dependency axis while a later axis needs the
    /// other. `named_dimension_with_mapping` and
    /// `named_dimension_with_element_mapping` each declare exactly one, so
    /// neither can express it.
    pub fn named_dimension_with_mappings(
        mut self,
        name: &str,
        elements: &[&str],
        mappings: &[(&str, &[(&str, &str)])],
    ) -> Self {
        let mut dim = Dimension::named(
            name.to_string(),
            elements.iter().map(|s| s.to_string()).collect(),
        );
        dim.mappings = mappings
            .iter()
            .map(|(target, element_map)| datamodel::DimensionMapping {
                target: target.to_string(),
                element_map: element_map
                    .iter()
                    .map(|(s, t)| (s.to_string(), t.to_string()))
                    .collect(),
            })
            .collect();
        self.dimensions.push(dim);
        self
    }

    /// Add an auxiliary variable
    pub fn aux(mut self, name: &str, equation: &str, units: Option<&str>) -> Self {
        self.variables.push(Variable::Aux(datamodel::Aux {
            ident: name.to_string(),
            equation: Equation::Scalar(equation.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an auxiliary variable backed by a graphical function. The `equation`
    /// is the lookup input expression; `gf` is the table the value is looked up
    /// in. With a real input expression this lowers to `LOOKUP(self, input)`.
    pub fn aux_with_gf(
        mut self,
        name: &str,
        equation: &str,
        gf: datamodel::GraphicalFunction,
    ) -> Self {
        self.variables.push(Variable::Aux(datamodel::Aux {
            ident: name.to_string(),
            equation: Equation::Scalar(equation.to_string()),
            documentation: String::new(),
            units: None,
            gf: Some(gf),
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add a flow variable
    pub fn flow(mut self, name: &str, equation: &str, units: Option<&str>) -> Self {
        self.variables.push(Variable::Flow(datamodel::Flow {
            ident: name.to_string(),
            equation: Equation::Scalar(equation.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add a stock variable
    pub fn stock(
        mut self,
        name: &str,
        initial: &str,
        inflows: &[&str],
        outflows: &[&str],
        units: Option<&str>,
    ) -> Self {
        self.variables.push(Variable::Stock(datamodel::Stock {
            ident: name.to_string(),
            equation: Equation::Scalar(initial.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            inflows: inflows.iter().map(|s| s.to_string()).collect(),
            outflows: outflows.iter().map(|s| s.to_string()).collect(),
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add a stock variable with all configurable options
    #[allow(clippy::too_many_arguments)]
    pub fn stock_with_options(
        mut self,
        name: &str,
        initial: &str,
        inflows: &[&str],
        outflows: &[&str],
        units: Option<&str>,
        documentation: &str,
        non_negative: bool,
        can_be_module_input: bool,
        visibility: datamodel::Visibility,
        uid: Option<i32>,
    ) -> Self {
        self.variables.push(Variable::Stock(datamodel::Stock {
            ident: name.to_string(),
            equation: Equation::Scalar(initial.to_string()),
            documentation: documentation.to_string(),
            units: units.map(|s| s.to_string()),
            inflows: inflows.iter().map(|s| s.to_string()).collect(),
            outflows: outflows.iter().map(|s| s.to_string()).collect(),
            ai_state: None,
            uid,
            compat: datamodel::Compat {
                non_negative,
                can_be_module_input,
                visibility,
                ..datamodel::Compat::default()
            },
        }));
        self
    }

    // Array-specific convenience methods

    /// Add a scalar constant (convenience for aux with constant value)
    pub fn scalar_const(self, name: &str, value: f64) -> Self {
        self.aux(name, &value.to_string(), None)
    }

    /// Add a scalar auxiliary variable (convenience for aux without units)
    pub fn scalar_aux(self, name: &str, equation: &str) -> Self {
        self.aux(name, equation, None)
    }

    /// Add an array constant using "name[dims]" notation
    pub fn array_const(self, name_with_dims: &str, value: f64) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.array_aux_direct(&name, dims, &value.to_string(), None)
    }

    /// Add an array constant with units using "name[dims]" notation
    pub fn array_const_with_units(self, name_with_dims: &str, value: f64, units: &str) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.array_aux_direct(&name, dims, &value.to_string(), Some(units))
    }

    /// Add an array auxiliary using "name[dims]" notation
    pub fn array_aux(self, name_with_dims: &str, equation: &str) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.array_aux_direct(&name, dims, equation, None)
    }

    /// Add an array stock using "name[dims]" notation (apply-to-all equation)
    pub fn array_stock(
        mut self,
        name_with_dims: &str,
        initial: &str,
        inflows: &[&str],
        outflows: &[&str],
        units: Option<&str>,
    ) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.variables.push(Variable::Stock(datamodel::Stock {
            ident: name,
            equation: Equation::ApplyToAll(dims, initial.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            inflows: inflows.iter().map(|s| s.to_string()).collect(),
            outflows: outflows.iter().map(|s| s.to_string()).collect(),
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an array flow using "name[dims]" notation (apply-to-all equation)
    pub fn array_flow(mut self, name_with_dims: &str, equation: &str, units: Option<&str>) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.variables.push(Variable::Flow(datamodel::Flow {
            ident: name,
            equation: Equation::ApplyToAll(dims, equation.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an array with different equations for different subscript ranges using "name[dims]" notation
    pub fn array_with_ranges(
        self,
        name_with_dims: &str,
        equations: Vec<(&str, &str)>, // (element_name, equation)
    ) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        self.array_with_ranges_direct(&name, dims, equations, None)
    }

    // Unit-specific convenience methods

    /// Add an auxiliary variable with units (convenience)
    pub fn aux_with_units(self, name: &str, equation: &str, units: Option<&str>) -> Self {
        self.aux(name, equation, units)
    }

    /// Add a flow variable with units (convenience)
    pub fn flow_with_units(self, name: &str, equation: &str, units: Option<&str>) -> Self {
        self.flow(name, equation, units)
    }

    /// Add a stock variable with units (convenience)
    pub fn stock_with_units(
        self,
        name: &str,
        initial: &str,
        inflows: &[&str],
        outflows: &[&str],
        units: Option<&str>,
    ) -> Self {
        self.stock(name, initial, inflows, outflows, units)
    }

    /// Add an array auxiliary variable with apply-to-all equation
    pub fn array_aux_direct(
        mut self,
        name: &str,
        dims: Vec<String>,
        equation: &str,
        units: Option<&str>,
    ) -> Self {
        self.variables.push(Variable::Aux(datamodel::Aux {
            ident: name.to_string(),
            equation: Equation::ApplyToAll(dims, equation.to_string()),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an array variable with different equations for different subscript ranges
    pub fn array_with_ranges_direct(
        mut self,
        name: &str,
        dims: Vec<String>,
        equations: Vec<(&str, &str)>, // (element_name, equation)
        units: Option<&str>,
    ) -> Self {
        let arrayed_equations = equations
            .into_iter()
            .map(|(elem, eq)| (elem.to_string(), eq.to_string(), None, None))
            .collect();

        self.variables.push(Variable::Aux(datamodel::Aux {
            ident: name.to_string(),
            equation: Equation::Arrayed(dims, arrayed_equations, None, false),
            documentation: String::new(),
            units: units.map(|s| s.to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an array *flow* with different equations for different subscript
    /// ranges (a per-element `Equation::Arrayed` flow, the shape the MDL
    /// importer produces for Vensim flows -- each element's equation
    /// references other variables by literal element subscripts).
    pub fn array_flow_with_ranges(
        mut self,
        name_with_dims: &str,
        equations: Vec<(&str, &str)>, // (element_name, equation)
    ) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        let arrayed_equations = equations
            .into_iter()
            .map(|(elem, eq)| (elem.to_string(), eq.to_string(), None, None))
            .collect();

        self.variables.push(Variable::Flow(datamodel::Flow {
            ident: name,
            equation: Equation::Arrayed(dims, arrayed_equations, None, false),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Add an array variable with a default equation and per-element overrides (EXCEPT semantics)
    pub fn array_with_default_and_overrides(
        mut self,
        name_with_dims: &str,
        default_equation: &str,
        overrides: Vec<(&str, &str)>,
    ) -> Self {
        let (name, dims) = parse_array_declaration(name_with_dims);
        let arrayed_equations = overrides
            .into_iter()
            .map(|(elem, eq)| (elem.to_string(), eq.to_string(), None, None))
            .collect();
        self.variables.push(Variable::Aux(datamodel::Aux {
            ident: name,
            equation: Equation::Arrayed(
                dims,
                arrayed_equations,
                Some(default_equation.to_string()),
                true,
            ),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
        self
    }

    /// Build the datamodel Project
    pub fn build_datamodel(&self) -> Project {
        if let Some(project) = &self.datamodel_override {
            return project.clone();
        }
        Project {
            name: self.name.clone(),
            sim_specs: self.sim_specs.clone(),
            dimensions: self.dimensions.clone(),
            units: self.units.clone(),
            models: vec![datamodel::Model {
                name: "main".to_string(),
                sim_specs: None,
                variables: self.variables.clone().into(),
                views: vec![],
                loop_metadata: vec![],
                groups: vec![],
                macro_spec: None,
            }],
            source: Default::default(),
            ai_information: None,
        }
    }
}

impl TestProject {
    /// Runs the project, and gives every variable's series by name
    /// ([`collect_results`]), or why it does not run.
    pub fn simulate(&self) -> Result<HashMap<String, Vec<f64>>, String> {
        let results = simulate(&self.build_datamodel(), "main").map_err(|e| e.to_string())?;
        Ok(collect_results(&results))
    }

    /// One of the series of [`TestProject::simulate`].
    pub fn series(&self, name: &str) -> Vec<f64> {
        let mut results = self
            .simulate()
            .unwrap_or_else(|e| panic!("it does not run: {e}"));
        let series = results.remove(name);
        series.unwrap_or_else(|| panic!("there is no variable '{name}'"))
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        diagnostics(&self.build_datamodel())
    }

    /// What is said of its units, as `(variable, human-readable detail)` pairs, with
    /// no variable for what is of the model.
    pub fn unit_diagnostic_details(&self) -> Vec<(Option<String>, String)> {
        self.diagnostics()
            .into_iter()
            .filter_map(|d| {
                let detail = match &d.error {
                    DiagnosticError::Unit(UnitError::DefinitionError(err)) => format!("{err}"),
                    DiagnosticError::Unit(_) => d.reason().unwrap_or_default().to_string(),
                    _ => return None,
                };
                Some((d.variable.clone(), detail))
            })
            .collect()
    }

    /// Holds that nothing is said of its units.
    #[track_caller]
    pub fn assert_no_unit_diagnostics(&self) {
        let details = self.unit_diagnostic_details();
        assert!(details.is_empty(), "{details:#?}");
    }

    /// Its errors, as `(location, code)` pairs: `model.variable`, the model's name for
    /// one that is of no variable, and `"project"` for one that is of no model.
    pub fn error_diagnostics(&self) -> Vec<(String, ErrorCode)> {
        self.diagnostics()
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .map(|d| {
                let location = match (d.model.as_str(), d.variable.as_deref()) {
                    ("", _) => "project".to_string(),
                    (model, Some(var)) => format!("{model}.{var}"),
                    (model, None) => model.to_string(),
                };
                (location, d.code())
            })
            .collect()
    }
}

/// What a run of the model `main` of a project gives, to its end, or why there is
/// none.
pub fn simulate(project: &Project, main: &str) -> simlin_base::Result<Results> {
    let mut run = build_sim(project, main)?;
    run.run_to_end()?;
    Ok(run.into_results())
}

/// Extract variable timeseries from simulation results, including
/// aggregated base-name entries for arrayed variables.
pub fn collect_results(results: &simlin_base::Results) -> HashMap<String, Vec<f64>> {
    let mut output: HashMap<String, Vec<f64>> = HashMap::new();

    for (name, &offset) in &results.offsets {
        let mut values = Vec::new();
        for step in 0..results.step_count {
            let idx = step * results.step_size + offset;
            values.push(results.data[idx]);
        }
        output.insert(name.to_string(), values);
    }

    type ArrayElement = (usize, String, Vec<f64>);
    let mut array_results: IdentMap<Ident<Canonical>, Vec<ArrayElement>> = IdentMap::default();
    for (name, values) in &output {
        if let Some(bracket_pos) = name.as_str().find('[') {
            let base_name = Ident::<Canonical>::from_str_unchecked(&name.as_str()[..bracket_pos]);
            let offset = results
                .offsets
                .get(&Ident::<Canonical>::from_str_unchecked(name))
                .copied()
                .unwrap_or(usize::MAX);
            let entry = array_results.entry(base_name.clone()).or_default();
            entry.push((offset, name.to_string(), values.clone()));
        }
    }

    for (base_name, mut elements) in array_results {
        elements.sort_by_key(|e| e.0);
        if !elements.is_empty() {
            let n_steps = elements[0].2.len();
            let mut combined = Vec::new();
            let last_step = n_steps - 1;
            for (_offset, _name, values) in &elements {
                if last_step < values.len() {
                    combined.push(values[last_step]);
                }
            }
            output.insert(base_name.to_string(), combined);
        }
    }

    output
}

/// Helper to parse array declarations like "name[dim1,dim2]"
pub fn parse_array_declaration(decl: &str) -> (String, Vec<String>) {
    if let Some(bracket_pos) = decl.find('[') {
        let name = decl[..bracket_pos].to_string();
        let dims_str = &decl[bracket_pos + 1..decl.len() - 1];
        let dims = dims_str.split(',').map(|s| s.trim().to_string()).collect();
        (name, dims)
    } else {
        (decl.to_string(), vec![])
    }
}
