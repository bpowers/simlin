// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Each rule of units, as a small model ([`crate::tests::text`]) and all that is
//! said of it.

use super::Units;
use super::algebra::{MOST, TOO_MANY};
use super::define::Definitions;
use crate::finding::{Finding, Limits};
use crate::lower::Models;
use crate::project::{Project, UnitDefinition};
use crate::tests::values::{WITH_DEEPEST, deepest};
use crate::tests::written_out::Random;
use crate::tests::{on_a_browsers_stack, text};
use crate::{FindingKind, check, check_units};

/// All that is said of the units of a project, whether it runs or not.
fn findings(project: &Project) -> Vec<Finding> {
    let found = check(project).units;
    assert_eq!(found, check_units(project));
    found
}

/// The same as `variable: what`, with the model if it is not the main one.
fn said_of(project: &Project) -> Vec<String> {
    let one = |f: Finding| {
        let model = if ["main", ""].contains(&&f.model[..]) {
            String::new()
        } else {
            format!("{}.", f.model)
        };
        format!("{model}{}: {}", f.variable.unwrap_or_default(), f.message)
    };
    findings(project).into_iter().map(one).collect()
}

fn said(text: &str) -> Vec<String> {
    said_of(&text::read(text).0)
}

#[track_caller]
fn hold(rows: &[(&str, &[&str])]) {
    for (text, wanted) in rows {
        assert_eq!(said(text), *wanted, "{text}");
    }
}

/// `head` before each model of some rows.
#[track_caller]
fn hold_with(head: &str, rows: &[(&str, &[&str])]) {
    for (text, wanted) in rows {
        hold(&[(&format!("{head}\n{text}"), wanted)]);
    }
}

#[test]
fn a_number_has_the_units_that_are_wanted_of_it() {
    hold(&[
        (
            "clock year
             need = 9 ~ hectare
             have = 5 ~ hectare
             t = 10 ~ year
             removal = MAX(0, need - have) / t ~ hectare/year",
            &[],
        ),
        ("a = 9 ~ hectare\nb = MIN(100, a) + 1 ~ hectare", &[]),
        (
            "clock month
             peak = 3 ~ popn/month
             e = 0.5 ~ dmnl
             x = e * (IF TIME < 5 THEN 0 ELSE peak) ~ popn/month",
            &[],
        ),
        (
            "f = 7 ~ task\nx = SAFEDIV(0, 0, f) ~ task\ny = x / 2 ~ task",
            &[],
        ),
        (
            "top = 9 ~ widget\nx = 0.5 ~ dmnl\ns = SSHAPE(x, 0, top) ~ widget",
            &[],
        ),
        // One that is said to be dimensionless is not any number.
        (
            "one = 1 ~ dmnl\nw = 2 ~ widget\nx = one + w ~ widget",
            &["x: the terms of a sum should have the same units, but have 'dmnl' and 'widget'"],
        ),
    ]);
}

#[test]
fn what_an_equation_computes_is_held_to_what_is_said() {
    hold_with(
        "clock day\na = 1 ~ w\nb = 2 ~ g\nt = 5 ~ day",
        &[
            (
                "x = a / t ~ w",
                &[
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'",
                ],
            ),
            // What is compared is true or not, which is no number of anything.
            (
                "x = a > 1 ~ w",
                &[
                    "x: the equation computes to units 'dmnl', but the variable's specified units are 'w'",
                ],
            ),
            (
                "x = IF a > 0 THEN a ELSE b ~ w",
                &["x: IF branches have different units: then 'w', else 'g'"],
            ),
            (
                "x = SAFEDIV(a, t, b) ~ w/day",
                &["x: SAFEDIV fallback has units 'g' but expected 'w/day'"],
            ),
            (
                "x = SSHAPE(0.5, b, a) ~ w",
                &["x: SSHAPE bottom has units 'g' but top has units 'w'"],
            ),
            (
                "x = REM(a, b) + QUANTUM(a, 3) ~ w",
                &[
                    "x: a number and what it is divided by for a remainder should have the same units, but have 'w' and 'g'",
                ],
            ),
            (
                "x = MAX(a, b) - MIN(b, a) ~ w",
                &[
                    "x: the arguments of MAX should have the same units, but have 'w' and 'g'",
                    "x: the arguments of MIN should have the same units, but have 'g' and 'w'",
                ],
            ),
            // One mistake in an equation is told once, and the next equation's
            // as well.
            (
                "x = a + b ~ h\ny = a ~ g",
                &[
                    "x: the terms of a sum should have the same units, but have 'w' and 'g'",
                    "y: the equation computes to units 'w', but the variable's specified units are 'g'",
                ],
            ),
        ],
    );
}

/// What a mistake is a part of is not to be blamed for it as well, whether the
/// units in it were said or are found later. Two mistakes are two.
#[test]
fn a_mistake_is_told_once() {
    let sum = "x: the terms of a sum should have the same units, but have 'w' and 'g'";
    let square = "x: the argument 'i' of square has units 'w', but square needs 'dmnl'";
    let head = "clock day\na = 1 ~ w\nb = 2 ~ g\nt = 5 ~ day\nlate = 1\nz = late ~ w";
    for (equation, wanted) in [
        ("a + b - b ~ w", &[sum][..]),
        ("MAX(a + b, b) ~ w", &[sum]),
        ("(a + b) * t ~ w*day", &[sum]),
        ("t / (a + b) ~ day/w", &[sum]),
        ("SQRT(a + b) ~ w", &[sum]),
        ("ABS((a + b)^2) ~ w", &[sum]),
        ("IF t > 1 THEN a + b ELSE b ~ w", &[sum]),
        ("late + b ~ g", &[sum]),
        ("(late + b) * t - b ~ g", &[sum]),
        (
            "SQRT(a) + b ~ w",
            &[
                "x: the argument to SQRT has units 'w', which is not a perfect square, so its square root has no valid units",
            ],
        ),
        ("square(a) ~ w", &[square]),
        ("t / square(a) ~ day/w", &[square]),
        (
            "outer(a) ~ w",
            &["x: the argument 'j' of outer has units 'w', but outer needs 'dmnl'"],
        ),
        (
            "square(a) ~ g",
            &[
                "x: the equation computes to units 'dmnl', but the variable's specified units are 'g'",
                square,
            ],
        ),
        (
            "(a + b) * MAX(a, b) ~ w",
            &[
                sum,
                "x: the arguments of MAX should have the same units, but have 'w' and 'g'",
            ],
        ),
        ("(a + b) - (a + b) ~ w", &[sum, sum]),
    ] {
        let functions = "model square(i) = o\ni = 0\no = i * i ~ i\nmodel outer(j) = o\nj = 0\no = square(j) ~ j";
        hold(&[(&format!("{head}\nx = {equation}\n{functions}"), wanted)]);
    }
    // And it says nothing of what is in it that has no units of its own.
    hold_with(
        head,
        &[
            (
                "x = a + b\ny = x ~ w\nv = x ~ g",
                &[
                    sum,
                    "v: the equation computes to units 'w', but the variable's specified units are 'g'",
                ],
            ),
            (
                "k = 2\nx = DELAY(a, (a + b) * k) ~ w\ny = k ~ w\nv = k ~ g",
                &[
                    sum,
                    "v: the equation computes to units 'w', but the variable's specified units are 'g'",
                ],
            ),
        ],
    );
}

