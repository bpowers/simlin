// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Values of one number: operators, functions, the clock and what has a state.

use super::*;
use simlin_base::names::Names;
use simlin_base::parse::{Ast, DEEPEST, parse};

#[test]
fn arithmetic() {
    check(&[
        ("x = 7 mod -3", "x", &[-2.0]),
        ("x = -7 mod 3", "x", &[2.0]),
        // The remainder itself, however many times the divisor goes into it, in
        // the divisor's sign.
        ("x = 1e17 mod 3", "x", &[1.0]),
        ("x = (1e17 + TIME * 0) mod 3", "x", &[1.0]),
        ("x = 123456789012345680000 mod 7", "x", &[3.0]),
        ("x = -1e17 mod 3", "x", &[2.0]),
        ("x = MODULO(1e17, -3)", "x", &[-2.0]),
        ("x = 1 / (-6 mod 3)", "x", &[f64::INFINITY]),
        ("x = 1 mod 0.1", "x", &[1.0 % 0.1]),
        ("x = 5 mod 0", "x", &[NAN]),
        ("x = 5 mod INF", "x", &[5.0]),
        ("x = REM(-9.9, 3)", "x", &[-9.9 + 9.0]),
        ("x = QUANTUM(9.9, 3) + QUANTUM(5.5, 0)", "x", &[14.5]),
        ("x = 0.1 + 0.2 = 0.3", "x", &[1.0]),
        ("x = IF 0/0 THEN 1 ELSE 2", "x", &[1.0]),
        (
            "x = 5 // 0 + SAFEDIV(5, 0, 7) + SAFEDIV(6, TIME + 1)",
            "x",
            &[13.0, 10.0, 9.0],
        ),
        // Not a number equals not a number, whatever sign an operation gave it,
        // and nothing else.
        (
            "n = (TIME - TIME)/0\nx = (n = ABS(n)) + (n = 0 - ABS(n)) * 2 + (n = 1) * 4 + (n <> 1) * 8",
            "x",
            &[11.0],
        ),
        (
            "x = MAX(1, TIME) * 100 + MIN(1, TIME) * 10 + MEAN(1, TIME, 2)",
            "x",
            &[101.0, 110.0 + 4.0 / 3.0, 210.0 + 5.0 / 3.0],
        ),
        (
            "x = (TIME > 0 AND NOT (TIME = 2)) + (TIME = 0 OR TIME >= 2) * 2",
            "x",
            &[2.0, 1.0, 2.0],
        ),
        (
            "x = (TIME < 1) + (TIME <= 1) * 2 + (TIME <> 1) * 4",
            "x",
            &[7.0, 2.0, 4.0],
        ),
        ("x = -(+TIME) ^ 2 + POWER(2, TIME)", "x", &[1.0, 1.0, 0.0]),
    ]);
}

