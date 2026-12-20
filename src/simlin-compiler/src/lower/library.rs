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
        units: None,
        clauses: vec![clause],
        not_run: None,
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

/// The parameters that a call may leave out: what a function starts from, and what
/// `NPV` multiplies by. No value that another could have by itself is one that a
/// person meant.
const MAY_BE_LEFT_OUT: [&str; 2] = ["initial_value", "factor"];

/// The fewest arguments that a function of these takes, given its parameters.
pub fn fewest<'a>(parameters: impl IntoIterator<Item = &'a str>) -> usize {
    let is_needed = |p: &&str| !MAY_BE_LEFT_OUT.contains(p);
    parameters.into_iter().take_while(is_needed).count()
}

/// Each function with the fewest and the most arguments that a call may have.
#[cfg(test)]
pub fn functions() -> Vec<(String, (usize, usize))> {
    let own = LIBRARY.iter().map(|entry| entry.0);
    let all = own.chain(["smth1", "smth3", "delay1", "delay3"]);
    let takes = |name: &str| {
        let call = function(name).and_then(|model| model.call);
        let parameters = call.expect("it is called").parameters;
        let fewest = fewest(parameters.iter().map(|p| &p[..]));
        (name.to_string(), (fewest, parameters.len()))
    };
    all.map(takes).collect()
}

/// The model of a function, if it is one of these: `trend` and its like, or
/// `smth`, `delay` or `delayn` with the order after it.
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
        .or_else(|| order("delayn").map(|n| delay_n(name, n)))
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

/// `DELAYN`, Vensim's `DELAY N`: a delay of `order` stocks, or of as many as there
/// are time steps in the delay time as the run starts, so that none empties in
/// less than a step.
///
/// That is Vensim's: in its run of test/test-models/tests/delay_pipeline an order
/// of 3 over two and a half steps gives what one of 2 does, and over three steps
/// what 3 does. The run does not show that it cuts and never rounds, which is
/// taken from what the rule is for, nor what becomes of the order when the time
/// changes. Of a `SMOOTH N`, a `DELAY3` and a call in a model of Stella's none
/// shows a stage shorter than a step, and the first two are as written:
/// unverified.
///
/// The last stock is the output of any number of them. The input goes in where
/// there are that many to go, and those before it stay empty.
fn delay_n(name: &str, order: u32) -> Model {
    let rows = [INPUT, DELAY_TIME, INITIAL_VALUE];
    let mut variables: Vec<Variable> = rows.iter().map(|r| variable(r.0, r.1, r.2, r.3)).collect();
    // A quotient that is a whole number but for its last bit is that number.
    let steps = "int(delay_time/time_step + 0.000001)";
    // It is the 1 there that says how many has no units, and so that the delay
    // time has those of the time step.
    let one = "time_step/time_step";
    let stages = format!("init(max({one}, min({order}, {steps})))");
    variables.push(variable("stages", &stages, &[], &[]));
    variables.push(variable("out_0", "0", &[], &[]));
    for k in 1..=order {
        let (into, stock, out) = (
            format!("into_{k}"),
            format!("stock_{k}"),
            format!("out_{k}"),
        );
        let before = format!("out_{}", k - 1);
        let first = format!("{k} = {order} + 1 - stages");
        variables.push(variable(
            &into,
            &format!("if {first} then input else {before}"),
            &[],
            &[],
        ));
        variables.push(variable(
            &out,
            &format!("{stock}/(delay_time/stages)"),
            &[],
            &[],
        ));
        let start =
            format!("if {k} < {order} + 1 - stages then 0 else ({START}) * (delay_time/stages)");
        variables.push(variable(&stock, &start, &[&into], &[&out]));
    }
    model(
        name,
        &["input", "delay_time", "initial_value"],
        &format!("out_{order}"),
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
