// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project in a few lines of text, for tests.
//!
//! - `x[D] = equation`, `x[a] = equation` or `x[D.a] = equation` for one
//!   element, `stock s = start + in - out`
//! - `conveyor s = start + in - out - lost! | len 4 | capacity 9`, and
//!   `| limit`, `| sample`, `| arrest`, `| discrete`, `| exponential` and
//!   `| ignore`; `!` marks a leak, `lost!0.5..1` one on that part of it,
//!   `lost!whole` one of whole units and `lost!(0.2)` one with a fraction of its
//!   own; `in@even`, `in@content`, `in@source` and `in@table` say where what
//!   flows in is put. An outflow with no line of its own has no equation
//! - `init x = equation`, for what holds as the run starts;
//!   `x = (0,1) (2,5) of equation`, looked up in those points
//! - `table t = (0,1) (2,5)`, `table t[a] = (0,1)` for one element
//! - `dim D = a b c`, `dim N = 3`, `dim P = 2 of N`, `map D -> E: a=x b=y`
//! - `model name`, `model f(x, y) = output` for a function, whose variables
//!   follow; `module m = name port<-source ..`
//! - `run 0 to 4 by 0.5 rk4 save 1`
//! - `~ widget/year` at the end of a variable's line, for its units;
//!   `unit km = 1000 m | kms, kilometer` and `clock year`, for a unit that is
//!   declared and the units of time

use crate::project::{
    At, Call, Clause, Connection, Conveyor, Inflow, Kind, Leak, Model, Outflow, Project, Spread,
    UnitDefinition, Variable,
};
use crate::run::{Method, Specs};
use crate::table::{Mode, Table};
use simlin_base::datamodel::{Dimension, DimensionElements, DimensionMapping};

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

fn strings(s: &str, at: char) -> Vec<String> {
    s.split(at)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn read(text: &str) -> (Project, Specs) {
    let model = |name: &str, call| Model {
        name: name.to_string(),
        call,
        variables: Vec::new(),
    };
    let mut project = Project {
        main: "main".into(),
        dimensions: Vec::new(),
        units: Vec::new(),
        time_units: None,
        models: vec![model("main", None)],
    };
    let mut specs = Specs {
        start: 0.0,
        stop: 2.0,
        dt: 1.0,
        save: 1.0,
        method: Method::Euler,
    };
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
        let variables =
            |p: &'_ mut Project| std::mem::take(&mut p.models.last_mut().unwrap().variables);
        match first {
            "run" => specs = clock(&words(rest)),
            "dim" => project.dimensions.push(dimension(rest)),
            "unit" => project.units.push(unit(rest)),
            "clock" => project.time_units = Some(rest.to_string()),
            "map" => {
                let (from, rest) = rest.split_once(" -> ").unwrap();
                let (target, pairs) = rest.split_once(':').unwrap_or((rest, ""));
                let pair = |p: &str| {
                    p.split_once('=')
                        .map(|(a, b)| (a.to_string(), b.to_string()))
                        .unwrap()
                };
                let map = DimensionMapping {
                    target: target.to_string(),
                    element_map: words(pairs).into_iter().map(pair).collect(),
                };
                project
                    .dimensions
                    .iter_mut()
                    .find(|d| d.name == from)
                    .unwrap()
                    .mappings
                    .push(map);
            }
            "model" => {
                let call = rest.split_once('(').map(|(_, call)| {
                    let (parameters, output) = call.split_once(") = ").unwrap();
                    Call {
                        parameters: strings(parameters, ','),
                        output: output.to_string(),
                    }
                });
                project
                    .models
                    .push(model(rest.split('(').next().unwrap().trim(), call));
            }
            "module" => {
                let w = words(rest);
                let connection = |w: &&str| {
                    let (port, source) = w.split_once("<-").unwrap();
                    Connection {
                        source: source.to_string(),
                        port: format!("{}.{port}", rest.split(' ').next().unwrap()),
                    }
                };
                let kind = Kind::Module {
                    model: w[2].to_string(),
                    inputs: w[3..].iter().map(connection).collect(),
                };
                let module = Variable {
                    name: w[0].to_string(),
                    kind,
                    dimensions: Vec::new(),
                    units: None,
                    clauses: Vec::new(),
                    not_run: None,
                };
                project.models.last_mut().unwrap().variables.push(module);
            }
            _ => {
                let kind = if ["stock", "conveyor", "table", "init"].contains(&first) {
                    first
                } else {
                    ""
                };
                let line = if kind.is_empty() { line } else { rest };
                let mut all = variables(&mut project);
                variable(&project.dimensions, &mut all, kind, line);
                project.models.last_mut().unwrap().variables = all;
            }
        }
    }
    for model in &mut project.models {
        let mut missing: Vec<Variable> = Vec::new();
        for v in &model.variables {
            let Kind::Conveyor(c) = &v.kind else { continue };
            for flow in c.outflows.iter().map(|o| &o.flow) {
                let is_there = |v: &Variable| v.name == *flow;
                if !model.variables.iter().chain(&missing).any(is_there) {
                    missing.push(Variable {
                        name: flow.clone(),
                        kind: Kind::Value,
                        clauses: Vec::new(),
                        ..v.clone()
                    });
                }
            }
        }
        model.variables.extend(missing);
    }
    (project, specs)
}

