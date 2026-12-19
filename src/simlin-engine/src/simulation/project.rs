// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A `datamodel` project as [`simlin_compiler`] reads one.
//!
//! What neither a run nor a check reads is left out: documentation, diagrams,
//! and the markings that change nothing (a non-negative one, which no engine
//! here enforces). What a project can hold that is not run is marked as such
//! ([`not_run`]).

use simlin_base::canonicalize;
use simlin_base::datamodel::{self, STDLIB_PREFIX, SpreadFlow};
use simlin_compiler::{
    At, Call, Clause, Connection, Conveyor, Dimension, Elements, Inflow, Kind, Leak, Mapping, Mode,
    Model, Outflow, Project, Spread, Table, UnitDefinition, Variable,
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
    let queues = m.variables.iter().filter_map(|v| match v {
        datamodel::Variable::Stock(s) if s.compat.queue.is_some() => Some(&s.outflows),
        _ => None,
    });
    let of_queues: Vec<_> = queues.flatten().map(|f| canonicalize(f)).collect();
    let is_of_queue = |v: &datamodel::Variable| {
        !of_queues.is_empty() && of_queues.contains(&canonicalize(v.get_ident()))
    };
    let variables = m.variables.iter().map(|v| variable(m, v, is_of_queue(v)));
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
        variables: variables.collect(),
    }
}

/// What there is to a variable of a model that no run does. A model with one is
/// opened, shown, edited and saved like any other, and this is why it does not
/// run.
///
/// This is the one place that says so. No model is known that has a queue, and
/// what queues did here was not what isee's documentation says they do.
fn not_run(m: &datamodel::Model, v: &datamodel::Variable) -> Option<String> {
    let what = match v {
        datamodel::Variable::Stock(s) if s.compat.queue.is_some() => "queues are".to_string(),
        datamodel::Variable::Flow(f) if f.compat.overflow => "a queue's overflow is".to_string(),
        datamodel::Variable::Stock(s) => {
            let options = s.compat.conveyor.iter().flat_map(|c| &c.other_options);
            let mut options = options.filter_map(|o| changes_a_run(m, s, o));
            format!("the conveyor option '{}' is", options.next()?)
        }
        _ => return None,
    };
    Some(format!("{what} opened and saved, but not simulated"))
}

/// The name of an option of a conveyor that has no meaning here, if a run may
/// come out otherwise with it.
fn changes_a_run<'a>(
    m: &datamodel::Model,
    s: &datamodel::Stock,
    option: &'a str,
) -> Option<&'a str> {
    let (name, value) = option.split_once('=').unwrap_or((option, "true"));
    if value.trim().eq_ignore_ascii_case("false") {
        return None;
    }
    // By its name this is isee's "Leak same fraction for all durations", which
    // makes the leakage "the specified fraction of the input regardless of how
    // the input is spread when flowing into the conveyor":
    // <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/01-ObjectsAndProperties/01-BuildingBlocks/07-SharedProperties/Equation_tab.htm>
    // So it says nothing where all that flows in enters at the start.
    let is_spread = |name: &String| {
        let spread = flow(m, name).and_then(|f| f.spreadflow.as_ref());
        spread.is_some_and(|s| *s != datamodel::SpreadFlow::Beginning)
    };
    let is_force = name.trim_start_matches("isee:") == "force_leak_fraction";
    if is_force && !s.inflows.iter().any(is_spread) {
        return None;
    }
    Some(name)
}

/// A variable of a model. The outflow of a queue is to have no equation (XMILE 1.0
/// section 4.3), so that it has none is no fault.
fn variable(m: &datamodel::Model, v: &datamodel::Variable, is_of_queue: bool) -> Variable {
    let (kind, equation) = match v {
        datamodel::Variable::Stock(s) => {
            let kind = match &s.compat.conveyor {
                Some(c) => Kind::Conveyor(Box::new(conveyor(m, s, c))),
                None => Kind::Stock {
                    inflows: s.inflows.clone(),
                    outflows: s.outflows.clone(),
                },
            };
            (kind, clauses(&s.equation, None, None))
        }
        datamodel::Variable::Flow(f) if is_of_queue => {
            let (dimensions, _) = clauses(&f.equation, None, None);
            let zero = datamodel::Equation::Scalar("0".to_string());
            (Kind::Value, (dimensions, clauses(&zero, None, None).1))
        }
        datamodel::Variable::Flow(f) => {
            let initial = f.compat.active_initial.as_deref();
            (Kind::Value, clauses(&f.equation, f.gf.as_ref(), initial))
        }
        datamodel::Variable::Aux(a) => {
            let initial = a.compat.active_initial.as_deref();
            (Kind::Value, clauses(&a.equation, a.gf.as_ref(), initial))
        }
        datamodel::Variable::Module(module) => {
            let connection = |r: &datamodel::ModuleReference| Connection {
                source: r.src.clone(),
                port: r.dst.clone(),
            };
            let kind = Kind::Module {
                model: module.model_name.clone(),
                inputs: module.references.iter().map(connection).collect(),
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
        not_run: not_run(m, v),
    }
}

/// What a flow of a model says of itself.
fn flow<'a>(m: &'a datamodel::Model, name: &str) -> Option<&'a datamodel::Compat> {
    match m.get_variable(name) {
        Some(datamodel::Variable::Flow(f)) => Some(&f.compat),
        _ => None,
    }
}

/// A conveyor of a model with what its flows say of themselves.
fn conveyor(m: &datamodel::Model, s: &datamodel::Stock, c: &datamodel::Conveyor) -> Conveyor {
    let flow = |name: &str| flow(m, name);
    let inflow = |name: &String| Inflow {
        flow: name.clone(),
        spread: match flow(name).and_then(|f| f.spreadflow.as_ref()) {
            None | Some(SpreadFlow::Beginning) => Spread::Entry,
            Some(SpreadFlow::Even) => Spread::Even,
            Some(SpreadFlow::Dest) => Spread::Content,
            Some(SpreadFlow::Dist(by)) => Spread::Table(by.clone()),
            Some(SpreadFlow::Source) => Spread::Source,
        },
    };
    let leak = |l: &datamodel::Leakage| Leak {
        fraction: l.fraction.clone(),
        zone: [l.zone_start.clone(), l.zone_end.clone()],
        is_whole: l.integers,
    };
    let outflow = |name: &String| Outflow {
        flow: name.clone(),
        leak: flow(name).and_then(|f| f.leakage.as_ref()).map(leak),
    };
    Conveyor {
        inflows: s.inflows.iter().map(inflow).collect(),
        outflows: s.outflows.iter().map(outflow).collect(),
        transit_time: c.transit_time.clone(),
        capacity: c.capacity.clone(),
        inflow_limit: c.inflow_limit.clone(),
        sample: c.sample.clone(),
        arrest: c.arrest.clone(),
        is_discrete: c.discrete,
        is_exponential: c.exponential_leak,
        ignores_earlier: c.ignore_earlier_zone_losses,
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
