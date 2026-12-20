// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What each variable of a model reads, as it is written.

use super::text;
use crate::lower::{Read, reads};
use crate::project::{At, Project};

/// The reads of the first variable of the main model: `a`, `a@start`,
/// `table t`, `flow f` for one of a stock's, `m.x` for what a module has inside,
/// `?a` for what is in a text that is no equation, `a (capacity)` for what is in
/// an option of a conveyor, and `?` first where there is a text that is no
/// equation.
fn of_first(model: &str) -> String {
    of_first_in(&text::read(model).0)
}

fn of_first_in(project: &Project) -> String {
    let all = reads(project, "main").unwrap();
    assert_eq!(all.len(), project.models[0].variables.len());
    let one = |r: &Read| {
        let option = r.option.map(|o| format!(" ({})", o.name()));
        format!(
            "{}{}{}{}{}{}",
            if r.is_garbled { "?" } else { "" },
            if r.is_table { "table " } else { "" },
            if r.is_flow { "flow " } else { "" },
            r.path().replace('\u{b7}', "."),
            if r.at_start { "@start" } else { "" },
            option.unwrap_or_default()
        )
    };
    let mut told: Vec<String> = all[0].reads.iter().map(one).collect();
    if all[0].is_garbled {
        told.insert(0, "?".to_string());
    }
    told.join(", ")
}

/// Each row: the first variable, and what it reads of a model that has `a`,
/// `b`, `c`, a table `t`, arrays `v` and `w`, a module `m` and a function `f`.
#[test]
fn what_a_variable_reads() {
    let rest = "a = 1\nb = 1\nc = 1\ntable t = (0,1) (1,2)\ntable ts[p] = (0,1) (1,2)\ntable ts[q] = (0,1) (1,2)\nv[D] = 1\nw[D,E] = 1\nq = 1\nmodule m = sub in<-a\nmodel sub\nin = 1\nout[E] = in\nmodel f(p, start) = o\np = 0\nstart = 0\nstock s = start + p\no = s";
    for (equation, want) in [
        ("x = 1 + pi * TIME + nosuch", ""),
        ("x = a + b * a - \"a\"", "a, b"),
        ("x = IF a > 1 THEN b ELSE NOT c", "a, b, c"),
        // In what is made for it on the way.
        ("x = PREVIOUS(a + b, c)", "a, b, c@start"),
        ("x = INIT(a) + b", "a@start, b"),
        ("x = INIT(a) + a", "a@start, a"),
        ("x = PREVIOUS(INIT(a), 0)", "a@start"),
        ("x = PREVIOUS(SELF, 0) + 1", "x"),
        ("x = SELF", ""),
        ("x = DELAY(a, b, c)", "a, b@start, c@start"),
        ("x = MAX(a, b) + SQRT(c)", "a, b, c"),
        // By functions that are models: what they do with it.
        ("x = SMTH1(a * 2, b, c)", "a, b, c@start"),
        ("x = SMTH1(SMTH3(a, b, c), 1)", "a, b, c@start"),
        ("x = DELAYN(a, b, c, a)", "c@start, a, b, a@start"),
        ("x = TREND(a, b, c)", "a, b, c@start"),
        ("x = f(a, b)", "a, b@start"),
        ("x = f(b, 1) + nofunc(a)", "b, a"),
        ("x = INIT(f(a, b))", "a@start, b@start"),
        // A table by its name, and by a variable's own.
        ("x = LOOKUP(t, a)", "table t, a"),
        ("x = t(a)", "table t, a"),
        ("x = LOOKUP(ts[a], b)", "table ts, a, b"),
        ("x = LOOKUP(ts[p], b)", "table ts, b"),
        ("x = t(a) + t", "table t, a, t"),
        (
            "x = SMTH1(a, b, LOOKUP(t, c))",
            "a, b, table t@start, c@start",
        ),
        ("x = (0,1) (1,2) of a", "a"),
        // By way of a module, and what it is connected to.
        ("x = m.out[p] + m.in", "m.out, m.in"),
        ("module x = sub in<-b", "b"),
        ("module x = sub in<-x.in", ""),
        ("module x = sub in<-m.in", "m.in"),
        ("module x = sub nosuch<-b", "b@start"),
        ("module x = nosuch in<-b", "b"),
        ("module x = f p<-a start<-b", "a, b@start"),
        // A stock's equation and an initial one.
        ("stock x = a + b - c", "flow b, flow c, a@start"),
        ("x = a\ninit x = b + a", "a, b@start, a@start"),
        // An element and a dimension are no variables, where they are for a
        // dimension that has them, though a variable has the name.
        ("x = v[p] + v[D.q]", "v"),
        ("x = v[a]", "v, a"),
        ("x = v[MAX(b, q)]", "v, b, q"),
        ("x = v[q]", "v"),
        ("x = v[1:c]", "v, c"),
        ("x = q", "q"),
        ("x = SUM(v[*]) + SUM(w[p, *:E])", "v, w"),
        ("x = SUM(v[D] * D)", "v"),
        ("x[D] = v[D] + D + w[D,r]", "v, w"),
        (
            "x[D] = 1\nx[p] = a\nx[q] = b + PREVIOUS(x[p], 0)",
            "a, b, x",
        ),
        ("x = m.out[a]", "m.out, a"),
        // A text that is no equation: the names in it.
        ("x = a + b *", "?, ?a, ?b"),
        ("x = a + (b $ c", "?, ?a, ?b, ?c"),
        ("x = MAX(a, v[p] +", "?, ?a, ?v"),
        ("x = a + q *", "?, ?a, ?q"),
        ("x = v[c] *", "?, ?v, ?c"),
        ("x = \"a\" m.out {b", "?, ?a, ?m.out"),
        ("x = \"a + b", "?, ?a, ?b"),
        ("x = a\ninit x = b +", "?, a, ?b@start"),
        ("stock x = a) + b", "?, flow b, ?a@start"),
        ("x = 1 1", "?"),
        // A conveyor, by its options too, and its flows.
        (
            "conveyor x = a + b - c - q!(a) | len a | capacity b + a | sample c | arrest q",
            "a@start, flow b, flow c, flow q, a (transit time), b (capacity), a (capacity), c (sample condition), q (arrest condition)",
        ),
        (
            "conveyor x = a, b - c | len 2 | limit c",
            "a@start, b@start, flow c, c (inflow limit)",
        ),
        (
            "conveyor x = 0 - c | len a +",
            "?, flow c, ?a (transit time)",
        ),
        (
            "x = b\nconveyor s = 0 - c - x!(a) | len 2",
            "b, a (leak fraction)",
        ),
        (
            "x = b\nconveyor s = 0 - c - x!0.2..a | len 2",
            "b, a (leak zone's end)",
        ),
        ("x = b\nconveyor s = 0 + x@t - c | len 2", "b, table t"),
    ] {
        let model = format!("dim D = p q\ndim E = r s\n{equation}\n{rest}");
        assert_eq!(of_first(&model), want, "{equation}");
    }
}