/// An `IF` whose condition is a number has the units of the branch that is taken,
/// and the other has to have them too: that is how a part of a model is turned
/// off.
#[test]
fn the_branch_that_is_never_taken_is_checked() {
    let head = "a = 1 ~ w\nb = 2 ~ g";
    let branches = "x: IF branches have different units: then 'w', else 'g'";
    hold_with(
        head,
        &[
            ("x = IF 1 THEN a ELSE a * 2 ~ w", &[]),
            ("x = IF 1 THEN a ELSE b ~ w", &[branches]),
            ("x = IF 0 THEN a ELSE b ~ g", &[branches]),
            ("x = 2 * (IF 1 > 2 THEN a ELSE b) ~ g", &[branches]),
            (
                "x = IF 0 THEN a + b ELSE a ~ w",
                &["x: the terms of a sum should have the same units, but have 'w' and 'g'"],
            ),
            ("x = IF 1 THEN (IF 1 THEN a ELSE a) ELSE b ~ w", &[branches]),
            ("x = IF 1 THEN (IF 1 THEN a ELSE b) ELSE a ~ w", &[branches]),
            (
                "x = IF 1 THEN 5 ELSE b ~ w",
                &[
                    "x: the equation computes to units 'g', but the variable's specified units are 'w'",
                ],
            ),
        ],
    );
}

/// Conditions, a lookup's input, subscripts and exponents say nothing of the
/// units of the whole, but have to make sense themselves.
#[test]
fn every_part_of_an_equation_is_read() {
    let head = "clock day
        dim D = p q
        a = 1 ~ w
        bad = 1 ~ g
        table f = (0,1) (1,2) ~ w
        table fs[D] = (0,1) (1,2) ~ w
        arr[D] = 1 ~ w";
    for equation in [
        "IF a + bad > 1 THEN a ELSE a",
        "f(a + bad)",
        "LOOKUP(f, a + bad)",
        "LOOKUP(fs[a + bad], 1)",
        "LOOKUP(fs[TIME], a + bad)",
        "arr[a + bad]",
        "a * 2^(a + bad)",
        "(0,1) (1,2) of a + bad",
        "SSHAPE(a + bad, a, a)",
        "SAFEDIV(a, 1, a + bad)",
        "a + 0 * STEP(a + bad, 1)",
        "VECTOR SELECT(arr[*] + bad, arr[*], 0, 0, 0)",
        "a * (3 MOD (a + bad))",
    ] {
        let said = said(&format!("{head}\nx = {equation} ~ w"));
        let sum = "should have the same units, but have 'w' and 'g'";
        assert_eq!(said.len(), 1, "{equation}: {said:?}");
        assert!(
            said[0].starts_with("x: ") && said[0].contains(sum),
            "{said:?}"
        );
    }
    hold_with(
        head,
        &[
            // What a table is read at is not compared with what it gives.
            ("x = f(bad) ~ w\ny = (0,1) (1,2) of bad ~ h\nz = y ~ h", &[]),
            (
                "x = f(1) ~ g",
                &[
                    "x: the equation computes to units 'w', but the variable's specified units are 'g'",
                ],
            ),
            (
                "x = a ~ w\ninit x = bad",
                &[
                    "x: the equation computes to units 'g', but the variable's specified units are 'w'",
                ],
            ),
            (
                "x = IF TIME > 1 THEN PREVIOUS(SELF, a) ELSE bad ~ w",
                &["x: IF branches have different units: then 'w', else 'g'"],
            ),
            (
                "x = DELAY(a, bad) ~ w",
                &["x: the time given to DELAY has units 'g', but should have 'day'"],
            ),
        ],
    );
}

#[test]
fn powers_and_roots() {
    hold(&[
        (
            "a = 3 ~ m\nx = a^2 ~ m*m\ny = a^(+2) ~ m^2\nz = a^0 ~ dmnl\nw = a^-1 ~ 1/m",
            &[],
        ),
        (
            "a = 4 ~ m*m\nx = SQRT(a) ~ m\ny = a^1.5 ~ m^3\nz = a^-0.5 ~ 1/m",
            &[],
        ),
        (
            "a = 3 ~ m\nx = a^2 ~ m",
            &[
                "x: the equation computes to units 'm^2', but the variable's specified units are 'm'",
            ],
        ),
        (
            "a = 3 ~ m\nx = SQRT(a) ~ m",
            &[
                "x: the argument to SQRT has units 'm', which is not a perfect square, so its square root has no valid units",
            ],
        ),
        (
            "a = 3 ~ m\nx = a^1.5 ~ m",
            &["x: raising units 'm' to the power 1.5 requires them to be a perfect square"],
        ),
        // What nobody gave is found from what it is the root of, and the other
        // way around.
        ("a = 4 ~ m*m\nr = SQRT(a)\nx = r ~ m", &[]),
        ("a = 4\nr = SQRT(a) ~ m\nx = a ~ m*m", &[]),
        (
            "a = 4 ~ m*m\nr = SQRT(a)\nx = r ~ kg",
            &["x: the equation computes to units 'm', but the variable's specified units are 'kg'"],
        ),
        (
            "a = 4\nr = SQRT(a) ~ m\nx = a ~ m",
            &[
                "r: what a square root is taken of has units 'm', but what is made of the root wants 'm^2'",
            ],
        ),
        // Of what is found later.
        (
            "clock day\na = 4 ~ m*m\nx = SMTH1(a, TIME)^1.5 ~ kg",
            &[
                "x: what a square root is taken of has units 'm^6', but what is made of the root wants 'kg^2'",
            ],
        ),
        (
            "clock day\na = 4 ~ m*m\nx = SMTH1(a, TIME)^1.5 / SMTH1(a, TIME) ~ kg",
            &["x: the equation computes to units 'm', but the variable's specified units are 'kg'"],
        ),
        (
            "l = 1 ~ m\na = 4\nr = a * a + l",
            &["r: the terms of a sum should have the same units, but differ by a factor of '1/m'"],
        ),
        // Of a power that is no number, or no half of a whole one, nothing is
        // known.
        ("a = 3 ~ m\nn = 2\nx = a^n ~ s\ny = a^0.3 ~ kg", &[]),
    ]);
}

