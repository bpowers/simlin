// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The functions that are models: smooths, delays and their like, as the
//! equations they stand for.

use crate::project::{At, Call, Clause, Kind, Model, Variable};

/// A stock's or a value's name, its equation, its inflows and its outflows; a
/// stock is one that has flows.
type Row = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);
/// A function's name, its parameters, and its variables, the one named `output`
/// its value. A parameter that a call leaves out keeps the equation it has
/// here.
type Entry = (&'static str, &'static [&'static str], &'static [Row]);

const INPUT: Row = ("input", "0", &[], &[]);
const DELAY_TIME: Row = ("delay_time", "1", &[], &[]);
const INITIAL_VALUE: Row = ("initial_value", "nan", &[], &[]);
/// Where the stocks of a smooth or a delay start.
const START: &str = "if ismoduleinput(initial_value) then initial_value else input";

const LIBRARY: &[Entry] = &[
    (
        "trend",
        &["input", "delay_time", "initial_value"],
        &[
            INPUT,
            DELAY_TIME,
            INITIAL_VALUE,
            ("flow", "(input - stock)/delay_time", &[], &[]),
            (
                "stock",
                "if ismoduleinput(initial_value) then input / (1 + delay_time * initial_value) else input",
                &["flow"],
                &[],
            ),
            (
                "output",
                "safediv(input - stock, abs(stock)*delay_time)",
                &[],
                &[],
            ),
        ],
    ),
    (
        "forcst",
        &["input", "average_time", "horizon"],
        &[
            INPUT,
            ("average_time", "1", &[], &[]),
            ("horizon", "0", &[], &[]),
            ("change", "(input - average)/average_time", &[], &[]),
            ("average", "input", &["change"], &[]),
            (
                "output",
                "input * (1 + safediv(input - average, average_time * average) * horizon)",
                &[],
                &[],
            ),
        ],
    ),
    (
        "npv",
        &["stream", "discount_rate", "initial_value", "factor"],
        &[
            ("stream", "0", &[], &[]),
            ("discount_rate", "0", &[], &[]),
            ("initial_value", "0", &[], &[]),
            ("factor", "1", &[], &[]),
            (
                "inflow",
                "stream * factor * (1 + discount_rate * time_step) ^ ((initial_time - time) / time_step)",
                &[],
                &[],
            ),
            ("stock", "initial_value", &["inflow"], &[]),
            ("output", "stock + inflow * time_step", &[], &[]),
        ],
    ),
];

fn variable(name: &str, equation: &str, inflows: &[&str], outflows: &[&str]) -> Variable {
    let owned = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let kind = if inflows.is_empty() && outflows.is_empty() {
        Kind::Value
    } else {
        Kind::Stock {
            inflows: owned(inflows),
            outflows: owned(outflows),
        }
    };
    let clause = Clause {
        at: At::Rest,
        equation: Some(equation.to_string()),
        initial: None,
        table: None,
    };
    Variable {
        name: name.to_string(),
        kind,
        dimensions: Vec::new(),
        clauses: vec![clause],
    }
}

fn model(name: &str, parameters: &[&str], output: &str, variables: Vec<Variable>) -> Model {
    let parameters = parameters.iter().map(|p| p.to_string()).collect();
    Model {
        name: name.to_string(),
        call: Some(Call {
            parameters,
            output: output.to_string(),
        }),
        variables,
    }
}

/// The most stocks a smooth or a delay may have one after another.
pub const MOST_ORDER: u32 = 1000;

/// The model of a function, if it is one of these: `trend` and its like, or
/// `smth` or `delay` with the order after it.
pub fn function(name: &str) -> Option<Model> {
    if let Some((_, parameters, rows)) = LIBRARY.iter().find(|entry| entry.0 == name) {
        let variables = rows.iter().map(|r| variable(r.0, r.1, r.2, r.3)).collect();
        return Some(model(name, parameters, "output", variables));
    }
    let order = |prefix: &str| {
        name.strip_prefix(prefix)?
            .parse()
            .ok()
            .filter(|n| (1..=MOST_ORDER).contains(n))
    };
    order("smth")
        .map(|n| smooth(name, n))
        .or_else(|| order("delay").map(|n| delay(name, n)))
}

/// Stocks one after another, each closing on the one before it over its share
/// of the time.
fn smooth(name: &str, order: u32) -> Model {
    let rows = [INPUT, DELAY_TIME, INITIAL_VALUE];
    let mut variables: Vec<Variable> = rows.iter().map(|r| variable(r.0, r.1, r.2, r.3)).collect();
    for k in 1..=order {
        let (flow, stock) = (format!("flow_{k}"), format!("stock_{k}"));
        let before = if k == 1 {
            "input".to_string()
        } else {
            format!("stock_{}", k - 1)
        };
        variables.push(variable(
            &flow,
            &format!("({before} - {stock})/(delay_time/{order})"),
            &[],
            &[],
        ));
        variables.push(variable(&stock, START, &[&flow], &[]));
    }
    model(
        name,
        &["input", "delay_time", "initial_value"],
        &format!("stock_{order}"),
        variables,
    )
}

/// Stocks one after another, each emptying into the next over its share of the
/// time.
fn delay(name: &str, order: u32) -> Model {
    let rows = [INPUT, DELAY_TIME, INITIAL_VALUE];
    let mut variables: Vec<Variable> = rows.iter().map(|r| variable(r.0, r.1, r.2, r.3)).collect();
    for k in 1..=order {
        let (flow, stock) = (format!("flow_{k}"), format!("stock_{k}"));
        let before = if k == 1 {
            "input".to_string()
        } else {
            format!("flow_{}", k - 1)
        };
        variables.push(variable(
            &flow,
            &format!("{stock}/(delay_time/{order})"),
            &[],
            &[],
        ));
        variables.push(variable(
            &stock,
            &format!("({START}) * (delay_time/{order})"),
            &[&before],
            &[&flow],
        ));
    }
    model(
        name,
        &["input", "delay_time", "initial_value"],
        &format!("flow_{order}"),
        variables,
    )
}