/// A variable has the name of a dimension: it is the dimension where the
/// equation is along one, and where something goes through it.
#[test]
fn a_variable_with_the_name_of_a_dimension() {
    let rest = "\nD = 1\nv[D] = 1";
    for (equation, want) in [
        ("x[D] = D", ""),
        ("x = D", "d"),
        ("x = SUM(v[*] * D)", "v"),
        ("x = v[D]", "v, d"),
        ("x[D] = v[D]", "v"),
        ("x = ALLOCATE BY PRIORITY(v[*], D, 3, 1, 4)", "v"),
        ("x = ALLOCATE BY PRIORITY(v[*], v[*], D, 1, 4)", "v, d"),
        ("x = v[D] + D *", "?, ?v, ?d"),
    ] {
        let model = format!("dim D = p q\n{equation}{rest}");
        assert_eq!(of_first(&model), want, "{equation}");
    }
}

/// The equation of an element that there is none of is left out of a run, but it
/// is written, and a person sees it: what it names is read as what any other
/// names is.
#[test]
fn an_equation_for_no_element_is_read() {
    let rest = "\na = 1\nb = 1\nc = 1\ntable t = (0,1) (1,2)";
    for (equation, want) in [
        ("b * t(c) + nosuch", "a, b, table t, c"),
        ("INIT(b) + x[p]", "a, b@start, x"),
        ("b + (", "?, a, ?b"),
        ("", "a"),
    ] {
        let mut project = text::read(&format!("dim D = p q\nx[p] = a\nx[q] = 1{rest}")).0;
        let clauses = &mut project.models[0].variables[0].clauses;
        clauses[1].at = At::Element("zz".into());
        clauses[1].equation = Some(equation.to_string());
        assert_eq!(of_first_in(&project), want, "{equation}");
        clauses_initial(&mut project, "c");
        assert!(of_first_in(&project).ends_with("c@start"), "{equation}");
    }
}

/// Gives the second equation of the first variable an initial one.
fn clauses_initial(project: &mut Project, text: &str) {
    project.models[0].variables[0].clauses[1].initial = Some(text.to_string());
}

/// What a module or a function does with what it is given goes as deep as they
/// do, and one that uses itself is no circle here.
#[test]
fn what_is_given_is_followed_inside() {
    let deep = "a = 1\nmodel outer(p) = o\np = 0\nmodule n = inner in<-p\no = n.o\nmodel inner\nin = 0\nstock s = in + r\nr = 1\no = s";
    assert_eq!(of_first(&format!("x = outer(a)\n{deep}")), "a@start");
    let steps = deep.replace("r = 1", "r = in");
    assert_eq!(of_first(&format!("x = outer(a)\n{steps}")), "a");
    // One that hands its input on.
    let through = "a = 1\nmodel g(p) = p\np = 0";
    assert_eq!(of_first(&format!("x = g(a)\n{through}")), "a");
    let itself = "a = 1\nmodel h(p) = o\np = 0\no = k(p)\nmodel k(p) = o\np = 0\no = h(p)";
    assert_eq!(of_first(&format!("x = h(a)\n{itself}")), "a");
}

#[test]
fn a_model_that_there_is_none_of_has_no_reads() {
    let (project, _) = text::read("x = y\ny = 1\nmodel Sub One\nz = z2\nz2 = 1");
    assert!(reads(&project, "nosuch").is_none());
    assert_eq!(reads(&project, "sub_one").unwrap()[0].reads[0].name, "z2");
}