/// A model file is anyone's text: absurd exponents come out as nonsense, and
/// nothing panics.
#[test]
fn huge_exponents_are_nonsense_and_no_panic() {
    hold(&[
        (
            "a = 1 ~ m*m\nx = a^1073741820 * a ~ m",
            &[
                "x: the equation computes to units 'm^2147483642', but the variable's specified units are 'm'",
            ],
        ),
        (
            "a = 1 ~ m*m\nx = a^999999999 * a^999999999 ~ m",
            &[
                "x: the equation computes to units 'm^2147483647', but the variable's specified units are 'm'",
            ],
        ),
        (
            "a = 1\nx = (a*a)^-999999999 ~ m",
            &["x: the units of the equation and the variable differ by a factor of '1/m'"],
        ),
    ]);
    said("y = 2 ~ m\nz = 3 ~ s\nw = 1\nx = (w*w)^-1073741824 + z ~ m\nv = (y*y)^-1073741824 ~ m");
    said("w = 1\nv = SQRT((w*w)^-1073741824) ~ m\nu = w ~ m^2147483647\nt = SQRT(w)^-2147483647");
}

#[test]
fn stocks_and_the_clock() {
    hold(&[
        (
            "clock month
             stock s = 100 + in - out ~ w
             in = 1 ~ w/month
             out = s / t ~ w/mo
             t = 3 ~ months",
            &[],
        ),
        (
            "clock month\nstock s = 100 + in ~ w\nin = 1 ~ g/month",
            &[
                "in: this flow has units 'g/month', but the stock 's' it fills or drains needs 'w/month'",
            ],
        ),
        (
            "clock month\nfirst = 1 ~ g\nstock s = first + in ~ w\nin = 1 ~ w/month",
            &["s: the equation computes to units 'g', but the variable's specified units are 'w'"],
        ),
        ("clock Unitless\nx = TIME + DT ~ dmnl", &[]),
        ("x = TIME * v ~ m\nv = 1 ~ m/time", &[]),
        // A flow that nobody gave units has a stock's over the time, and is a
        // mistake where its equation is not that.
        (
            "clock month\nstock s = 100 + in ~ w\nin = s * r\nr = 0.1\nx = r ~ 1/month",
            &[],
        ),
        (
            "clock month\nstock s = 100 + in ~ w\nin = s * r\nr = 0.1 ~ dmnl",
            &["in: this flow has units 'w', but the stock 's' it fills or drains needs 'w/month'"],
        ),
        // One flow for two stocks is told of with each that it does not suit.
        (
            "clock month\nstock s = 1 - f ~ w\nstock r = 1 + f ~ g\nf = 1 ~ h/month",
            &[
                "f: this flow has units 'h/month', but the stock 's' it fills or drains needs 'w/month'",
                "f: this flow has units 'h/month', but the stock 'r' it fills or drains needs 'g/month'",
            ],
        ),
    ]);
}

#[test]
fn an_array_has_one_unit() {
    hold_with(
        "clock day\ndim D = a b c\nrate = 5 ~ w/day\ng = 1 ~ g/day",
        &[
            (
                "x[a] = rate\nx[b] = rate * 2\nx[c] = rate/2\ntotal = SUM(x[*]) ~ w/day",
                &[],
            ),
            (
                "x[D] = rate * 2 ~ w",
                &[
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'",
                ],
            ),
            // Each element's own equation that is wrong has to be put right.
            (
                "x[a] = rate ~ w\nx[b] = 1\nx[c] = rate * 1",
                &[
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'",
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'",
                ],
            ),
            // Those that have one equation have made one mistake.
            (
                "x[a] = rate ~ w\nx[b] = 1\nx[c] = rate",
                &[
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'; and so for 'c'",
                ],
            ),
            (
                "x[a] = rate ~ w\nx[b] = rate\nx[c] = rate",
                &[
                    "x: the equation computes to units 'w/day', but the variable's specified units are 'w'; and so for 'b' and 'c'",
                ],
            ),
            (
                "dim E = d e f g h i j k\ny[d] = rate ~ w\ny[e] = rate\ny[f] = rate\ny[g] = rate\ny[h] = rate\ny[i] = rate\ny[j] = rate\ny[k] = rate",
                &[
                    "y: the equation computes to units 'w/day', but the variable's specified units are 'w'; and so for 'e', 'f', 'g', 'h', 'i' and 2 others",
                ],
            ),
            (
                "x[a] = rate\nx[b] = g\nx[c] = 1",
                &[
                    "x: the equation computes to units 'g/day', but the variable's other elements have 'w/day'",
                ],
            ),
            // Which element comes first is a number, as an element's name is.
            ("x[D] = rate\ny[D] = VECTOR SORT ORDER(x[D], 1) ~ w", &[]),
            // An element that there is not has the units of those there are.
            (
                "x[D] = rate\ny[a] = x[D - 1] ~ w\ny[b] = 1\ny[c] = 1",
                &[
                    "y: the equation computes to units 'w/day', but the variable's specified units are 'w'",
                ],
            ),
            (
                "x[D] = rate\ny[D] = RANK(x[D], 1) ~ w/day",
                &[
                    "y: the equation computes to units 'dmnl', but the variable's specified units are 'w/day'",
                ],
            ),
            (
                "x[D] = 2 ~ m\np = PROD(x[*]) ~ m^3\nm = MEAN(x[*]) + MAX(x[*]) + STDDEV(x[*]) ~ m",
                &[],
            ),
            // How many it is of is by its own equation when it is told of too.
            (
                "x[D] = 2 ~ m\np = PROD(x[*]) ~ m\nz = 1 ~ w",
                &[
                    "p: the equation computes to units 'm^3', but the variable's specified units are 'm'",
                ],
            ),
            (
                "x[D] = 2 ~ m\nr = 1 ~ w\np = DELAY(r, PROD(x[*])) ~ w",
                &["p: the time given to DELAY has units 'm^3', but should have 'day'"],
            ),
            // How many there are in a part of an array that moves is not known.
            (
                "x[D] = 2 ~ m\nn = 2\np = PROD(x[1:n]) ~ m\ns = SUM(x[1:n]) ~ m",
                &[],
            ),
        ],
    );
}

