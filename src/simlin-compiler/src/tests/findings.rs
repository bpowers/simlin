// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is said of a project that is wrong: what kind of fault, whose, and
//! where in its text.

use super::*;
use crate::finding::Place;
use FindingKind::{
    Arguments, Dimensions, Duplicate, NoEquation, NoPoints, NoPort, PastEnd, Subscript, Syntax,
    Table, UnknownDimension, UnknownFunction, UnknownModel, UnknownVariable, Unsupported,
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
        // Of a dimension, whoever is over it.
        (
            "dim D = a b\ndim P = b c of D\nx[P] = P",
            vec!["main.x Dimensions"],
        ),
        ("dim D = a b\ndim P = b c of D\nx[D] = D", vec![]),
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
        // By which of its places an element is then numbered nobody has said.
        (
            "dim D = a b\ndim P = b c of D\nx[P] = P",
            Dimensions,
            "the dimension 'P' is a part of 'D', which does not have all of its elements",
        ),
        (
            "dim N = 2\ndim P = 3 of N\nx[P] = P",
            Dimensions,
            "the dimension 'P' is a part of 'N', which does not have all of its elements",
        ),
        (
            "dim P = b c of Gone\nx[P] = P",
            UnknownDimension,
            "the dimension 'P' is a part of 'Gone', which there is not",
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

/// What a map by offsets counts from is an element of a variable, and the same
/// one at every time.
#[test]
fn a_map_needs_an_element_to_count_from() {
    let head = "dim D = p q\nx[D] = D + TIME\nn = 1";
    let worked_out =
        "counts along a variable, and this is worked out: give it a variable of its own";
    let moves = "counts from cannot change as the model runs";
    let several = "VECTOR ELM MAP counts from one element, and this is several";
    for (source, kind, says) in [
        ("x[D] * 1", Unsupported, worked_out),
        ("5 + TIME", Unsupported, worked_out),
        ("PREVIOUS(x[p])", Unsupported, worked_out),
        ("INIT(x[D])", Unsupported, worked_out),
        ("SMTH1(x[D], 3)", Unsupported, worked_out),
        ("x[n]", Unsupported, moves),
        ("x[INT(TIME)]", Unsupported, moves),
        ("x[*]", Dimensions, several),
        ("x[1:2]", Dimensions, several),
    ] {
        let map = format!("y[D] = VECTOR ELM MAP({source}, D - 1)");
        refuse_with(head, &[(&map, kind, says)]);
    }
    for (source, kind, says) in [
        ("x[*] * 1", Unsupported, worked_out),
        ("PREVIOUS(x[*])", Unsupported, worked_out),
        ("x[n + 0 * x[*]]", Unsupported, moves),
    ] {
        let map = format!("y = SUM(VECTOR ELM MAP({source}, 0 * x[*]))");
        refuse_with(head, &[(&map, kind, says)]);
    }
    let whole = "'x' is an array over 'd' where one value belongs";
    refuse_with(head, &[("y = VECTOR ELM MAP(x, 1)", Dimensions, whole)]);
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

/// What is said of a model that runs all the same, each as `model.variable`, its
/// kind and a part of its message.
#[track_caller]
fn warns(text: &str, want: &[(&str, FindingKind, &str)]) {
    let (compiled, _) =
        compile(text, Limits::default()).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
    let told: Vec<(String, FindingKind, &str)> = compiled
        .warnings()
        .iter()
        .map(|f| {
            let whose = format!("{}.{}", f.model, f.variable.as_deref().unwrap_or_default());
            (whose, f.kind, &f.message[..])
        })
        .collect();
    let same = told.len() == want.len()
        && told
            .iter()
            .zip(want)
            .all(|(t, w)| t.0 == w.0 && t.1 == w.1 && t.2.contains(w.2));
    assert!(same, "{text}\n{told:?}\nis not\n{want:?}");
}

/// A subscript that is past an end of its dimension whatever the run is.
#[test]
fn a_read_of_no_element_is_told() {
    let head = "dim A = young adult old\ndim R = p q\nc[A] = A\nm[A,R] = A\nn = 1\n";
    let first =
        "the equation for 'young' reads 'c' where 'a' has no element, which is not a number";
    for (equation, want) in [
        ("d[A] = c[A - 1]", Some(first)),
        (
            "d[A] = c[A + 1]",
            Some("the equation for 'old' reads 'c' where 'a' has no"),
        ),
        ("d[A] = c[A - 1] + DELAY(TIME, 1)", Some(first)),
        (
            "d[A] = SUM(m[A - 1, *])",
            Some("the equation for 'young' reads 'm' where 'a' has no"),
        ),
        (
            "d[A,R] = m[A - 1, R]",
            Some("the equation for 'young,p' reads 'm'"),
        ),
        (
            "d[A] = c[A]\nd[adult] = c[A + 2]",
            Some("the equation for 'adult' reads 'c'"),
        ),
        (
            "d = c[2 + 2]",
            Some("the equation reads 'c' where 'a' has no element, which is not a number"),
        ),
        ("stock d[A] = c[A-1]", Some(first)),
        ("d[A] = 1\ninit d = c[A - 1]", Some(first)),
        ("d[A] = PREVIOUS(c[A - 1], 0)", Some(first)),
        ("d[A] = SMTH1(c[A - 1], 1)", Some(first)),
        ("d[A] = c[c[A - 1]]", Some(first)),
        (
            "table t[A] = (0,1) (1,2)\nt[young] = (0,1) (1,3)\nd[A] = LOOKUP(t[A - 1], 1)",
            Some("the equation for 'young' reads 't'"),
        ),
        (
            "table t[A] = (0,1) (1,2)\nt[young] = (0,1) (1,3)\nd[A] = 1\nd[young] = LOOKUP(t[A - 1], 1)",
            Some("the equation for 'young' reads 't'"),
        ),
        // One that the element's own place rules out is not made, whatever else
        // the condition asks.
        ("d[A] = IF A > 1 THEN c[A - 1] ELSE 0", None),
        ("d[A] = IF A > 1 AND n = 1 THEN c[A - 1] ELSE 0", None),
        ("d[A] = IF n = 1 AND A > 1 THEN c[A - 1] ELSE 0", None),
        ("d[A] = IF A = 1 OR n = 0 THEN 0 ELSE c[A - 1]", None),
        ("d[A] = IF NOT (A > 1) THEN 0 ELSE c[A - 1]", None),
        (
            "d[A,R] = IF R = 1 OR A > 1 THEN 0 ELSE m[A - 1, R]",
            Some("the equation for 'young,q' reads 'm'"),
        ),
        // The model alone rules nothing out.
        ("d[A] = IF n = 1 THEN c[A - 1] ELSE 0", Some(first)),
        (
            "d[A] = IF n = 1 AND A < 2 THEN c[A - 1] ELSE 0",
            Some(first),
        ),
        // Which it is changes as the model runs.
        ("d[A] = c[A - TIME]", None),
    ] {
        let want: Vec<_> = want.iter().map(|says| ("main.d", PastEnd, *says)).collect();
        warns(&format!("{head}{equation}"), &want);
    }
    // In a module once, however many there are.
    warns(
        "dim A = young old\nmodule m = sub\nmodule n = sub\nmodel sub\nc[A] = A\nd[A] = c[A - 1]",
        &[("sub.d", PastEnd, "the equation for 'young' reads 'c'")],
    );
}

/// It is looked for where an index can miss, and among what guards that, and no
/// longer than a compile may take: past so many points there is no word of it.
#[test]
fn a_read_of_no_element_in_a_large_array_is_told() {
    let head = "dim D = 65536\ndim E = 65537\nx[D] = D\nw[E] = E\n";
    let told = "the equation for '65536' reads 'x' where 'd' has no element";
    warns(
        &format!("{head}y[D] = SUM(IF E > D THEN w[*] - x[D + 1] ELSE 0)"),
        &[("main.y", PastEnd, told)],
    );
    // One in the reduction's own dimension, and a guard that no point passes.
    warns(
        &format!("{head}y[D] = SUM(IF E > D + 1 THEN w[*] - x[D + 1] ELSE 0)"),
        &[],
    );
    // There is one at the 34,463rd `D`, two thousand million points on.
    warns(
        &format!(
            "{head}dim A = 2\nz[A] = A\ny[D,A] = SUM(IF D + E > 99999 THEN w[*] - z[A + 1] ELSE 0)"
        ),
        &[],
    );
}

/// To look something up in an element's own table that has no points gives no
/// number there, as a read past the end does, and the others are as they are.
#[test]
fn a_lookup_in_an_elements_table_with_no_points_is_told() {
    let model = |equation: &str| {
        let text = "dim D = a b\ntable t[D] = (0,1) (1,2)\ntable t[a] = (0,0)";
        let (mut project, _) = text::read(&format!("{text}\n{equation}"));
        let table = &mut project.models[0].variables[0].clauses[1].table;
        *table = Some(crate::table::Table::none());
        let compiled = compile_within(&project, Limits::default()).unwrap();
        let one = |f: &Finding| (f.variable.clone().unwrap(), f.kind, f.message.clone());
        compiled.warnings().iter().map(one).collect::<Vec<_>>()
    };
    let told = |whose: &str| {
        let says = format!(
            "the equation{whose} looks something up in 't', which has no points there: that is not a number"
        );
        vec![("y".to_string(), NoPoints, says)]
    };
    assert_eq!(model("y = LOOKUP(t[a], 0.5)"), told(""));
    assert_eq!(model("y = LOOKUP(t[b], 0.5)"), vec![]);
    assert_eq!(model("y[D] = LOOKUP(t[D], 0.5)"), told(" for 'a'"));
    assert_eq!(
        model("y[D] = IF D = 1 THEN 0 ELSE LOOKUP(t[D], 0.5)"),
        vec![]
    );
    assert_eq!(model("y = SUM(LOOKUP(t[*], 0.5))"), told(""));
    assert_eq!(model("y = 1"), vec![]);
}

/// What is wrong with a table is an error where something is looked up in it.
#[test]
fn a_bad_table_stops_a_model_that_uses_it() {
    let table = "table t = (2,0) (1,1)";
    let says = "not in ascending order: 1 comes after 2";
    warns(&format!("{table}\nx = 1"), &[("main.t", Table, says)]);
    for used in ["x = LOOKUP(t, 1)", "x = t(1)", "x = LOOKUP(t, 1) + t(2)"] {
        assert_eq!(
            told(&format!("{table}\n{used}")),
            ["main.t Table"],
            "{used}"
        );
        assert_eq!(
            told(&format!("{used}\n{table}")),
            ["main.t Table"],
            "{used}"
        );
    }
    // One that a variable has beside its equation is used by it.
    assert_eq!(told("x = (2,0) (1,1) of 1"), ["main.x Table"]);
}

/// What an input has of its own is read where nothing is connected to it, and
/// stops only such a use of its model. That there are two of its name is wrong
/// whatever is connected.
#[test]
fn an_input_does_not_need_an_equation_of_its_own() {
    let uses = |modules: &str, own: &str| {
        let text = format!("k = 5\n{modules}\nx = m.o\nmodel sub\n{own}\no = p + 1");
        compile(&text, Limits::default()).map(|(compiled, specs)| {
            let mut run = Run::new(compiled, specs).unwrap();
            run.to_end().unwrap();
            series(&run, "x")[0]
        })
    };
    let bound = "module m = sub p<-k";
    for own in ["p = 2 +", "p = 2 + nosuch", "p = (2,0) (1,1) of 1"] {
        assert_eq!(uses(bound, own).unwrap(), 6.0, "{own}");
        let both = format!("{bound}\nmodule n = sub");
        let found = uses(&both, own).unwrap_err();
        assert_eq!(found[0].variable.as_deref(), Some("p"), "{own}");
    }
    assert_eq!(uses(bound, "p = 2\nP = 3").unwrap_err()[0].kind, Duplicate);
}

/// A port is `module.name`, of an instance and of a variable that there is. A
/// connection to anything else, or from the module itself, gives nothing its
/// value (GH #1053).
#[test]
fn a_connection_to_no_port_is_told_and_does_nothing() {
    let model = |to: &str, from: &str| {
        let text = "k = 5\nmodule m = sub p<-k\nx = m.o\nmodel sub\np = 2\no = p";
        let (mut project, specs) = text::read(text);
        let module = &mut project.models[0].variables[1];
        let crate::project::Kind::Module { inputs, .. } = &mut module.kind else {
            unreachable!("the module is second")
        };
        inputs[0].port = to.to_string();
        inputs[0].source = from.to_string();
        let compiled = compile_within(&project, Limits::default()).unwrap();
        let kinds: Vec<FindingKind> = compiled.warnings().iter().map(|f| f.kind).collect();
        let mut run = Run::new(Arc::new(compiled), specs).unwrap();
        run.to_end().unwrap();
        (kinds, series(&run, "x")[0])
    };
    assert_eq!(model("m.p", "k"), (vec![], 5.0));
    for to in ["m.nosuch", "p", "other.p", "m.m.p", "m."] {
        assert_eq!(model(to, "k"), (vec![NoPort], 2.0), "{to}");
    }
    assert_eq!(model("m.p", "m.o"), (vec![NoPort], 2.0));
    // One that is still to be filled in.
    assert_eq!(model("", ""), (vec![], 2.0));
}
