// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is said of a project that is wrong: what kind of fault, whose, and
//! where in its text.

use super::*;
use crate::finding::Place;
use FindingKind::{
    Arguments, Dimensions, Duplicate, NoEquation, Subscript, Syntax, Table, UnknownDimension,
    UnknownFunction, UnknownModel, UnknownVariable, Unsupported,
};

/// Each finding as `model.variable kind clause[initial] start..end`.
fn told(text: &str) -> Vec<String> {
    let found = compile(text, Limits::default()).err().unwrap_or_default();
    let place = |p: Place| {
        let (start, end) = (p.span.start, p.span.end);
        format!(
            " {}{} {start}..{end}",
            p.clause,
            if p.initial { " initial" } else { "" }
        )
    };
    let one = |f: &Finding| {
        let variable = f
            .variable
            .as_deref()
            .map_or(String::new(), |v| format!(".{v}"));
        format!(
            "{}{variable} {:?}{}",
            f.model,
            f.kind,
            f.place.map_or(String::new(), place)
        )
    };
    found.iter().map(one).collect()
}

#[test]
fn whose_fault_it_is_and_where() {
    for (text, want) in [
        (
            "My Var = 1 + nothing",
            vec!["main.My Var UnknownVariable 0 4..11"],
        ),
        (
            "dim D = a b\nx[a] = 1\nx[b] = 2 +",
            vec!["main.x Syntax 1 3..4"],
        ),
        (
            "x = 1\ninit x = 1 + f(2)",
            vec!["main.x UnknownFunction 0 initial 4..8"],
        ),
        // One for each variable that has something wrong, in their order.
        (
            "b = q\na = 1\nc = SIN(1, 2)",
            vec!["main.b UnknownVariable 0 0..1", "main.c Arguments 0 0..9"],
        ),
        // Once, however many instances of its model there are, and in that
        // model's own text.
        (
            "module m = sub\nmodule n = sub\nmodel sub\nx = 1 + q",
            vec!["sub.x UnknownVariable 0 4..5"],
        ),
        (
            "y = f(1) + f(2)\nmodel f(p) = o\np = 0\no = p + q",
            vec!["f.o UnknownVariable 0 4..5"],
        ),
        // A model that is not used is not looked into.
        ("x = 1\nmodel sub\ny = q", vec![]),
        // The equation that calls for what cannot be made, and not the name of
        // what it would have been.
        ("stock s = 0 + nothing", vec!["main.s UnknownVariable"]),
        ("a = SMTH1(b, 2) + b\nb = a", vec!["main.a Circle"]),
        (
            "a = 1 + f(c)\nc = a\nmodel f(p) = o\np = 0\no = p * 2",
            vec!["main.a Circle"],
        ),
        // A circle inside a function is the function's, by the names it has
        // there.
        (
            "a = f(1) + f(2)\nmodel f(p) = o\np = 0\no = q * p\nq = o",
            vec!["f.o Circle"],
        ),
    ] {
        assert_eq!(told(text), want, "{text}");
    }
}

#[test]
fn what_is_wrong_is_said() {
    refuse(&[
        (
            "x = y + 1",
            UnknownVariable,
            "there is no variable named 'y'",
        ),
        (
            "x = foo(1)",
            UnknownFunction,
            "there is no function named 'foo'",
        ),
        (
            "y = 1\nx = y(1)",
            UnknownFunction,
            "'y' is a variable, not a function",
        ),
        (
            "x = ABS(1, 2)",
            Arguments,
            "abs takes 1 arguments, but 2 are given",
        ),
        (
            "x = SAFEDIV(1)",
            Arguments,
            "safediv takes 2 to 3 arguments, but 1 are given",
        ),
        (
            "x = MEAN()",
            Arguments,
            "mean takes 1 or more arguments, but 0 are given",
        ),
        (
            "a = b\nb = a",
            FindingKind::Circle,
            "these depend on each other at one time: a, b",
        ),
        // The smooth starts at what it smooths, and that at the smooth (GH #595).
        (
            "a = SMTH1(b, 1)\nb = a + 1",
            FindingKind::Circle,
            "these depend on each other at one time: a, b",
        ),
        (
            "x = x",
            FindingKind::Circle,
            "these depend on each other at one time: x",
        ),
        (
            "stock s = t + f\nt = s\nf = 1",
            FindingKind::Circle,
            "at one time: s, t",
        ),
        ("x = 1 1", Syntax, "there is more here than one expression"),
        ("x = [1]", Syntax, "a value belongs here"),
        ("x = {nothing}", NoEquation, "it has no equation"),
        (
            "x = 1\nx2 = 2\nX2 = 3",
            Duplicate,
            "two variables are named 'X2'",
        ),
        // Of whatever kind the two are.
        (
            "table g = (0,1) (1,2)\ntable G = (0,5) (1,6)\nx = LOOKUP(g, 1)",
            Duplicate,
            "two variables are named 'G'",
        ),
        (
            "module m = sub\nmodule M = sub\nx = m.y\nmodel sub\ny = 1",
            Duplicate,
            "two variables are named 'M'",
        ),
        (
            "table t[Nosuch] = (0,1) (1,2)\nx = LOOKUP(t, 1)",
            UnknownDimension,
            "there is no dimension named 'Nosuch'",
        ),
        (
            "table t = (0,1) (1,2) of 0 +",
            Syntax,
            "the equation ends unexpectedly",
        ),
        (
            "model sub\nmodel Sub",
            Duplicate,
            "two models are named 'Sub'",
        ),
        (
            "dim D = a b\ndim d = p q",
            Duplicate,
            "two dimensions are named 'd'",
        ),
        ("x = SUM(3 + *)", Syntax, "a value belongs here"),
        (
            "x = ISMODULEINPUT(1)",
            Arguments,
            "ismoduleinput takes a variable's name",
        ),
    ]);
}