/// What is wrong among variables that nobody gave units, in a model that gives
/// some.
#[test]
fn units_that_nobody_gave_are_found_and_can_disagree() {
    hold(&[
        ("a = 1 ~ w\nb = a * 2\nc = b + 1 ~ w", &[]),
        (
            "a = 1\nb = a * 2 ~ w\nc = a ~ g",
            &["c: the equation computes to units 'w', but the variable's specified units are 'g'"],
        ),
        (
            "z = 1 ~ w\na = 1\nb = a * z\nc = a + b",
            &["c: the terms of a sum should have the same units, but differ by a factor of '1/w'"],
        ),
        (
            "z = 1 ~ w\na = 1\nb = 1\nc = a * b\nd = a / b\nx = d ~ dmnl\ny = c ~ w*w\nq = a ~ w",
            &[],
        ),
        (
            "clock day\nz = 1 ~ w\nstock s = 100 + in\nin = s * 0.1",
            &[
                "in: the units of this flow and what the stock 's' needs of it differ by a factor of 'day'",
            ],
        ),
        // A stock is what its flows make it, wherever it is used.
        (
            "clock day\nx = s ~ g\nstock s = 100 + in\nin = 1 ~ w/day",
            &["x: the equation computes to units 'w', but the variable's specified units are 'g'"],
        ),
        // One that says nothing is told of once, by what is wrong whatever else
        // is found: here not that it is no flow of `s` either.
        (
            "clock day\ndim D = p q\nstock s[D] = 1 + in ~ w\nin[p] = r\nin[q] = r - g\nr = TIME\ng = 1 ~ w",
            &["in: the terms of a difference should have the same units, but have 'day' and 'w'"],
        ),
    ]);
}

#[test]
fn a_model_that_gives_no_units_is_not_checked() {
    let model = "clock month
        dim D = a b
        c = 1.2
        x[a] = c - TIME
        x[b] = TIME^30
        stock s = 100 + in
        in = s * 0.1";
    hold(&[(model, &[])]);
    assert!(!said(&format!("{model}\nz = 1 ~ w")).is_empty());
    // Nor is it because of another model that gives some.
    let other = format!("{model}\nmodule m = other\nmodel other\nz = 1 ~ w");
    hold(&[(&other, &[])]);
}

/// The body of a function is worked out by itself, so what is given to it is
/// what is wrong.
#[test]
fn functions_are_checked_where_they_are_called() {
    let head = "clock year\na = 1 ~ w\nbad = 1 ~ g\nt = 5 ~ year";
    let one = |call: &str, wanted: &[&str]| {
        assert_eq!(said(&format!("{head}\nx = {call} ~ w")), wanted, "{call}");
    };
    for function in ["smth1", "smth3", "delay1", "delay3"] {
        one(&format!("{function}(a, t)"), &[]);
        one(&format!("{function}(a, t, a)"), &[]);
        let first = format!(
            "x: the argument 'initial_value' of {function} has units 'g', but {function} needs 'w'"
        );
        one(&format!("{function}(a, t, bad)"), &[&first]);
        let time = format!(
            "x: the argument 'delay_time' of {function} has units 'g', but {function} needs 'year'"
        );
        one(&format!("{function}(a, bad)"), &[&time]);
        one(
            &format!("{function}(bad, t)"),
            &["x: the equation computes to units 'g', but the variable's specified units are 'w'"],
        );
    }
    one("a * TREND(a, t, 0) * t", &[]);
    one(
        "PREVIOUS(a, bad)",
        &["x: PREVIOUS fallback has units 'g' but expected 'w'"],
    );
    // The same, where what is remembered is found later.
    hold_with(
        head,
        &[(
            "x = PREVIOUS(b, bad)\nb = c\nc = a * 2",
            &["x: PREVIOUS fallback has units 'g' but expected 'w'"],
        )],
    );
    one("DELAYN(a, t, 3, a)", &[]);
    one(
        "DELAYN(a, bad, 3, a)",
        &["x: the argument 'delay_time' of delayn3 has units 'g', but delayn3 needs 'year'"],
    );
    one("DELAY(a, t, a)", &[]);
    one(
        "DELAY(a, t, bad)",
        &["x: the first value given to DELAY has units 'g', but what it delays has 'w'"],
    );
    one(
        "INIT(bad)",
        &["x: the equation computes to units 'g', but the variable's specified units are 'w'"],
    );
}