/// A conveyor by its flows, each with its sign, and its options.
fn conveyor(signs: &[&str], options: &str) -> Conveyor {
    let mut c = Conveyor::default();
    for sign_and_flow in signs.chunks(2) {
        if sign_and_flow[0] == "+" {
            let (flow, at) = sign_and_flow[1]
                .split_once('@')
                .unwrap_or((sign_and_flow[1], ""));
            let spread = match at {
                "" => Spread::Entry,
                "even" => Spread::Even,
                "content" => Spread::Content,
                "source" => Spread::Source,
                table => Spread::Table(table.to_string()),
            };
            let flow = flow.to_string();
            c.inflows.push(Inflow { flow, spread });
            continue;
        }
        let mut parts = sign_and_flow[1].split('!');
        let flow = parts.next().unwrap().to_string();
        let mut leak = sign_and_flow[1].contains('!').then(Leak::default);
        for part in parts.filter(|p| !p.is_empty()) {
            let leak = leak.as_mut().unwrap();
            if part == "whole" {
                leak.is_whole = true;
            } else if let Some((from, to)) = part.split_once("..") {
                leak.zone = [from, to].map(|n| Some(n.to_string()));
            } else {
                leak.fraction = Some(part.to_string());
            }
        }
        c.outflows.push(Outflow { flow, leak });
    }
    for option in options.split('|').map(str::trim).filter(|o| !o.is_empty()) {
        let (what, value) = option.split_once(' ').unwrap_or((option, ""));
        let value = value.to_string();
        match what {
            "len" => c.transit_time = value,
            "capacity" => c.capacity = Some(value),
            "limit" => c.inflow_limit = Some(value),
            "sample" => c.sample = Some(value),
            "arrest" => c.arrest = Some(value),
            "discrete" => c.is_discrete = true,
            "exponential" => c.is_exponential = true,
            "ignore" => c.ignores_earlier = true,
            other => panic!("no conveyor has a '{other}'"),
        }
    }
    c
}

fn clock(w: &[&str]) -> Specs {
    let n = |s: &str| s.parse::<f64>().unwrap();
    let mut specs = Specs {
        start: n(w[0]),
        stop: n(w[2]),
        dt: n(w[4]),
        save: n(w[4]),
        method: Method::Euler,
    };
    for (i, word) in w.iter().enumerate().skip(5) {
        match *word {
            "rk2" => specs.method = Method::RungeKutta2,
            "rk4" => specs.method = Method::RungeKutta4,
            "save" => specs.save = n(w[i + 1]),
            _ => {}
        }
    }
    specs
}

fn dimension(line: &str) -> Dimension {
    let (name, rest) = line.split_once(" = ").unwrap();
    let (elements, parent) = rest
        .split_once(" of ")
        .map_or((rest, None), |(e, p)| (e, Some(p.to_string())));
    let elements = match elements.trim().parse() {
        Ok(n) => DimensionElements::Indexed(n),
        Err(_) => DimensionElements::Named(strings(elements, ' ')),
    };
    Dimension {
        name: name.to_string(),
        elements,
        mappings: Vec::new(),
        parent,
    }
}

fn unit(line: &str) -> UnitDefinition {
    let (line, aliases) = line.split_once('|').unwrap_or((line, ""));
    let (name, equation) = line
        .split_once('=')
        .map_or((line, None), |(n, e)| (n, Some(e.trim().to_string())));
    UnitDefinition {
        name: name.trim().to_string(),
        equation,
        aliases: strings(aliases, ','),
    }
}