/// Each function of one value, at a value that tells it from the others.
#[test]
fn functions_of_one_value() {
    let at =
        |f: &str, x: &str, want: f64| check(&[(&format!("x = {f}({x} + TIME * 0)"), "x", &[want])]);
    for (f, x, want) in [
        ("ABS", "-1.5", 1.5),
        ("ARCCOS", "0.5", 0.5f64.acos()),
        ("ARCSIN", "0.5", 0.5f64.asin()),
        ("ARCTAN", "0.5", 0.5f64.atan()),
        ("COS", "0.5", 0.5f64.cos()),
        ("COSH", "0.5", 0.5f64.cosh()),
        ("EXP", "0.5", 0.5f64.exp()),
        ("INT", "-1.5", -2.0),
        ("LN", "0.5", 0.5f64.ln()),
        ("LOG10", "0.5", 0.5f64.log10()),
        ("LOG", "0.5", 0.5f64.log10()),
        ("ROUND", "2.5", 2.0),
        ("SIGN", "-0.5", -1.0),
        ("SIGN", "0.5", 1.0),
        ("SIGN", "0", 0.0),
        ("SIN", "0.5", 0.5f64.sin()),
        ("SINH", "0.5", 0.5f64.sinh()),
        ("SQRT", "0.5", 0.5f64.sqrt()),
        ("TAN", "0.5", 0.5f64.tan()),
        ("TANH", "0.5", 0.5f64.tanh()),
        ("TRUNC", "-1.5", -1.0),
        ("GAME", "0.5", 0.5),
    ] {
        at(f, x, want);
    }
    check(&[
        ("x = LOG(8, 2)", "x", &[3.0]),
        ("x = SSHAPE(0.5, 2, 6)", "x", &[4.0]),
        (
            "x = SSHAPE(1, 2, 6)",
            "x",
            &[2.0 + 4.0 / (1.0 + f64::exp(-4.0))],
        ),
        ("x = PI", "x", &[std::f64::consts::PI]),
        // Any number but 0 is true, and one is taken for the other nowhere.
        (
            "x = IF TIME THEN EXP(TIME) ELSE LN(5)",
            "x",
            &[5f64.ln(), 1f64.exp(), 2f64.exp()],
        ),
        ("", "time", &[0.0, 1.0, 2.0]),
    ]);
}

#[test]
fn the_clock() {
    check(&[
        ("x = PULSE(4, 1)", "x", &[0.0, 4.0, 0.0]),
        ("x = PULSE(4, 0, 0.0000000000000000000001)", "x", &[4.0]),
        (
            "run 1000000 to 1000003 by 1\nx = PULSE(4, 0, 2)",
            "x",
            &[4.0, 0.0, 4.0, 0.0],
        ),
        ("x = STEP(3, 1)", "x", &[0.0, 3.0]),
        ("x = RAMP(2, 1)", "x", &[0.0, 0.0, 2.0]),
        (
            "run 0 to 4 by 1\nx = RAMP(2, 1, 3)",
            "x",
            &[0.0, 0.0, 2.0, 4.0, 4.0],
        ),
        (
            "run 1 to 3 by 0.5\nx = STARTTIME + STOPTIME * 10 + DT * 100",
            "x",
            &[81.0],
        ),
        (
            "run 1 to 3 by 0.5\nx = INITIAL_TIME + FINAL_TIME * 10 + TIME_STEP * 100",
            "x",
            &[81.0],
        ),
        // The time between saved rows, but for a variable of that name; before it
        // goes a dimension's name too.
        (
            "run 0 to 4 by 0.5 save 2\nx = SAVEPER + DT * 10",
            "x",
            &[7.0],
        ),
        ("saveper = 5\nx = SAVEPER * 2", "x", &[10.0]),
        ("dim saveper = 3\nx[saveper] = saveper * 2", "x[3]", &[6.0]),
        // In quotes they are names, of variables where there are any.
        ("x = \"TIME\" * 2", "x", &[0.0, 2.0, 4.0]),
        ("dt = 7\nx = \"dt\" + dt", "x", &[8.0]),
    ]);
}

#[test]
fn lookups() {
    check(&[
        (
            "table t = (0,0) (2,4)\nx = LOOKUP(t, TIME*0.75)",
            "x",
            &[0.0, 1.5, 3.0],
        ),
        (
            "table t = (0,0) (2,4)\nx = t(TIME*0.75)",
            "x",
            &[0.0, 1.5, 3.0],
        ),
        (
            "table t = (0,0) (2,4)\nx = LOOKUP_FORWARD(t, TIME*0.75)",
            "x",
            &[0.0, 4.0],
        ),
        (
            "table t = (0,0) (2,4)\nx = LOOKUP_BACKWARD(t, TIME)",
            "x",
            &[0.0, 0.0, 4.0],
        ),
        (
            "table t = (0,0) (2,4)\nx = LOOKUP_EXTRAPOLATE(t, TIME*2)",
            "x",
            &[0.0, 4.0, 8.0],
        ),
        ("x = (0,0) (2,4) of TIME * 0.75", "x", &[0.0, 1.5, 3.0]),
        // A variable with an equation and a table is its table's value, and
        // others can look up in it.
        ("x = (0,0) (2,4) of 1\ny = LOOKUP(x, 1.5) + x", "y", &[5.0]),
        // XMILE files that come from Vensim have this for the equation of a
        // table that has none.
        ("x = (0,0) (2,4) of 0+0\ny = x(1)", "y", &[2.0]),
    ]);
}