/// As in C-LEARN's `RAMP FROM TO`, whose body has `~ xfrom` and `~ xfrom/tstart`.
#[test]
fn a_functions_units_can_be_those_of_its_parameters() {
    let carry = "model carry(amount) = carry\namount = 0\ncarry = held\nheld = 5 ~ amount";
    let ramp = "model ramp(xfrom, tstart) = ramp
        xfrom = 0
        tstart = 0
        ramp = xfrom + slope * tstart ~ xfrom
        slope = xfrom / tstart ~ xfrom/tstart
        flag = 1 ~ dmnl";
    let square = "model square(amount) = square\namount = 0\nsquare = amount * amount ~ amount";
    let wrong = "model wrong(amount) = wrong
        amount = 0
        wrong = amount * k ~ g
        k = 1 ~ h
        j = k ~ g";
    hold(&[
        (&format!("a = 1 ~ w\nx = carry(a)\ny = x ~ w\n{carry}"), &[]),
        (
            &format!("a = 1 ~ w\nx = carry(a) ~ g\n{carry}"),
            &["x: the equation computes to units 'w', but the variable's specified units are 'g'"],
        ),
        (
            &format!("clock year\na = 1 ~ w\nd = 3 ~ year\nx = ramp(a, d) ~ w\n{ramp}"),
            &[],
        ),
        // What its body gives other units has them.
        (
            "a = 1 ~ w\nx = same(a)\nmodel same(amount) = same\namount = 0\nsame = k ~ amount\nk = 1 ~ g",
            &["x: the argument 'amount' of same has units 'w', but same needs 'g'"],
        ),
        (
            &format!("a = 1 ~ w\nx = square(a)\n{square}"),
            &["x: the argument 'amount' of square has units 'w', but square needs 'dmnl'"],
        ),
        // Whichever of the arguments comes first.
        (
            "clock day\na = 1 ~ w\nx = late(a, a) ~ w\nmodel late(over, of) = level\nover = 1\nof = 0\nchange = (of - level) / over\nstock level = of + change",
            &["x: the argument 'over' of late has units 'w', but late needs 'day'"],
        ),
        // What is wrong with the function itself is told of the first variable
        // that calls it, in the model that the variable is in.
        (
            &format!("a = 1 ~ g/h\nx = wrong(a)\ny = wrong(a * 2) + wrong(a)\n{wrong}"),
            &[
                "x: inside wrong, as it is used here, 'j' is inconsistent: the equation computes to units 'h', but the variable's specified units are 'g'",
            ],
        ),
        // One that nothing calls says nothing.
        (&format!("a = 1 ~ w\n{wrong}"), &[]),
        // A function in another's body is told of outside both.
        (
            &format!(
                "a = 1 ~ w\nx = twice(a)\nmodel twice(b) = twice\nb = 0\ntwice = square(b)\n{square}"
            ),
            &[
                "x: inside twice, as it is used here, 'twice' is inconsistent: the argument 'amount' of square has units 'w', but square needs 'dmnl'",
            ],
        ),
    ]);
}

#[test]
fn a_module_is_checked_once_and_what_it_is_given_where_it_is_used() {
    let part = "model part\nin = 0 ~ w\nout = in * 2 ~ w\nbad = in ~ g";
    hold(&[
        (
            &format!(
                "a = 1 ~ w\nb = 1 ~ g\nmodule m1 = part in<-a\nmodule m2 = part in<-b\nx = m1.out ~ w\n{part}"
            ),
            &[
                "m2: its input 'in' is given units 'g', but has 'w'",
                "part.bad: the equation computes to units 'w', but the variable's specified units are 'g'",
            ],
        ),
        // An input that does not say has what the module makes of it.
        (
            "a = 1 ~ w\nb = 1 ~ g\nmodule m1 = part in<-a\nmodule m2 = part in<-b\nmodel part\nin = 0\nout = in * 2 ~ w",
            &["m2: its input 'in' is given units 'g', but has 'w'"],
        ),
        // What an input would be if nothing gave it a value is held to what it
        // says, and is all that is told of the model by itself.
        (
            "a = 1 ~ w\nmodule m = part in<-a\nmodel part\nk = 2 ~ g\nin = k ~ w\nout = in * 2 ~ w",
            &[
                "part.in: the equation computes to units 'g', but the variable's specified units are 'w'",
            ],
        ),
        (
            "a = 1 ~ w\nmodule m = part in<-a\nmodel part\nk = 2 ~ g\nin = k\nout = in * 2 ~ w",
            &[],
        ),
        // A model that is wrong by itself is wrong however it is used, and in no
        // use at all.
        (
            &format!("x = 1 ~ w\n{part}"),
            &[
                "part.bad: the equation computes to units 'w', but the variable's specified units are 'g'",
            ],
        ),
        // So it is where only a function that nothing calls uses it.
        (
            &format!("x = 1 ~ w\nmodel f(a) = f\na = 0\nmodule m = part in<-a\nf = m.out\n{part}"),
            &[
                "part.bad: the equation computes to units 'w', but the variable's specified units are 'g'",
            ],
        ),
        // Two models are two, though what is wrong with each reads the same.
        (
            "a = 1 ~ w\nx = a ~ g\nmodule m = part\nmodel part\na = 1 ~ w\nx = a ~ g",
            &[
                "x: the equation computes to units 'w', but the variable's specified units are 'g'",
                "part.x: the equation computes to units 'w', but the variable's specified units are 'g'",
            ],
        ),
        // Only the models that give units are told of.
        (
            &format!("b = 1\nmodule m = part in<-b\n{part}"),
            &[
                "part.bad: the equation computes to units 'w', but the variable's specified units are 'g'",
            ],
        ),
    ]);
}

/// A model is worked out by itself before what it is given, so it does not matter
/// whether it comes before the model that runs.
#[test]
fn what_is_told_does_not_depend_on_the_order_of_the_models() {
    let text = "a = 1 ~ g\nmodule m = part in<-a\nmodel part\nin = 0\np = in ~ w\nq = in ~ g";
    let mut project = text::read(text).0;
    let mut told = said_of(&project);
    let wrong = [
        "m: its input 'in' is given units 'g', but has 'w'",
        "part.q: the equation computes to units 'w', but the variable's specified units are 'g'",
    ];
    assert_eq!(told, wrong);
    project.models.reverse();
    told.reverse();
    assert_eq!(said_of(&project), told);
}

