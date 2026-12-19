// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use super::VariableCode;
use crate::test_common::TestProject;

/// Whether `c`, over `A`, computes the same by one equation and by another, in
/// projects that spell its name each their own way.
fn is_the_same(one: &str, other: &str) -> bool {
    let code = |name: &str, equation: &str| {
        let project = TestProject::new("code")
            .with_sim_time(0.0, 2.0, 1.0)
            .named_dimension("A", &["a1", "a2"])
            .named_dimension("B", &["b1", "b2"])
            .array_aux("x[A]", "A * 2")
            .array_aux("y[A]", "A * 3")
            .array_aux("xy[B, A]", "B * 10 + A")
            .aux("k", "4", None)
            .aux("broken", "nowhere + 1", None)
            .array_aux(&format!("{name}[A]"), equation);
        VariableCode::of(&project.build_datamodel())
    };
    code("C", one).is_the_same("main", &code("c", other), "main", "c")
}

#[test]
fn two_equations_are_the_same_where_they_compile_to_one_program() {
    for (one, other) in [
        // The subscripts a name stands for, whole or by element.
        ("x * 2", "x[A] * 2"),
        ("SUM(xy)", "SUM(xy[*, A])"),
        ("x + SUM(xy[*, a1])", "x[A] + SUM(xy[*:B, a1])"),
        ("SMTH1(x, k)", "SMTH1(x[A], k)"),
        ("PREVIOUS(x, 0)", "PREVIOUS(x[A], 0)"),
    ] {
        assert!(is_the_same(one, other), "{one} and {other}");
    }
    for (one, other) in [
        ("x * 2", "y * 2"),
        ("x", "x[a1]"),
        ("SUM(xy)", "SUM(xy[*, *])"),
        // What only a helper's code shows.
        ("SMTH1(x, k)", "SMTH1(y, k)"),
        ("SMTH1(x, k)", "SMTH1(x, 3)"),
        ("DELAY1(x + 1, k)", "DELAY1(x + 2, k)"),
        ("PREVIOUS(x + 1, 0)", "PREVIOUS(y + 1, 0)"),
        ("INIT(x + 1)", "INIT(y + 1)"),
        // What does not compile is the same as nothing, itself among it.
        ("nowhere", "nowhere"),
        ("x", "nowhere"),
    ] {
        assert!(!is_the_same(one, other), "{one} and {other}");
    }
}