#[test]
fn what_has_a_state() {
    check(&[
        ("stock s = 1 + f\nf = s", "s", &[1.0, 2.0, 4.0]),
        ("stock s = 9 - f\nf = s / 3", "s", &[9.0, 6.0, 4.0]),
        ("stock s = 5", "s", &[5.0]),
        // A flow that is listed twice is one flow.
        ("stock s = 0 + f + f\nf = 1", "s", &[0.0, 1.0, 2.0]),
        (
            "run 0 to 1 by 1 rk4\nstock s = 1 + f\nf = s",
            "s",
            &[1.0, 1.0 + 1.0 + 0.5 + 1.0 / 6.0 + 1.0 / 24.0],
        ),
        (
            "run 0 to 1 by 1 rk2\nstock s = 1 + f\nf = s",
            "s",
            &[1.0, 2.5],
        ),
        // The values saved are those at the step, not at a stage of the one
        // after.
        (
            "run 0 to 1 by 1 rk4\nstock s = 0 + f\nf = TIME",
            "f",
            &[0.0, 1.0],
        ),
        ("y = PREVIOUS(y, 1) * 2", "y", &[2.0, 4.0, 8.0]),
        ("y = PREVIOUS(TIME + 5)", "y", &[0.0, 5.0, 6.0]),
        (
            "y = PREVIOUS(PREVIOUS(TIME, -1), -2)",
            "y",
            &[-2.0, -1.0, 0.0],
        ),
        (
            "y = IF TIME = 1 THEN 5 ELSE PREVIOUS(SELF, 3)",
            "y",
            &[3.0, 5.0],
        ),
        ("y = INIT(TIME + 4) + INIT(3)", "y", &[7.0]),
        // The first saved value is the equation's own; the stock starts from
        // the initial one.
        (
            "q = TIME*2 + 1\ninit q = 7\nstock s = q",
            "q",
            &[1.0, 3.0, 5.0],
        ),
        ("q = TIME*2 + 1\ninit q = 7\nstock s = q", "s", &[7.0]),
        // What only a rate and a lag share is taken for the lag at the step's
        // own time, not at a later stage's.
        (
            "run 0 to 2 by 0.5 rk2\nstock s = 0 + f - g\nf = TIME*3\ng = TIME*2\ny = PREVIOUS(f - g, -2)",
            "y",
            &[-2.0, 0.0, 0.5, 1.0, 1.5],
        ),
        (
            "run 0 to 2 by 0.5 rk4\nstock s = 0 + f - g\nf = TIME*3\ng = TIME*2\ny = PREVIOUS(f - g, -2)",
            "y",
            &[-2.0, 0.0, 0.5, 1.0, 1.5],
        ),
    ]);
}