/// One equation that is wrong takes away what is said of itself and no more.
#[test]
fn a_model_that_cannot_run_is_checked_all_the_same() {
    let head = "clock month
        a = 1 ~ w
        b = 2 ~ g
        stock s = 100 + in - out ~ w
        in = 1 ~ w
        out = 1 ~ w/month
        x = a + b ~ w";
    let flow = "in: this flow has units 'w', but the stock 's' it fills or drains needs 'w/month'";
    let sum = "x: the terms of a sum should have the same units, but have 'w' and 'g'";
    hold(&[(head, &[flow, sum])]);
    for wrong in [
        "z = nosuch",
        "z = a + ~ w",
        "z = nofunc(a)",
        "z = LOOKUP(a, 1)",
        "z = z + 1",
        "z = a\nZ = b",
        "z[Nosuch] = 1",
        "module m = nosuch",
        "dim D = p q\ndim D = r\nz = nosuch",
    ] {
        let project = text::read(&format!("{head}\n{wrong}")).0;
        assert!(check(&project).compiled.is_err(), "{wrong}");
        assert_eq!(said_of(&project), [flow, sum], "{wrong}");
    }
    // It still says what its units are, and is told of where it is read.
    let read = "clock month\nz = nosuch ~ w\ny = z ~ g";
    let wrong = "y: the equation computes to units 'w', but the variable's specified units are 'g'";
    hold(&[(read, &[wrong])]);
    // A stock has its flows whatever is wrong with it.
    for stock in ["nosuch + in + nosuch2", "100 + nosuch + in", "( + in"] {
        let text = format!("clock month\nstock s = {stock} ~ w\nin = 1 ~ w");
        hold(&[(&text, &[flow])]);
        let text = text.replace("+ in", "- in");
        hold(&[(&text, &[flow])]);
    }
    let mut project = text::read("a = 1 ~ w\nb = a ~ g").0;
    project.models[0].variables[0].clauses[0].equation = None;
    let wrong = "b: the equation computes to units 'w', but the variable's specified units are 'g'";
    assert_eq!(said_of(&project), [wrong]);
}

/// Each finding is at the text it is about, in the clause that has it.
#[test]
fn a_finding_points_at_the_text() {
    let at = |project: &Project| -> Vec<String> {
        let one = |f: Finding| {
            let v = project.models[0].variables.iter();
            let v = v.into_iter().find(|v| Some(&v.name) == f.variable.as_ref());
            let place = f.place.expect("it is somewhere");
            let clause = &v.unwrap().clauses[place.clause];
            let text = if place.initial {
                &clause.initial
            } else {
                &clause.equation
            };
            let (start, end) = (place.span.start as usize, place.span.end as usize);
            let of_initial = if place.initial { "initially " } else { "" };
            format!("{of_initial}{}", &text.as_ref().unwrap()[start..end])
        };
        findings(project).into_iter().map(one).collect()
    };
    let head = "clock year\ndim D = p q\na = 1 ~ w\nb = 1 ~ g";
    for (equation, wanted) in [
        ("x = 2 * (a + b)", &["a + b"][..]),
        (
            "x = a + PREVIOUS(a, b * 2)",
            &["a + PREVIOUS(a, b * 2)", "b * 2"],
        ),
        ("x = SMTH1(a * 2, b * 3)", &["SMTH1(a * 2, b * 3)", "b * 3"]),
        ("x = a + SQRT(a) * 3", &["SQRT(a)"]),
        (
            "x[p] = 1\nx[q] = 1 * PREVIOUS(b, a)",
            &["1 * PREVIOUS(b, a)", "a"],
        ),
        ("x = 1\ninit x = 3 * a", &["initially 3 * a"]),
    ] {
        let text = format!("{head}\n{equation}").replacen("] = 1\n", "] = 1 ~ h\n", 1);
        let text = if text.contains("~ h") {
            text
        } else {
            text.replacen("\ninit", " ~ h\ninit", 1)
        };
        let text = if text.contains("~ h") {
            text
        } else {
            format!("{text} ~ h")
        };
        assert_eq!(at(&text::read(&text).0), wanted, "{equation}");
    }
    let text = format!("{head}\nx = 2 * (IF 1 THEN a ELSE b) ~ w");
    assert_eq!(at(&text::read(&text).0), ["IF 1 THEN a ELSE b"]);
    // In a call of what has a module of its own in it.
    let with_module = "model twice(b) = twice
        b = 0
        module m = part in<-b
        twice = m.out ~ b
        model part
        in = 0
        out = in * 2 ~ h";
    let project = text::read(&format!("{head}\nx = 1 + twice(2 * a)\n{with_module}")).0;
    assert_eq!(at(&project), ["2 * a"]);
    // What is wrong in a function's body is at no place in the equation that
    // calls it.
    let wrong = "model wrong(b) = wrong\nb = 0\nk = 1 ~ g\nj = 1 ~ h\nwrong = b * (k + j)";
    let project = text::read(&format!("{head}\nx = 1 + wrong(b)\n{wrong}")).0;
    let found = findings(&project);
    assert_eq!((found.len(), found[0].place), (1, None), "{found:?}");
}

/// As much as the parser lets through is checked too.
#[test]
fn the_deepest_there_can_be() {
    on_a_browsers_stack(|| {
        // What it is a part of has the units, or it is wrong inside.
        for (equation, _) in deepest() {
            let of = |units: &str| {
                let head = format!("clock day\n{WITH_DEEPEST}\nz = 1 ~ w");
                said(&format!("{head}\nx = {equation} ~ {units}"))
            };
            let is_any = ["1 ^", "a[", "LOOKUP"]
                .iter()
                .any(|f| equation.starts_with(f));
            let is_told = !of("day").is_empty() || !of("w").is_empty();
            assert!(is_told || is_any, "{equation}");
        }
    });
}

/// Every unit in a chain of products of numbers is a product of all before it. A
/// long one is given up on, and not written out; it is no mistake either way.
#[test]
fn a_long_chain_of_products_is_not_written_out() {
    let mut text = String::from("a0 = 1\nz = 1 ~ w\nb0 = a0\n");
    for i in 1..3000 {
        let before = i - 1;
        text += &format!("k{i} = 2\na{i} = a{before} * k{i}\nb{i} = b{before} * k{i}\n");
    }
    text += "same = a2999 + b2999\n";
    let project = text::read(&text).0;
    assert_eq!(said_of(&project), [""; 0]);
    let mut units = Units::new(&project);
    let mut models = Models::new(&project, Limits::default());
    let main = models.main().expect("it has a main model");
    units.check(&models.lower(main).flat);
    // Two that come to more than one can have between them are told of if both
    // are known, and not if they are not.
    let count = MOST * 2 / 3;
    for is_known in [true, false] {
        let mut names = vec!["last".to_string()];
        let mut product = |name: &str| {
            let own: Vec<String> = (0..count).map(|i| format!("{name}{i}")).collect();
            let product = own.join(" * ");
            names.splice(0..0, own);
            product + " * last"
        };
        let mut text = format!("s = p + q\np = {}\nq = {}\n", product("p"), product("q"));
        for name in names {
            let units = if is_known {
                format!(" ~ {name}")
            } else {
                String::new()
            };
            text += &format!("{name} = 1{units}\n");
        }
        let found = said(&(text + "w = 1 ~ w"));
        assert_eq!(found.len(), usize::from(is_known), "{found:?}");
        let sum = "s: the terms of a sum should have the same units, but have '";
        assert!(found.iter().all(|f| f.starts_with(sum)), "{found:?}");
    }
    // Written out they would be nine million.
    let (size, variables) = (units.definitions.units.size(), 9000);
    assert!(size > variables && size < variables * MOST, "{size}");
}

