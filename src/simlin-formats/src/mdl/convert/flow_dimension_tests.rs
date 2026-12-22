// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A stock may be over other dimensions than the flow in its rate: part of
//! the flow's, or another dimension of the same elements, as Vensim has
//! `Categories[Cats] = INTEG(Switching In[Cats] - ..., ...)` for a flow
//! declared `Switching In[dummy]`
//! (`test/test-models/tests/subscript_switching/output.tab`). The flow is the
//! stock's own only where the engine reads the two over the same elements;
//! elsewhere the stock takes a net flow, which reads the flow element by
//! element.

use super::except_tests::{CONTROL, values};
use crate::mdl::parse_mdl;
use simlin_base::datamodel::Variable;

/// Each row: the model, where its stock `s` is after a step of one, and the
/// flow the stock names.
type Row = (&'static str, &'static [(&'static str, f64)], &'static str);
const ROWS: &[Row] = &[
    // Part of the flow's dimension.
    (
        "A: x, y, z ~~|\nB: x, z ~~|\nf[A] = 1, 2, 3 ~~|\ns[B] = INTEG(f[B], 0) ~~|\n",
        &[("x", 1.0), ("z", 3.0)],
        "s_net_flow",
    ),
    // One axis of two, and an outflow.
    (
        "A: x, y, z ~~|\nB: x, z ~~|\nC: p, q ~~|\nf[C, A] = 1, 2, 3; 4, 5, 6; ~~|\n\
         s[C, B] = INTEG(-f[C, B], 0) ~~|\n",
        &[("p,x", -1.0), ("p,z", -3.0), ("q,x", -4.0), ("q,z", -6.0)],
        "s_net_flow",
    ),
    // Another dimension of the same elements, in one order or another.
    (
        "A: x, y ~~|\nB: x, y ~~|\nf[B] = 1, 2 ~~|\ns[A] = INTEG(f[A], 0) ~~|\n",
        &[("x", 1.0), ("y", 2.0)],
        "f",
    ),
    (
        "A: x, y ~~|\nB: y, x ~~|\nf[B] = 1, 2 ~~|\ns[A] = INTEG(f[A], 0) ~~|\n",
        &[("x", 2.0), ("y", 1.0)],
        "f",
    ),
    // The same dimension, by equations that together define all of it.
    (
        "A: x, y, z ~~|\nB: x, y ~~|\nf[A] = 1, 2, 3 ~~|\ns[B] = INTEG(f[B], 0) ~~|\n\
         s[z] = INTEG(f[z], 0) ~~|\n",
        &[("x", 1.0), ("y", 2.0), ("z", 3.0)],
        "f",
    ),
    // The same dimensions in another order, and one mapped to the other's:
    // the engine reads these as one.
    (
        "A: x, y ~~|\nB: p, q ~~|\nf[A, B] = 1, 2; 3, 4; ~~|\ns[B, A] = INTEG(f[A, B], 0) ~~|\n",
        &[("p,x", 1.0), ("p,y", 3.0), ("q,x", 2.0), ("q,y", 4.0)],
        "f",
    ),
    (
        "A <-> B ~~|\nB: x, y ~~|\nf[B] = 1, 2 ~~|\ns[A] = INTEG(f[A], 0) ~~|\n",
        &[("x", 1.0), ("y", 2.0)],
        "f",
    ),
    (
        "A: a1, a2 -> B ~~|\nB: b1, b2 ~~|\nf[B] = 1, 2 ~~|\ns[A] = INTEG(f[A], 0) ~~|\n",
        &[("a1", 1.0), ("a2", 2.0)],
        "f",
    ),
    (
        "A: a1, a2 -> B ~~|\nB: b1, b2 ~~|\nf[A] = 1, 2 ~~|\ns[B] = INTEG(f[A], 0) ~~|\n",
        &[("b1", 1.0), ("b2", 2.0)],
        "f",
    ),
    // Part of the stock's dimensions: the flow runs into every element of the
    // rest.
    (
        "A: x, y ~~|\nB: p, q ~~|\nf[A] = 1, 2 ~~|\ns[A, B] = INTEG(f[A], 0) ~~|\n",
        &[("x,p", 1.0), ("x,q", 1.0), ("y,p", 2.0), ("y,q", 2.0)],
        "f",
    ),
    // The two dimensions share an element, and the mapping pairs it with
    // another: the flow that runs into `o2` is `f[o1]`, and this one is not it.
    (
        "Old: o2, o3 ~~|\nYoung: o1, o2 -> Old ~~|\nf[Young] = 1, 2 ~~|\n\
         s[o2] = INTEG(f[o2], 0) ~~|\ns[o3] = INTEG(f[o2], 0) ~~|\n",
        &[("o2", 2.0), ("o3", 2.0)],
        "s_net_flow",
    ),
    // Two dimensions of the same elements, where the engine gives an axis of the flow
    // another of the stock's than the file does, or the same one.
    (
        "A: x, y ~~|\nB: x, y ~~|\nC: x, y ~~|\nf[B, A] = 1, 2; 3, 4; ~~|\n\
         s[A, C] = INTEG(f[A, C], 0) ~~|\n",
        &[("x,x", 1.0), ("x,y", 2.0), ("y,x", 3.0), ("y,y", 4.0)],
        "s_net_flow",
    ),
    (
        "A: x, y ~~|\nB: x, y ~~|\nf[B, A] = 1, 2; 3, 4; ~~|\ns[A, B] = INTEG(f[A, B], 0) ~~|\n",
        &[("x,x", 1.0), ("x,y", 2.0), ("y,x", 3.0), ("y,y", 4.0)],
        "s_net_flow",
    ),
    (
        "A: x, y ~~|\nB: x, y ~~|\nf[B, A] = 1, 2; 3, 4; ~~|\ns[A, B] = INTEG(f[B, A], 0) ~~|\n",
        &[("x,x", 1.0), ("x,y", 3.0), ("y,x", 2.0), ("y,y", 4.0)],
        "f",
    ),
    (
        "Sub: x, y ~~|\nA: x, y, z ~~|\nB: x, y, z ~~|\nf[B] = 1, 2, 3 ~~|\n\
         s[Sub, A] = INTEG(f[Sub], 0) ~~|\n",
        &[
            ("x,x", 1.0),
            ("x,y", 1.0),
            ("x,z", 1.0),
            ("y,x", 2.0),
            ("y,y", 2.0),
            ("y,z", 2.0),
        ],
        "s_net_flow",
    ),
    (
        "A: x, y ~~|\nB: x, y ~~|\nf[A] = 1, 2 ~~|\ns[B, A] = INTEG(f[B], 0) ~~|\n",
        &[("x,x", 1.0), ("x,y", 1.0), ("y,x", 2.0), ("y,y", 2.0)],
        "s_net_flow",
    ),
    // One element's flow into a stock of every element is not its own.
    (
        "A: x, y ~~|\nB: p, q ~~|\nf[A] = 1, 2 ~~|\ns[A, B] = INTEG(f[y], 0) ~~|\n",
        &[("x,p", 2.0), ("x,q", 2.0), ("y,p", 2.0), ("y,q", 2.0)],
        "s_net_flow",
    ),
    // A flow of no dimension flows into every element.
    (
        "A: x, y ~~|\nf = 2 ~~|\ns[A] = INTEG(f, 0) ~~|\n",
        &[("x", 2.0), ("y", 2.0)],
        "f",
    ),
];

#[test]
fn a_stock_over_other_dimensions_than_its_flow_reads_the_flow_by_element() {
    for (model, expected, flow) in ROWS {
        let source = format!("{model}{CONTROL}");
        let expected: Vec<(String, f64)> =
            expected.iter().map(|(e, v)| (e.to_string(), *v)).collect();
        assert_eq!(values(&source, "s", 1), expected, "{source}");

        let project = parse_mdl(&source).expect("the source reads");
        let Some(Variable::Stock(stock)) = project.models[0].get_variable("s") else {
            panic!("s is a stock");
        };
        let named: Vec<&String> = stock.inflows.iter().chain(&stock.outflows).collect();
        assert_eq!(named, [flow], "{source}");
    }
}

/// A flow named without subscripts cannot be read by element, so a net flow of
/// it would hold the same mistake: the stock keeps its flow, and the dimension
/// checker reports it.
#[test]
fn a_flow_named_without_subscripts_stays_the_stocks() {
    for stock in ["s", "s[B]"] {
        let source = format!(
            "A: x, y, z ~~|\nB: x, z ~~|\nf[A] = 1, 2, 3 ~~|\n{stock} = INTEG(f, 0) ~~|\n{CONTROL}"
        );
        let project = parse_mdl(&source).expect("the source reads");
        let Some(Variable::Stock(stock)) = project.models[0].get_variable("s") else {
            panic!("s is a stock");
        };
        assert_eq!(stock.inflows, ["f"], "{source}");
    }
}
