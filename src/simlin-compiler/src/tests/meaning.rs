// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which equations come to one thing, and which do not.

use super::*;
use crate::meaning::Meanings;

const HEAD: &str = "dim A = a1 a2\ndim B = b1 b2\nx[A] = A * 2\ny[A] = A * 3\n\
                    xy[B,A] = B * 10 + A\nk = 4\nbroken = nowhere + 1\ntable t = (0,1) (2,5)\n\
                    table u = (0,1) (2,6)\nmodule m = sub in<-k\nstock s = 0 + k";
const TAIL: &str = "model f(p, q) = o\no = SMTH1(p, q) + q\np = 0\nq = 0\nmodel sub\nin = 0\n\
                    out = in * 2";

/// What an equation comes to for a variable over A, or as a line says it.
fn of(equation: &str) -> Option<String> {
    let line = if equation.contains(" = ") {
        equation.to_string()
    } else {
        format!("c[A] = {equation}")
    };
    let (project, _) = text::read(&format!("{HEAD}\n{line}\n{TAIL}"));
    Meanings::new(&project, "MAIN")?.of("C")
}

#[test]
fn spellings_of_one_equation_come_to_one_thing() {
    for (one, other) in [
        // The subscripts that a name stands for, whole or by element.
        ("x * 2", "x[A] * 2"),
        ("x * 2", "X * 2.0"),
        ("SUM(xy)", "SUM(xy[*, A])"),
        ("x + SUM(xy[*, a1])", "x[A] + SUM(xy[*:B, a1])"),
        // What is made for an equation, and what a function has inside.
        ("SMTH1(x, k)", "SMTH1(x[A], k)"),
        ("PREVIOUS(x, 0)", "PREVIOUS(x[A], 0)"),
        ("RANK(x, 1)", "RANK(x[*], 1)"),
        ("f(x, k)", "f(x[A], k)"),
        ("m.out + x", "m.out + x[A]"),
        ("LOOKUP(t, x)", "LOOKUP(t, x[A])"),
        ("stock c[A] = x + y", "stock c[A] = x[A] + y"),
        (
            "conveyor c[A] = 0 + in - out | len 2 | capacity x\nin[A] = 1",
            "conveyor c[A] = 0 + in - out | len 2 | capacity x[A]\nin[A] = 1",
        ),
    ] {
        let both = [one, other].map(|e| of(e).unwrap_or_else(|| panic!("{e} is none")));
        assert_eq!(both[0], both[1], "{one} and {other}");
    }
}

#[test]
fn other_equations_come_to_something_else() {
    let all = [
        "x * 2",
        "y * 2",
        "x",
        "x[a1]",
        "x[A - 1]",
        "SUM(xy)",
        "SUM(xy[*, *])",
        "MEAN(xy)",
        "A",
        "3",
        "3.5",
        "TIME",
        "LOOKUP(t, x)",
        "LOOKUP(u, x)",
        "LOOKUP_FORWARD(t, x)",
        "m.out",
        "m.in",
        // What is only in what is made for the equation.
        "SMTH1(x, k)",
        "SMTH1(y, k)",
        "SMTH1(x, 3)",
        "SMTH1(x, k, 7)",
        "DELAY1(x + 1, k)",
        "DELAY1(x + 2, k)",
        "PREVIOUS(x + 1, 0)",
        "PREVIOUS(y + 1, 0)",
        "PREVIOUS(y + 1, 1)",
        "INIT(x + 1)",
        "INIT(y + 1)",
        "RANK(x, 1)",
        "RANK(y, 1)",
        "VECTOR SORT ORDER(y, 1)",
        "VECTOR SELECT(x[*], y[*], 0, 0, 0)",
        "f(x, k)",
        "f(k, x)",
        "c[a1] = 5\nc[a2] = 7",
        "c[a1] = 7\nc[a2] = 5",
        "stock c[A] = x + y",
        "stock c[A] = x - y",
        "stock c[A] = y + y",
        "c[A] = x\ninit c = y",
        "conveyor c[A] = 0 + in - out | len 2\nin[A] = 1",
        "conveyor c[A] = 0 + in - out | len 3\nin[A] = 1",
        "conveyor c[A] = 0 + in - out | len 2 | capacity 3\nin[A] = 1",
        "conveyor c[A] = 0 + in - out | len 2 | exponential\nin[A] = 1",
    ];
    let mut seen = std::collections::BTreeMap::new();
    for equation in all {
        let came_to = of(equation).unwrap_or_else(|| panic!("{equation} is none"));
        if let Some(other) = seen.insert(came_to, equation) {
            panic!("{equation} is {other}");
        }
    }
}

#[test]
fn what_is_wrong_comes_to_nothing() {
    for equation in ["nowhere", "x[nowhere]", "table c = (0,1) (1,2)", "x +"] {
        assert_eq!(of(equation), None, "{equation}");
    }
    // What something else has wrong is not this one's.
    assert!(of("broken").is_some());
    let (project, _) = text::read(HEAD);
    assert!(Meanings::new(&project, "nosuch").is_none());
    let main = Meanings::new(&project, "main").unwrap();
    assert_eq!((main.of("nosuch"), main.of("m")), (None, None));
}
