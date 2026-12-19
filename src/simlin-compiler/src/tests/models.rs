// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Models in models: modules, and functions that are models.

use super::*;
use FindingKind::{Arguments, Circle, UnknownModel, UnknownVariable, Unsupported};

/// A delay of so many stages has no more of them than there are steps in its
/// time. The numbers of the first four are Vensim's
/// (test/test-models/tests/delay_pipeline).
#[test]
fn a_delay_has_no_stage_shorter_than_a_step() {
    let head = "run 0 to 4 by 0.5\nx = -1 + STEP(5, 3)\nhalf = 0.5";
    let second = &[
        6.0, 6.0, 1.52, -0.272, -0.8096, -0.95296, -0.98880, -0.99740,
    ][..];
    let near = |by: &str, want: &[f64]| {
        let (compiled, specs) = compile(&format!("{head}\ny = {by}"), Limits::default()).unwrap();
        let mut run = Run::new(compiled, specs).unwrap();
        run.to_end().unwrap();
        let got = series(&run, "y");
        let same = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5);
        assert!(same, "{by} is {got:?}, and not {want:?}");
    };
    near("DELAYN(x, 1.25, 2, 6)", second);
    near("DELAYN(x, 1.25, 3, 6)", second);
    near("DELAYN(x, 1, 2, 6)", &[6.0, 6.0, -1.0, -1.0]);
    near("DELAYN(x, 1.5, 3, 6)", &[6.0, 6.0, 6.0, -1.0, -1.0]);
    // As many as fit however many are asked for, one at the least, and by the
    // time as the run starts.
    near("DELAYN(x, 1.25, 9, 6)", second);
    near("DELAYN(x, 0.5, 4, 6)", &[6.0, -1.0, -1.0]);
    near("DELAYN(x, 0.25, 4, 6)", &[6.0, -8.0, 6.0]);
    near(
        "DELAYN(x, 1.25 + STEP(3, 1), 3, 6) - DELAYN(x, 1.25 + STEP(3, 1), 2, 6)",
        &[0.0; 9],
    );
    // Three tenths are three steps of a tenth.
    let tenths = "run 0 to 1 by 0.1\ny = DELAYN(-1, 0.3, 3, 6)";
    check(&[(tenths, "y", &[6.0, 6.0, 6.0, -1.0])]);
    // Without a value to start from it starts as it would be if its input had
    // always been what it is.
    near("DELAYN(x, 1.25, 3)", &[-1.0; 8]);
    // Each element by its own time.
    let each =
        "run 0 to 2 by 0.5\ndim D = a b\nt[a] = 1.25\nt[b] = 1.5\ny[D] = DELAYN(-1, t[D], 3, 6)";
    check(&[(each, "y[b]", &[6.0, 6.0, 6.0, -1.0])]);
}

/// A module is a name for some equations and not a step of its own: what it
/// gives can go back into it.
#[test]
fn modules_are_one_flat_model() {
    let interleaved = "t0 = TIME\nmodule m1 = sub p1<-t0 p2<-mid\nmid = m1.o1 * 10\nres = m1.o2\nmodel sub\np1 = 0\np2 = 0\no1 = p1 + 1\no2 = p2 + 1";
    let nested = "module m = outer\nx = m.i.o + m.k\nmodel outer\nk = 3\nmodule i = inner p<-k\nmodel inner\np = 0\no = p * 2";
    // As test/metasd/FREE/FREE6 has it: a smooth in a loop has a starting value
    // of its own, so what the loop comes to as the run starts is there to take.
    let started = "e = 0.2\nd = INIT((e - 1) / e)\nlate = SMTH1(made, 1, 1)\nworth = 1 ^ (1 / d - 1) * late ^ (d - 1)\norder = 1 + 0 * late * worth\nmade = MIN(1, order)\nfrom = INIT(order)\ngrows = TREND(order, 1, 1)";
    check(&[
        (started, "from", &[1.0]),
        (started, "grows", &[1.0, 0.0]),
        (interleaved, "res", &[11.0, 21.0, 31.0]),
        (interleaved, "m1\u{b7}p2", &[10.0, 20.0, 30.0]),
        (nested, "x", &[9.0]),
        (nested, "m\u{b7}i\u{b7}o", &[6.0]),
        (
            "dim R = r1 r2\ny[r1] = SMTH1(y[r2] + 3, 1)\ny[r2] = 10",
            "y[r1]",
            &[13.0],
        ),
        // Whether a port has something connected to it.
        (
            "k = 5\nmodule m = sub p<-k\nmodule n = sub\nx = m.o + n.o * 10\nmodel sub\np = 0\no = IF ISMODULEINPUT(p) THEN p ELSE 1",
            "x",
            &[15.0],
        ),
        // A connection that is listed at the end where it comes from is for
        // others to read.
        (
            "k = m.o\nmodule m = sub q<-m.o\nmodel sub\np = 0\nq = 0\no = p + 1",
            "k",
            &[1.0],
        ),
        // By a path that starts at the model itself.
        (
            "k = 5\nmodule m = sub p<-.k\nx = m.p\nmodel sub\np = 0",
            "x",
            &[5.0],
        ),
        // The element of a dimension, where a module has the dimension's name.
        (
            "dim m = p q\nmodule m = sub\nx = m.q * 10 + m.r\nmodel sub\nq = 7\nr = 1",
            "x",
            &[21.0],
        ),
        // An array goes to a port over the same dimension.
        (
            "dim D = a b\nk[D] = D\nmodule m = sub p<-k\nx = SUM(m.p[*])\nmodel sub\np[D] = 0",
            "x",
            &[3.0],
        ),
        // A stock that is given its value from outside is that value.
        (
            "k = TIME\nmodule m = sub s<-k\nx = m.s\nmodel sub\nstock s = 9 + f\nf = 1",
            "x",
            &[0.0, 1.0, 2.0],
        ),
    ]);
    refuse(&[
        (
            "module m = sub p<-x\nx = m.o\nmodel sub\np = 0\no = p + 1",
            Circle,
            "at one time: m\u{b7}o, m\u{b7}p, x",
        ),
        (
            "module m = nowhere",
            UnknownModel,
            "there is no model named 'nowhere'",
        ),
        ("module m = main", Circle, "this module contains itself"),
        (
            "module m = sub p<-x\nmodel sub\np = 0",
            UnknownVariable,
            "there is no variable named 'x'",
        ),
        (
            "x = 1\nmodule m = sub q<-x\nmodel sub\np = 0",
            UnknownVariable,
            "the model has no variable named 'q'",
        ),
        (
            "module m = sub\nx = m\nmodel sub\np = 0",
            UnknownVariable,
            "'m' is a module: name one of its variables",
        ),
        (
            "module m = sub\nx = m.q\nmodel sub\np = 0",
            UnknownVariable,
            "there is no variable named 'm\u{b7}q'",
        ),
    ]);
    let chain = (0..40)
        .map(|i| format!("\nmodel m{i}\nmodule m = m{}", i + 1))
        .collect::<String>();
    refuse(&[(
        &format!("module top = m0{chain}\nmodel m40\nx = 1"),
        Unsupported,
        "models are used inside each other more than 32 deep",
    )]);
}