fn read(declared: &[UnitDefinition], text: &str) -> String {
    let mut d = Definitions::new(declared, None);
    match d.read(text) {
        Ok(Some(unit)) => d.units.show(unit, &d.names),
        Ok(None) => "nothing".into(),
        Err((span, why)) => format!("{}..{}: {why}", span.start, span.end),
    }
}

fn unit(name: &str, equation: Option<&str>, aliases: &[&str]) -> UnitDefinition {
    UnitDefinition {
        name: name.into(),
        equation: equation.map(str::to_string),
        aliases: aliases.iter().map(|a| a.to_string()).collect(),
    }
}

#[test]
fn texts_of_units() {
    let declared = [
        unit("Meter", None, &["m", "METERS"]),
        unit("people", None, &["person", "persons"]),
        unit("s", None, &["Second", "seconds"]),
    ];
    assert!(TOO_MANY.contains(&format!(" {MOST} ")));
    let many: Vec<String> = (0..=MOST).map(|i| format!("u{i}")).collect();
    let many = many.join("*");
    for (text, wanted) in [
        ("m^2/s", "meter^2/s"),
        ("person * people * persons", "people^3"),
        ("m^2/meters", "meter"),
        ("time * people / time", "people"),
        ("1", "dmnl"),
        ("1/dmnl", "dmnl"),
        ("1/s/m", "1/meter/s"),
        ("1/(s*m)", "1/meter/s"),
        ("(m/s)^2", "meter^2/s^2"),
        ("m^-1", "1/meter"),
        ("m^(+2)", "meter^2"),
        ("m^0", "dmnl"),
        ("yr/years", "dmnl"),
        ("Dollars/$", "dmnl"),
        ("Unitless", "dmnl"),
        ("per_week*weeks", "dmnl"),
        ("Degrees Fahrenheit/Minute", "degrees_fahrenheit/minute"),
        ("widgets per year", "widgets_per_year"),
        ("a  b\tc", "a_b_c"),
        ("\"a b\"*c", "a_b*c"),
        ("  ", "nothing"),
        ("{why} m {or} / {not} s", "meter/s"),
        ("{why}", "nothing"),
        ("m / {why", "4..5: this is not the name of a unit"),
        ("(m*m)^1073741824", "meter^2147483647"),
        ("kg/", "2..3: the units end where another belongs"),
        (
            "kg*-1",
            "3..4: units cannot be negated: write 1/people, not -people",
        ),
        (
            "2 / time",
            "0..1: the only number units can have is 1, unless it is an exponent",
        ),
        (
            "time + people",
            "5..6: units can only be multiplied and divided",
        ),
        ("foo(time)", "3..4: units cannot contain a function call"),
        ("widget[1]", "6..7: units cannot contain a subscript"),
        ("widgets//", "8..9: this is not the name of a unit"),
        ("m^people", "2..3: an exponent has to be a whole number"),
        ("m^1.5", "2..3: an exponent has to be a whole number"),
        // What ends too soon is wrong where it ends, whatever space and
        // comments come after: past the end there is nothing to show.
        ("(m", "1..2: a `)` belongs here"),
        ("(m {or} \u{a0}{?}", "1..2: a `)` belongs here"),
        ("m / ", "2..3: the units end where another belongs"),
        ("\u{20ac}/", "0..3: this is not the name of a unit"),
        ("(m \u{20ac}", "3..6: a `)` belongs here"),
        ("m {or} s", "7..8: a `*` or `/` belongs between two units"),
        (&many, &format!("393..394: {TOO_MANY}")),
    ] {
        assert_eq!(read(&declared, text), wanted, "{text}");
    }
    let deep = read(&[], &"(".repeat(100_000));
    assert!(deep.ends_with("this is nested too deeply"), "{deep}");
    // One name for another, and so on. No list of units is so long.
    let chain = (0..20_000).map(|i| unit(&format!("u{i}"), Some(&format!("u{}", i + 1)), &[]));
    let chain: Vec<UnitDefinition> = chain.collect();
    assert!(read(&chain, "u0").starts_with('u'));
}

/// A random text of units, as deep as `deep`, `count` taking in how often each of
/// [`NAMED`] is in it, `times` over.
fn random_units(r: &mut Random, deep: usize, times: i32, count: &mut [i32]) -> String {
    let space = |r: &mut Random| r.pick(&["", "", " ", "\t", " {a / b} "]);
    let mut text = String::new();
    let mut sign = 1;
    for nth in 0..1 + r.below(3) {
        if nth > 0 {
            let op = r.pick(&["*", "/"]);
            sign = if op == "*" { 1 } else { -1 };
            text += &format!("{}{op}{}", space(r), space(r));
        }
        let (power, n) = r.pick(&[
            ("", 1),
            ("", 1),
            ("^2", 2),
            ("^-1", -1),
            ("^ (+3)", 3),
            ("^0", 0),
        ]);
        let times = times * sign * n;
        let of = r.below(NAMED.len() + 2);
        text += &match NAMED.get(of) {
            Some(named) => {
                count[of] += times;
                r.pick(named).to_string()
            }
            None if deep == 0 => "1".to_string(),
            None => format!("({}{})", space(r), random_units(r, deep - 1, times, count)),
        };
        text += power;
    }
    text
}