#[test]
fn what_is_wrong_with_arrays() {
    let head = "dim D = p q\nx[D] = 1\nn = 1";
    refuse_with(
        head,
        &[
            (
                "y = x",
                Dimensions,
                "'x' is an array over 'd' where one value belongs",
            ),
            (
                "y = x[p,q]",
                Subscript,
                "'x' has 1 dimensions, but 2 subscripts are given",
            ),
            (
                "y = n[1]",
                Subscript,
                "'n' has 0 dimensions, but 1 subscripts are given",
            ),
            ("y = x[3]", Subscript, "the dimension has 2 elements"),
            ("y = x[@3]", Subscript, "the dimension has 2 elements"),
            ("y = x[@0]", Subscript, "the dimension has 2 elements"),
            (
                "y = SUM(x[@1])",
                Dimensions,
                "@1 is the equation's dimension of that place, and it has none that goes with 'd'",
            ),
            (
                "y[D] = SUM(x[@2])",
                Dimensions,
                "@2 is the equation's dimension of that place",
            ),
            (
                "y = SUM(x[2:1])",
                Subscript,
                "this range is outside the dimension",
            ),
            (
                "y = SUM(x[1:3])",
                Subscript,
                "this range is outside the dimension",
            ),
            // A range whose ends move is a reduction's whole argument. Beside
            // another array it would have to say what goes with what, and in a
            // lag of when its ends are.
            (
                "y = SUM(x[1:n] * 2)",
                Unsupported,
                "a range whose ends change as the model runs is for SUM and its like, of one array by itself",
            ),
            (
                "y = SUM(PREVIOUS(x[1:n], 0))",
                Unsupported,
                "a range whose ends change",
            ),
            (
                "y = SUM(RANK(x[1:n], 1))",
                Unsupported,
                "a range whose ends change",
            ),
            (
                "y = VECTOR SELECT(x[1:n], x[*], 0, 0, 0)",
                Unsupported,
                "a range whose ends change",
            ),
            (
                "y = SUM(x[x[1:n]])",
                Unsupported,
                "a range whose ends change",
            ),
            ("y[D] = x[1:n]", Unsupported, "a range whose ends change"),
            (
                "y = SUM(x[x[*]:2])",
                Dimensions,
                "an end of a range is one number, and this is one for each of several elements",
            ),
            (
                "y = SUM(x[*:E])",
                UnknownDimension,
                "there is no dimension named 'e'",
            ),
            (
                "y = x[r]",
                UnknownVariable,
                "there is no variable named 'r'",
            ),
            (
                "y = x[D]",
                Dimensions,
                "the equation is not over the dimension 'd'",
            ),
            (
                "y[p] = 1\ny[D] = 1\nz[D] = y[D,D]",
                Subscript,
                "'y' has 1 dimensions, but 2 subscripts are given",
            ),
        ],
    );
    refuse(&[(
        "dim None = 0\nx[None] = 1",
        Dimensions,
        "the dimension 'None' has no elements",
    )]);
    let mut project = text::read("dim D = p q\nx[D] = 1").0;
    project.models[0].variables[0].dimensions[0] = "E".into();
    let found = compile_within(&project, Limits::default()).unwrap_err();
    assert_eq!(
        (found[0].kind, &found[0].message[..]),
        (UnknownDimension, "there is no dimension named 'E'")
    );
    project.main = "other".into();
    let found = compile_within(&project, Limits::default()).unwrap_err();
    assert_eq!(
        (found[0].kind, &found[0].message[..]),
        (UnknownModel, "there is no model named 'other'")
    );
}