#[test]
fn functions_that_are_models() {
    let own =
        "dim D = a b\ny[D] = f(D)\nmodel f(x) = o\nx = 0\nk[a] = 10\nk[b] = 20\no = x + SUM(k[*])";
    // One with a module in it, called from an equation over an array.
    let nested = "dim D = a b\nz[D] = D * 5\ny[D] = f(z[D]) + z[D]\nmodel f(x) = o\nx = 0\nk = 7\nmodule m = sub p<-k\no = x + m.q\nmodel sub\np = 0\nq = p * 2";
    // Tables for each element, once for each element it is called for.
    let tables = "dim D = a b\ny[D] = f(D)\nmodel f(x) = o\nx = 0\nt[a] = (0,0) (9,9)\nt[b] = (0,0) (9,90)\no = SUM(LOOKUP(t[*], x))";
    check(&[
        (own, "y[a]", &[31.0]),
        (own, "y[b]", &[32.0]),
        (nested, "y[a]", &[24.0]),
        (nested, "y[b]", &[34.0]),
        (tables, "y[a]", &[11.0]),
        (tables, "y[b]", &[22.0]),
        // A parameter that is left out keeps its own equation, and
        // `ismoduleinput` tells.
        (
            "y = f(1) + f(1, 5) * 100\nmodel f(a, b) = o\na = 0\nb = 7\no = IF ISMODULEINPUT(b) THEN a + b ELSE a - b",
            "y",
            &[594.0],
        ),
        // In a function with a builtin's name, that name is the builtin's.
        (
            "y = INIT(TIME + 5)\nmodel init(x) = o\nx = 0\no = INIT(x) * 2",
            "y",
            &[10.0],
        ),
        (
            "y = f(g(TIME))\nmodel f(x) = o\nx = 0\no = x + 1\nmodel g(x) = o\nx = 0\nstock s = 0 + x\no = s * 10",
            "y",
            &[1.0, 1.0, 11.0],
        ),
        (
            "dim D = a b\nx[D] = D\ny = SUM(f(x[*]) * x[*])\nmodel f(x) = o\nx = 0\no = x * 10",
            "y",
            &[50.0],
        ),
    ]);
    refuse(&[
        (
            "y = f(1)\nmodel f(x) = o\nx = 0\no = f(x)",
            FindingKind::UnknownFunction,
            "there is no function named 'f'",
        ),
        (
            "y = f(1)\nmodel f(x) = o\nx = 0\no = g(x)\nmodel g(x) = o\nx = 0\no = f(x)",
            Circle,
            "this function calls itself",
        ),
        (
            "y = f(1, 2)\nmodel f(x) = o\nx = 0\no = x",
            Arguments,
            "it takes 1 arguments, but 2 are given",
        ),
        (
            "y = f(1)\nmodel f(x) = q\nx = 0\no = x",
            UnknownVariable,
            "there is no variable named 'q'",
        ),
        (
            "y = f(1)\nmodel f(z) = o\nx = 0\no = x",
            UnknownVariable,
            "there is no variable named",
        ),
        (
            "dim D = a b\ny = f(1)\nmodel f(x) = o\nx = 0\no[D] = x",
            FindingKind::Dimensions,
            "its value is an array",
        ),
        (
            "y = SMTHN(1, 2, 2.5)",
            Arguments,
            "smthn's order has to be a whole number from 1 to 1000",
        ),
        (
            "y = SMTHN(1, 2, TIME)",
            Unsupported,
            "smthn's order has to be a number",
        ),
        (
            "y = DELAYN(1, 2)",
            Arguments,
            "delayn takes 3 or 4 arguments, but 2 are given",
        ),
        ("y = SMTH1()", Arguments, "smth1 is given no arguments"),
        (
            "y = SMTH1(1, 2, 3, 4)",
            Arguments,
            "it takes 3 arguments, but 4 are given",
        ),
    ]);
    let chain = (0..40)
        .map(|i| format!("\nmodel f{i}(x) = o\nx = 0\no = f{}(x)", i + 1))
        .collect::<String>();
    refuse(&[(
        &format!("y = f0(1){chain}\nmodel f40(x) = o\nx = 0\no = x"),
        Unsupported,
        "more than 32 deep",
    )]);
}