/// Units, each by all the names that it has here.
const NAMED: [&[&str]; 4] = [
    &["widget", "Widget", "\"widget\""],
    &["year", "yrs", "Years", "yr"],
    &["a b", "A_B", "\"a b\"", "a  b"],
    &["$", "Dollars", "dollar"],
];

#[test]
fn a_text_of_units_comes_to_what_it_is_made_of() {
    let mut r = Random(0x2545_f491_4f6c_dd1d);
    let mut longest = 0;
    for _ in 0..1_000 {
        let mut count = [0; NAMED.len()];
        let text = random_units(&mut r, 3, 1, &mut count);
        longest = longest.max(text.len());
        let mut d = Definitions::new(&[], None);
        let unit = d
            .read(&text)
            .unwrap_or_else(|(_, why)| panic!("{text}: {why}"));
        let got = d.units.written(unit.expect("it has units"), &d.names);
        let all = NAMED.iter().zip(count).filter(|(_, n)| *n != 0);
        let mut want: Vec<(String, i32)> = all.map(|(names, n)| (read(&[], names[0]), n)).collect();
        want.sort();
        let mut got: Vec<(String, i32)> = got.into_iter().collect();
        got.sort();
        assert_eq!(got, want, "{text}");
    }
    assert!(longest > 100, "{longest}");
}

/// Declarations, a text of units under them, and what it comes to.
#[test]
fn what_units_mean_does_not_depend_on_their_order() {
    let rows: [(&[UnitDefinition], &str, &str); 10] = [
        (
            &[unit("Dollar", Some("$"), &["Dollars", "$s"])],
            "dollars*$",
            "$^2",
        ),
        (&[unit("week", Some("day"), &[])], "per_week*day", "dmnl"),
        (&[unit("hazard", Some("per_year"), &[])], "hazard", "1/year"),
        (&[unit("weeks", None, &[])], "wk*per_week", "dmnl"),
        // To take `s` leaves seconds to themselves.
        (&[unit("s", None, &[])], "s/second", "s/second"),
        (
            &[unit("Yr", None, &["year", "years", "yr", "Year", "Years"])],
            "Years/yr",
            "dmnl",
        ),
        (
            &[unit("Widget  Years", Some("widget*year"), &[])],
            "Widget  Years/widget",
            "year",
        ),
        (
            &[unit("a", Some("b"), &[]), unit("b", Some("a"), &[])],
            "a/b",
            "dmnl",
        ),
        (
            &[unit("a", Some("b*b"), &[]), unit("b", Some("c"), &["bee"])],
            "a/bee",
            "c",
        ),
        // A base unit that turns out to be another's name.
        (
            &[unit("b", None, &[]), unit("a", None, &["b"])],
            "a/b",
            "dmnl",
        ),
    ];
    for (units, text, wanted) in rows {
        assert_eq!(read(units, text), wanted, "{text}");
        let turned: Vec<UnitDefinition> = units.iter().rev().cloned().collect();
        assert_eq!(read(&turned, text), wanted, "{text}, the other way around");
    }
}

#[test]
fn declarations_that_disagree_are_told_and_the_rest_still_hold() {
    let errors = |units: &[UnitDefinition]| {
        let mut project = text::read("a = 1 ~ annum\nb = a ~ year").0;
        project.units = units.to_vec();
        let found = findings(&project).into_iter();
        // Only a text that cannot be read is no matter of two declarations.
        let about_project = |f: Finding| {
            let kind = match f.message.contains("in the declaration of") {
                true => FindingKind::UnitText,
                false => FindingKind::DuplicateUnit,
            };
            assert_eq!((f.kind, &f.model[..]), (kind, ""), "{}", f.message);
            f.message
        };
        found.map(about_project).collect::<Vec<_>>()
    };
    let year = || unit("yr", None, &["annum"]);
    let twice = || unit("Resource unit", None, &["Resource units"]);
    assert_eq!(errors(&[twice(), twice(), year()]), [""; 0]);
    let shared = [
        unit("meter", None, &["m"]),
        unit("mile", None, &["m"]),
        year(),
    ];
    assert_eq!(
        errors(&shared),
        ["'m' is given as another name of both 'meter' and 'mile'"]
    );
    assert_eq!(
        errors(&[unit("a", Some("b"), &[]), unit("a", Some("c"), &[]), year()]),
        ["unit 'a' is declared more than once, as 'b' and 'c'"]
    );
    assert_eq!(
        errors(&[unit("a", None, &[]), unit("a", Some("c"), &[]), year()]),
        ["unit 'a' is declared both as a base unit and with an equation"]
    );
    assert_eq!(
        errors(&[unit("a", Some("2*b"), &[]), year()]),
        [
            "the only number units can have is 1, unless it is an exponent (in the declaration of unit 'a': '2*b')"
        ]
    );
    assert_eq!(
        errors(&[unit("m", None, &["b"]), unit("b", None, &[]), year()]),
        ["unit 'b' is already another name of 'm'"]
    );
    assert_eq!(
        errors(&[unit("b", Some("c"), &[]), unit("m", None, &["b"]), year()]),
        ["'b', another name of 'm', is a unit with an equation of its own"]
    );
}

#[test]
fn units_that_cannot_be_read_are_told_and_the_variable_has_none() {
    let text = "x = 1 ~ widgets//\ny = x ~ w\nz = 1 ~ g";
    let what = "this is not the name of a unit (in units 'widgets//')";
    hold(&[(text, &[&format!("x: {what}")])]);
    let found = findings(&text::read(text).0).remove(0);
    let place = found.place.expect("it is in the units");
    assert_eq!((place.span.start, place.span.end), (8, 9));
    // In a function too, whether it is called or not.
    let text = "model f(a) = f\na = 0\nf = 1 ~ kg/";
    hold(&[(
        text,
        &["f.f: the units end where another belongs (in units 'kg/')"],
    )]);
}

/// A time that is no units is a unit by that name.
#[test]
fn the_time_has_the_units_that_the_project_says() {
    for (clock, units) in [
        ("yr", "year"),
        ("Dmnl", "dmnl"),
        ("", "time"),
        ("years+", "\"years+\""),
    ] {
        let mut project = text::read(&format!("x = TIME ~ {units}\ny = 1 ~ w")).0;
        project.time_units = Some(clock.to_string());
        assert_eq!(said_of(&project), [""; 0], "{clock}");
    }
}