#[test]
fn what_is_wrong_with_tables() {
    let head = "dim D = p q\ntable t = (0,0) (1,1)\nu[p] = (0,0) (1,1)\nn = 1";
    refuse_with(
        head,
        &[
            (
                "y = t",
                Table,
                "'t' is a lookup table: give it a value to look up",
            ),
            ("y = LOOKUP(n, 1)", Table, "'n' has no lookup table"),
            (
                "y = LOOKUP(1, 1)",
                Arguments,
                "a lookup's first argument is the name of a table",
            ),
            (
                "y = t(1, 2)",
                Arguments,
                "'t' is a lookup table and takes 1 argument, but 2 are given",
            ),
            (
                "y = LOOKUP(u[TIME], 1)",
                Unsupported,
                "which table to look up in cannot change as the model runs",
            ),
            (
                "one[D] = (0,0) (1,1)\ny = LOOKUP(one[TIME], 1)",
                Unsupported,
                "which table to look up in cannot change as the model runs",
            ),
            (
                "y = (2,0) (1,1) of 1",
                Table,
                "not in ascending order: 1 comes after 2",
            ),
        ],
    );
}

/// What a map by offsets counts from is an element of a variable.
#[test]
fn a_map_needs_an_element_to_count_from() {
    let head = "dim D = p q\nx[D] = D + TIME\nn = 1";
    refuse_with(
        head,
        &[
            (
                "y[D] = VECTOR ELM MAP(PREVIOUS(x[n]), D - 1)",
                Unsupported,
                "worked out by a function: give it a variable of its own",
            ),
            (
                "y[D] = VECTOR ELM MAP(5 + TIME, D - 1)",
                Arguments,
                "VECTOR ELM MAP counts from an element of an array, and this is one number",
            ),
            (
                "y[D] = VECTOR ELM MAP(x[*], D - 1)",
                Dimensions,
                "VECTOR ELM MAP counts from one element, and this is several",
            ),
            (
                "y = VECTOR ELM MAP(PREVIOUS(x[*]), 1)",
                Dimensions,
                "VECTOR ELM MAP counts from one element, and this is several",
            ),
            (
                "y = VECTOR ELM MAP(x, 1)",
                Dimensions,
                "'x' is an array over 'd' where one value belongs",
            ),
            // What is kept beside the equation, and what is worked out in it
            // where each term of a reduction has an element of its own.
            (
                "y[D] = VECTOR ELM MAP(PREVIOUS(x[D] + 0), D - 1)",
                Unsupported,
                "worked out by a function: give it a variable of its own",
            ),
            (
                "y[D] = VECTOR ELM MAP(SMTH1(x[D], 3), D - 1)",
                Unsupported,
                "worked out by a function: give it a variable of its own",
            ),
            (
                "y = SUM(VECTOR ELM MAP(x[*] * 1, 0 * x[*]))",
                Unsupported,
                "worked out in a reduction: give it a variable of its own",
            ),
        ],
    );
}

#[test]
fn an_allocation_needs_a_profile() {
    let head = "dim B = u v\ndim T = 3\ndim U = 4\nr[B] = 1\np[B,T] = 1\nq[B,U] = 1";
    refuse_with(
        head,
        &[
            (
                "y[B] = ALLOCATE AVAILABLE(r[B], p[B,1], 1)",
                Arguments,
                "is 4 numbers -- its kind, priority, width and one more -- and these are 3",
            ),
            (
                "y[B] = ALLOCATE AVAILABLE(r[B], q[B,3], 1)",
                Arguments,
                "a requester's profile is read from the first of its 4 numbers, and this names number 3",
            ),
            (
                "y[B] = ALLOCATE AVAILABLE(r[B], 3, 1)",
                Arguments,
                "and these are 1",
            ),
            (
                "y[B] = ALLOCATE AVAILABLE(r[B], r[B], 1)",
                Arguments,
                "and these are 1",
            ),
        ],
    );
    // Named by its first number, or by all of them.
    check_with(
        head,
        &[
            ("y[B] = ALLOCATE AVAILABLE(r[B], q[B,1], 9)", "y[u]", &[1.0]),
            ("y[B] = ALLOCATE AVAILABLE(r[B], q[B,*], 9)", "y[u]", &[1.0]),
        ],
    );
}