#[test]
fn delays_and_smooths() {
    check(&[
        ("y = DELAY(TIME, 2, 9)", "y", &[9.0, 9.0, 0.0]),
        ("y = DELAY(TIME + 5, 2)", "y", &[5.0]),
        // By the nearest whole number of steps.
        ("y = DELAY(TIME, 1.4, 9)", "y", &[9.0, 0.0, 1.0]),
        ("y = DELAY(TIME, 1.6, 9)", "y", &[9.0, 9.0, 0.0]),
        (
            "run 0 to 4 by 1\ny = DELAY(TIME, 4, 9)",
            "y",
            &[9.0, 9.0, 9.0, 9.0, 0.0],
        ),
        ("run 0 to 4 by 1\ny = DELAY(TIME, 5, 9)", "y", &[9.0]),
        // Longer than the run, by far: nothing that goes in comes out, and
        // nothing is held of it.
        (
            "dim D = 100\nx[D] = D + TIME\ny[D] = DELAY(x, 1e12, 7)\nz = SUM(y[*])",
            "z",
            &[700.0],
        ),
        ("y = DELAY(TIME, 0/0, 9)", "y", &[9.0, NAN]),
        (
            "dim D = a b\nt[a] = 1\nt[b] = 2\ny[D] = DELAY(TIME + 1, t, 0)",
            "y[a]",
            &[0.0, 1.0, 2.0],
        ),
        (
            "dim D = a b\nt[a] = 1\nt[b] = 2\ny[D] = DELAY(TIME + 1, t, 0)",
            "y[b]",
            &[0.0, 0.0, 1.0],
        ),
        ("y = SMTH1(STEP(4, 1), 2, 0)", "y", &[0.0, 0.0, 2.0]),
        ("y = SMTH1(TIME + 3, 2)", "y", &[3.0, 3.0, 3.5]),
        ("y = SMTHN(STEP(4, 0), 2, 2, 0)", "y", &[0.0, 0.0, 4.0]),
        ("y = DELAY1(STEP(4, 0), 2, 0)", "y", &[0.0, 2.0, 3.0]),
        ("y = DELAYN(STEP(4, 0), 2, 2, 0)", "y", &[0.0, 0.0, 4.0]),
        ("y = DELAY3(5, 2)", "y", &[5.0]),
        ("y = TREND(TIME + 1, 1)", "y", &[0.0, 1.0, 0.5]),
        ("y = FORCST(TIME + 1, 1, 2)", "y", &[1.0, 6.0, 6.0]),
        ("y = NPV(1, 0, 10, 2)", "y", &[12.0, 14.0, 16.0]),
    ]);
}

/// What a person can write compiles in time that grows with its length.
#[test]
fn nested_calls_stay_small() {
    for f in [
        "REM", "QUANTUM", "MODULO", "SAFEDIV", "STEP", "MAX", "POWER",
    ] {
        let text = format!(
            "x = {}TIME{}",
            format!("{f}(").repeat(DEEPEST as usize - 1),
            ", 7)".repeat(DEEPEST as usize - 1)
        );
        let (compiled, _) = compile(&text, Limits::default()).unwrap();
        assert!(compiled.program().step.len() < 1000, "{f}");
    }
}

/// A long sum is taken apart, and is what it would be whole: at each element, in
/// a total along a dimension of its own, and where elements wait for each other.
#[test]
fn a_long_sum_is_what_it_would_be() {
    let long = |term: &str| format!("{term}{}", format!(" + {term}").repeat(249));
    let head = "dim D = p q\ndim E = i j k\nb[D] = D + TIME";
    for (equations, name, want) in [
        (
            format!("x[D] = {}", long("b[D]")),
            "x[q]",
            [500.0, 750.0, 1000.0],
        ),
        (
            format!("x[p] = 0\nx[q] = {}", long("b[p]")),
            "x[q]",
            [250.0, 500.0, 750.0],
        ),
        (
            format!("x = SUM({})", long("b[*]")),
            "x",
            [750.0, 1250.0, 1750.0],
        ),
        (
            format!("x = SUM(b[*] * ({}))", long("TIME")),
            "x",
            [0.0, 1250.0, 3500.0],
        ),
        (
            format!(
                "x[i] = TIME\nx[j] = x[i] + {0}\nx[k] = x[j] + {0}",
                long("1 * TIME")
            ),
            "x[k]",
            [0.0, 501.0, 1002.0],
        ),
        (
            format!("x[E] = IF E = 1 THEN TIME ELSE x[E - 1] + {}", long("TIME")),
            "x[k]",
            [0.0, 501.0, 1002.0],
        ),
        (
            format!("x = PREVIOUS(SELF + {}, 1)", long("TIME")),
            "x",
            [1.0, 1.0, 251.0],
        ),
        (
            format!("stock x = 5 + f\nf = {}", long("1 + 0 * TIME")),
            "x",
            [5.0, 255.0, 505.0],
        ),
    ] {
        let text = format!("{head}\n{equations}");
        check_within(Limits::default(), &[(&text, name, &want)]);
    }
}

