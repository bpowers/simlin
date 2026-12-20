// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A `datamodel` project as [`simlin_compiler`] reads one.
//!
//! What neither a run nor a check reads is left out: documentation, diagrams,
//! and the markings that change nothing (a non-negative one, which no engine
//! here enforces). A model with a conveyor or a queue comes here to have its
//! units checked, and not to run ([`super::Simulation`] says which engine runs
//! it).

use simlin_base::datamodel::{self, STDLIB_PREFIX};
use simlin_compiler::{
    At, Call, Clause, Connection, Dimension, Elements, Kind, Mapping, Mode, Model, Project, Table,
    UnitDefinition, Variable,
};

/// `project`, to run its model `main`.
pub fn project(project: &datamodel::Project, main: &str) -> Project {
    let mut models: Vec<Model> = project.models.iter().map(model).collect();
    // A module of a standard library model may be all there is of that model in
    // the project, which then means the library's: a function's, as it is where
    // an equation calls it.
    let mut at = 0;
    while at < models.len() {
        let missing: Vec<Model> = models[at]
            .variables
            .iter()
            .filter_map(|v| match &v.kind {
                Kind::Module { model, .. } if models.iter().all(|m| m.name != *model) => {
                    let name = model.strip_prefix(STDLIB_PREFIX)?;
                    let call = Call {
                        parameters: Vec::new(),
                        output: "output".to_string(),
                    };
                    simlin_base::stdlib::get(name).map(|m| Model {
                        call: Some(call),
                        ..self::model(&m)
                    })
                }
                _ => None,
            })
            .collect();
        for m in missing {
            if models.iter().all(|other| other.name != m.name) {
                models.push(m);
            }
        }
        at += 1;
    }
    Project {
        main: datamodel::canonical_model_name(main).into_owned(),
        dimensions: project.dimensions.iter().map(dimension).collect(),
        units: project.units.iter().map(unit).collect(),
        time_units: project.sim_specs.time_units.clone(),
        models,
    }
}

pub fn unit(u: &datamodel::Unit) -> UnitDefinition {
    UnitDefinition {
        name: u.name.clone(),
        equation: u.equation.clone(),
        aliases: u.aliases.clone(),
    }
}

fn dimension(d: &datamodel::Dimension) -> Dimension {
    let mapping = |m: &datamodel::DimensionMapping| Mapping {
        target: m.target.clone(),
        pairs: m.element_map.clone(),
    };
    Dimension {
        name: d.name.clone(),
        elements: match &d.elements {
            datamodel::DimensionElements::Indexed(n) => Elements::Count(*n),
            datamodel::DimensionElements::Named(names) => Elements::Names(names.clone()),
        },
        maps: d.mappings.iter().map(mapping).collect(),
        parent: d.parent.clone(),
    }
}

fn model(m: &datamodel::Model) -> Model {
    Model {
        // The model with no name is the main one.
        name: if m.name.trim().is_empty() {
            "main".to_string()
        } else {
            m.name.clone()
        },
        call: m.macro_spec.as_ref().map(|spec| Call {
            parameters: spec.parameters.clone(),
            output: spec.primary_output.clone(),
        }),
        variables: m.variables.iter().map(variable).collect(),
    }
}

fn variable(v: &datamodel::Variable) -> Variable {
    let (kind, equation) = match v {
        datamodel::Variable::Stock(s) => {
            let kind = Kind::Stock {
                inflows: s.inflows.clone(),
                outflows: s.outflows.clone(),
            };
            (kind, clauses(&s.equation, None, None))
        }
        datamodel::Variable::Flow(f) => {
            let initial = f.compat.active_initial.as_deref();
            (Kind::Value, clauses(&f.equation, f.gf.as_ref(), initial))
        }
        datamodel::Variable::Aux(a) => {
            let initial = a.compat.active_initial.as_deref();
            (Kind::Value, clauses(&a.equation, a.gf.as_ref(), initial))
        }
        datamodel::Variable::Module(m) => {
            let connection = |r: &datamodel::ModuleReference| Connection {
                source: r.src.clone(),
                port: r.dst.clone(),
            };
            let kind = Kind::Module {
                model: m.model_name.clone(),
                inputs: m.references.iter().map(connection).collect(),
            };
            (kind, (Vec::new(), Vec::new()))
        }
    };
    let (dimensions, clauses) = equation;
    Variable {
        name: v.get_ident().to_string(),
        kind,
        dimensions,
        units: v.get_units().cloned(),
        clauses,
    }
}

/// The dimensions and the clauses of an equation, `gf` and `initial` being the
/// variable's own table and what holds of it as the run starts.
fn clauses(
    equation: &datamodel::Equation,
    gf: Option<&datamodel::GraphicalFunction>,
    initial: Option<&str>,
) -> (Vec<String>, Vec<Clause>) {
    let all = |equation: Option<&String>| Clause {
        at: At::Rest,
        equation: equation.cloned(),
        initial: initial.map(str::to_string),
        table: gf.map(table),
    };
    match equation {
        datamodel::Equation::Scalar(text) => (Vec::new(), vec![all(Some(text))]),
        datamodel::Equation::ApplyToAll(dims, text) => (dims.clone(), vec![all(Some(text))]),
        datamodel::Equation::Arrayed(dims, elements, default, applies) => {
            // A default that does not apply to the elements that are not listed
            // is a note of how the equation was written.
            let default = default.as_ref().filter(|_| *applies);
            let rest = (default.is_some() || gf.is_some()).then(|| all(default));
            let one = |(at, text, own, gf): &(
                String,
                String,
                Option<String>,
                Option<datamodel::GraphicalFunction>,
            )| Clause {
                at: At::Element(at.clone()),
                equation: Some(text.clone()),
                initial: own.clone().or(initial.map(str::to_string)),
                table: gf.as_ref().map(table),
            };
            let elements = elements.iter().map(one);
            (dims.clone(), rest.into_iter().chain(elements).collect())
        }
    }
}

/// A graphical function's points. Without places for its values they are spread
/// evenly over its scale.
fn table(gf: &datamodel::GraphicalFunction) -> Table {
    let count = gf.y_points.len();
    let (min, max) = (gf.x_scale.min, gf.x_scale.max);
    let spread = |i: usize| {
        if count == 1 {
            min
        } else {
            (i as f64 / (count as f64 - 1.0)) * (max - min) + min
        }
    };
    Table {
        x: gf
            .x_points
            .clone()
            .unwrap_or_else(|| (0..count).map(spread).collect()),
        y: gf.y_points.clone(),
        mode: match gf.kind {
            datamodel::GraphicalFunctionKind::Continuous => Mode::Interpolate,
            datamodel::GraphicalFunctionKind::Extrapolate => Mode::Extrapolate,
            datamodel::GraphicalFunctionKind::Discrete => Mode::Backward,
        },
    }
}
