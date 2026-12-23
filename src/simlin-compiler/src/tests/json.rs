// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The random models as project files, for what runs them as a person would:
//! `src/engine/tests/generated.test.ts` holds generated code to the interpreter by
//! them, which takes a host that can run WebAssembly.

use super::many_conveyors::Maker;
use super::*;
use crate::project::{At, Clause, Conveyor, Kind, Model, Outflow, Project, Spread, Variable};
use crate::run::Method;
use crate::table::Mode;
use simlin_base::datamodel::DimensionElements;

/// How many there are, of any kind and of those that are around conveyors.
const MODELS: u64 = 10_000;
const AROUND_CONVEYORS: u64 = 2_000;

/// A text in JSON. Names and equations here are of plain letters, which Rust writes as
/// JSON does.
fn quoted(s: &str) -> String {
    assert!(s.is_ascii());
    format!("{s:?}")
}

fn list(all: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", all.into_iter().collect::<Vec<_>>().join(","))
}

fn texts(all: &[String]) -> String {
    list(all.iter().map(|s| quoted(s)))
}

/// Something that a variable has beside its equation, if it has any of it.
fn compat(all: Vec<String>) -> String {
    if all.is_empty() {
        String::new()
    } else {
        format!(r#","compat":{{{}}}"#, all.join(","))
    }
}

/// What a clause says, the equation by the name that it has where it is, with what
/// else its variable has.
fn clause(name: &str, c: &Clause, mut others: Vec<String>) -> String {
    let equation = c.equation.as_deref().unwrap_or_default();
    let initial = c.initial.as_deref();
    others.extend(initial.map(|text| format!(r#""activeInitial":{}"#, quoted(text))));
    let table = c.table.as_ref().map_or(String::new(), |t| {
        assert!(t.mode == Mode::Interpolate, "none has another");
        let points = t.x.iter().zip(&t.y).map(|(x, y)| format!("[{x},{y}]"));
        let points = list(points);
        format!(r#","graphicalFunction":{{"points":{points},"kind":"continuous"}}"#)
    });
    format!("{name}:{}{table}{}", quoted(equation), compat(others))
}

/// What a conveyor has beside its flows.
fn conveyor(c: &Conveyor) -> String {
    let texts = [
        ("transitTime", Some(&c.transit_time)),
        ("capacity", c.capacity.as_ref()),
        ("inflowLimit", c.inflow_limit.as_ref()),
        ("sample", c.sample.as_ref()),
        ("arrest", c.arrest.as_ref()),
    ];
    let texts = texts
        .into_iter()
        .filter_map(|(name, text)| Some(format!("{name:?}:{}", quoted(text?))));
    let marks = [
        ("discrete", c.is_discrete),
        ("exponentialLeak", c.is_exponential),
        ("ignoreEarlierZoneLosses", c.ignores_earlier),
    ];
    let marks = marks.into_iter().map(|(name, is)| format!("{name:?}:{is}"));
    let all: Vec<String> = texts.chain(marks).collect();
    format!(r#""conveyor":{{{}}}"#, all.join(","))
}

/// What a flow says of the conveyor that it leaks from and of the one that it flows
/// into, if either is one.
fn marks(m: &Model, flow: &str) -> Vec<String> {
    let conveyors = m.variables.iter().filter_map(|v| match &v.kind {
        Kind::Conveyor(c) => Some(c),
        _ => None,
    });
    let mut all = Vec::new();
    for c in conveyors {
        let is_it = |o: &&Outflow| o.flow == flow;
        if let Some(leak) = c.outflows.iter().find(is_it).and_then(|o| o.leak.as_ref()) {
            let texts = [
                ("fraction", &leak.fraction),
                ("zoneStart", &leak.zone[0]),
                ("zoneEnd", &leak.zone[1]),
            ];
            let texts = texts
                .into_iter()
                .filter_map(|(name, text)| Some(format!("{name:?}:{},", quoted(text.as_ref()?))));
            let (texts, is_whole) = (texts.collect::<String>(), leak.is_whole);
            all.push(format!(r#""leakage":{{{texts}"integers":{is_whole}}}"#));
        }
        for i in c.inflows.iter().filter(|i| i.flow == flow) {
            let (how, table) = match &i.spread {
                Spread::Entry => ("beginning", String::new()),
                Spread::Even => ("even", String::new()),
                Spread::Content => ("dest", String::new()),
                Spread::Source => ("source", String::new()),
                Spread::Table(t) => ("dist", format!(r#","distribution":{}"#, quoted(t))),
            };
            all.push(format!(r#""spreadflow":{{"type":"{how}"{table}}}"#));
        }
    }
    all
}

fn variable(m: &Model, v: &Variable) -> String {
    let mut others = marks(m, &v.name);
    let (own, equation) = match &v.kind {
        Kind::Value => (String::new(), r#""equation""#),
        Kind::Stock { .. } | Kind::Conveyor(_) => {
            if let Kind::Conveyor(c) = &v.kind {
                others.push(conveyor(c));
            }
            let flows = v.kind.flows().unwrap();
            let [inflows, outflows] = flows.map(|f| list(f.into_iter().map(quoted)));
            let flows = format!(r#""inflows":{inflows},"outflows":{outflows},"#);
            (flows, r#""initialEquation""#)
        }
        Kind::Module { model, inputs } => {
            let references = inputs.iter().map(|i| {
                let [source, port] = [&i.source, &i.port].map(|s| quoted(s));
                format!(r#"{{"src":{source},"dst":{port}}}"#)
            });
            let (name, model, references) = (quoted(&v.name), quoted(model), list(references));
            return format!(r#"{{"name":{name},"modelName":{model},"references":{references}}}"#);
        }
    };
    let name = quoted(&v.name);
    let is_rest = |c: &Clause| c.at == At::Rest;
    let none = Clause {
        at: At::Rest,
        equation: None,
        initial: None,
        table: None,
    };
    let equation = match &v.clauses[..] {
        [] if v.dimensions.is_empty() => clause(equation, &none, others),
        [one] if v.dimensions.is_empty() => clause(equation, one, others),
        all => {
            let rest = all.iter().find(|c| is_rest(c));
            let rest = rest.or(all.is_empty().then_some(&none));
            let rest = rest.map_or(String::new(), |c| {
                format!(",{}", clause(r#""equation""#, c, Vec::new()))
            });
            let elements = all.iter().filter_map(|c| match &c.at {
                At::Element(at) => {
                    let equation = clause(r#""equation""#, c, Vec::new());
                    Some(format!(r#"{{"subscript":{},{equation}}}"#, quoted(at)))
                }
                At::Rest => None,
            });
            let elements = elements.collect::<Vec<_>>();
            let elements = if elements.is_empty() {
                String::new()
            } else {
                format!(r#","elements":{}"#, list(elements))
            };
            let (dimensions, others) = (texts(&v.dimensions), compat(others));
            format!(r#""arrayedEquation":{{"dimensions":{dimensions}{rest}{elements}}}{others}"#)
        }
    };
    format!(r#"{{"name":{name},{own}{equation}}}"#)
}

fn model(m: &Model) -> String {
    let of = |pick: &dyn Fn(&Variable) -> bool| {
        list(
            m.variables
                .iter()
                .filter(|v| pick(v))
                .map(|v| variable(m, v)),
        )
    };
    let is_stock = |v: &Variable| v.kind.flows().is_some();
    // Only a flow can say something of a conveyor.
    let is_flow = |v: &Variable| v.kind == Kind::Value && !marks(m, &v.name).is_empty();
    let call = m.call.as_ref().map_or(String::new(), |call| {
        let (parameters, output) = (texts(&call.parameters), quoted(&call.output));
        format!(r#","macroSpec":{{"parameters":{parameters},"primaryOutput":{output}}}"#)
    });
    format!(
        r#"{{"name":{},"stocks":{},"flows":{},"auxiliaries":{},"modules":{}{call}}}"#,
        quoted(&m.name),
        of(&is_stock),
        of(&is_flow),
        of(&|v| v.kind == Kind::Value && !is_flow(v)),
        of(&|v| matches!(v.kind, Kind::Module { .. })),
    )
}

/// A project as a file of Simlin's own (`simlin_formats::json`).
fn project(project: &Project, specs: &Specs) -> String {
    let dimensions = project.dimensions.iter().map(|d| {
        let elements = match &d.elements {
            DimensionElements::Indexed(n) => format!(r#""size":{n}"#),
            DimensionElements::Named(names) => format!(r#""elements":{}"#, texts(names)),
        };
        let parent = d
            .parent
            .as_deref()
            .map(|p| format!(r#","parent":{}"#, quoted(p)));
        let parent = parent.unwrap_or_default();
        let maps = d.mappings.iter().map(|m| {
            let pair = |(source, target): &(String, String)| {
                format!(
                    r#"{{"source":{},"target":{}}}"#,
                    quoted(source),
                    quoted(target)
                )
            };
            let pairs = list(m.element_map.iter().map(pair));
            format!(r#"{{"target":{},"elementMap":{pairs}}}"#, quoted(&m.target))
        });
        let maps = list(maps);
        format!(
            r#"{{"name":{},{elements}{parent},"mappings":{maps}}}"#,
            quoted(&d.name)
        )
    });
    let method = match specs.method {
        Method::Euler => "euler",
        Method::RungeKutta2 => "rk2",
        Method::RungeKutta4 => "rk4",
    };
    format!(
        r#"{{"name":"random","simSpecs":{{"startTime":{},"endTime":{},"dt":"{}","saveStep":{},"method":"{method}"}},"dimensions":{},"models":{}}}"#,
        specs.start,
        specs.stop,
        specs.dt,
        specs.save,
        list(dimensions),
        list(project.models.iter().map(model)),
    )
}

/// Writes them to a file, each on a line.
#[test]
#[ignore = "for a gate of src/engine, which reads what it writes"]
fn write_random_models() {
    let of = |text: String| {
        let (model, specs) = text::read(&text);
        project(&model, &specs) + "\n"
    };
    let any = (1..=MODELS).map(written_out::arrays);
    let around_conveyors = (1..=AROUND_CONVEYORS).map(|seed| Maker::model(seed, false, true));
    let all: String = any.chain(around_conveyors).map(of).collect();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target");
    std::fs::write(format!("{dir}/random-models.jsonl"), all).unwrap();
}