/// What the equations of [`deepest`] read.
pub const WITH_DEEPEST: &str = "dim D = p q\na[D] = 1\ntable t = (0,0) (9,9)";

/// Everything as deep as the parser lets through, of each form that has something
/// inside something, and what comes of it at each step.
pub fn deepest() -> Vec<(String, [f64; 3])> {
    // How many of `open` it lets through, and the equation of as many.
    let nested = |open: &str, close: &str| {
        let text = |n: usize| format!("{}TIME{}", open.repeat(n), close.repeat(n));
        let is_let = |text: &str| parse(text, &mut Names::default(), &mut Ast::default()).is_ok();
        let n = (1..=DEEPEST as usize).rev().find(|&n| is_let(&text(n)));
        let n = n.expect("one of them is not deep");
        assert!(!is_let(&text(DEEPEST as usize + 1)), "{open}");
        (text(n), n)
    };
    let time = [0.0, 1.0, 2.0];
    let mut all = Vec::new();
    for (open, close, of) in [
        ("(", ")", time),
        ("ABS(", ")", time),
        ("MAX(0, ", ")", time),
        ("(0 + ABS(", "))", time),
        ("IF TIME < 0 THEN 1 ELSE ", "", time),
        ("IF TIME < 0 THEN 1 ELSE (", ")", time),
        ("IF TIME < 0 THEN 1 ELSE 0 + ABS(", ")", time),
        ("1 ^ ", "", [1.0; 3]),
        ("SMTH1(", ", 1)", [0.0; 3]),
        ("DELAY3(", ", 1)", [0.0; 3]),
        ("PREVIOUS(", ", 0)", [0.0; 3]),
        ("INIT(", ")", [0.0; 3]),
        ("a[INT(1 + 0 * ", ")]", [1.0; 3]),
        ("LOOKUP(t, ", ")", time),
    ] {
        all.push((nested(open, close).0, of));
    }
    let (text, n) = nested("-", "");
    let sign = if n % 2 == 0 { 1.0 } else { -1.0 };
    all.push((text, time.map(|t| t * sign)));
    let (text, n) = nested("NOT ", "");
    let of = if n % 2 == 0 {
        [0.0, 1.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    all.push((text, of));
    let (text, n) = nested("SUM(", " * a[*])");
    all.push((text, time.map(|t| t * 2f64.powi(n as i32))));
    // A chain is no deeper for being long.
    for (operator, of) in [
        ("+", [0.0, 10_001.0, 20_002.0]),
        ("*", [0.0, 1.0, f64::INFINITY]),
        ("and", [0.0, 1.0, 1.0]),
    ] {
        all.push((
            format!("{}TIME", format!("TIME {operator} ").repeat(10_000)),
            of,
        ));
    }
    // Nor is one in a subscript, which is looked at in ways of its own.
    let sum = "0 * TIME + ".repeat(50_000);
    all.push((format!("a[{sum}1]"), [1.0; 3]));
    all
}

/// As much as the parser lets through goes through everything after it.
#[test]
fn the_deepest_there_can_be() {
    on_a_browsers_stack(|| {
        for (equation, want) in deepest() {
            let text = format!("{WITH_DEEPEST}\nx = {equation}");
            check_within(Limits::default(), &[(&text, "x", &want)]);
        }
    });
}