/// Points in brackets at the start of a text, and what comes after them.
fn points(text: &str) -> Option<(Table, &str)> {
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut rest = text.trim();
    while let Some((x, after)) = rest.strip_prefix('(').and_then(|r| r.split_once(',')) {
        let Ok(x) = x.parse() else { break };
        let (y, after) = after.split_once(')')?;
        points.push((x, y.trim().parse().ok()?));
        rest = after.trim();
    }
    let (x, y): (Vec<f64>, Vec<f64>) = points.into_iter().unzip();
    (!x.is_empty()).then_some((
        Table {
            x,
            y,
            mode: Mode::Interpolate,
        },
        rest.strip_prefix("of ").unwrap_or(rest),
    ))
}

fn variable(dims: &[Dimension], all: &mut Vec<Variable>, kind: &str, line: &str) {
    let (line, units) = line
        .split_once(" ~ ")
        .map_or((line, None), |(l, u)| (l, Some(u.to_string())));
    let (left, right) = line
        .split_once(" = ")
        .unwrap_or_else(|| panic!("no equation in '{line}'"));
    let (name, subscripts) = left
        .split_once('[')
        .map_or((left.trim(), ""), |(n, s)| (n, s.trim_end_matches(']')));
    let named = strings(subscripts, ',');
    // One over `Nosuch` is over a dimension that nobody declared.
    let whole = named
        .iter()
        .all(|s| s == "Nosuch" || dims.iter().any(|d| d.name == *s));
    let at = if whole {
        At::Rest
    } else {
        let element = |n: &String| n.rsplit('.').next().unwrap().to_string();
        At::Element(named.iter().map(element).collect::<Vec<_>>().join(","))
    };
    if kind == "init" {
        let v = all.iter_mut().find(|v| v.name == name).unwrap();
        let clause = v.clauses.iter_mut().find(|c| c.at == at);
        let clause = clause.unwrap_or_else(|| panic!("no equation for '{left}' before its init"));
        return clause.initial = Some(right.to_string());
    }
    let (right, options) = match right.split_once('|') {
        Some((right, options)) if kind == "conveyor" => (right, options),
        _ => (right, ""),
    };
    let (mut equation, mut flows) = (right.to_string(), (Vec::new(), Vec::new()));
    let mut conveys = None;
    if ["stock", "conveyor"].contains(&kind) {
        let mut w = words(right).into_iter();
        let start: Vec<&str> = w.by_ref().take_while(|w| *w != "+" && *w != "-").collect();
        equation = start.join(" ");
        let signs = words(&right[right.find(&equation).unwrap() + equation.len()..]);
        conveys = (kind == "conveyor").then(|| conveyor(&signs, options));
        for sign_and_flow in signs.chunks(2) {
            let side = if sign_and_flow[0] == "+" {
                &mut flows.0
            } else {
                &mut flows.1
            };
            side.push(sign_and_flow[1].to_string());
        }
    }
    let (table, equation) = match points(&equation) {
        Some((table, rest)) => (Some(table), rest.to_string()),
        None => (None, equation),
    };
    let equation = Some(equation).filter(|e| !e.is_empty());
    let clause = Clause {
        at,
        equation,
        initial: None,
        table,
    };
    if let Some(v) = all.iter_mut().find(|v| v.name == name) {
        return v.clauses.push(clause);
    }
    // The dimensions of one that is written element by element are those said,
    // or the first that have its first element.
    let of = |e: &String| {
        if let Some((dim, _)) = e.split_once('.') {
            return dim.to_string();
        }
        dims.iter()
            .find(|d| matches!(&d.elements, DimensionElements::Named(v) if v.contains(e)))
            .unwrap()
            .name
            .clone()
    };
    let dimensions = if whole {
        named
    } else {
        named.iter().map(of).collect()
    };
    let kind = if let Some(c) = conveys {
        Kind::Conveyor(Box::new(c))
    } else if kind == "stock" {
        Kind::Stock {
            inflows: flows.0,
            outflows: flows.1,
        }
    } else {
        Kind::Value
    };
    all.push(Variable {
        name: name.to_string(),
        kind,
        dimensions,
        units,
        clauses: vec![clause],
        not_run: None,
    });
}
