// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Faults that people met in models, each by its issue (`gh issue view 578`) and in a
//! few lines, with what is right: by hand, or by what Vensim gives (the runs under
//! `test/` that the issue names). The issues about loops and conveyors are in
//! `issues.rs`. A row of no issue has 0: what the older engine's tests held, or what a
//! fault that was put in showed nobody to hold.

use super::*;
use FindingKind::{Dimensions, NoElement, NoElementEquation};

const ROWS: &str = "dim D = 3\ndim E = 2\nm[E.1,D.1] = 1 + TIME\nm[E.1,D.2] = 2\nm[E.1,D.3] = 3\n\
                    m[E.2,D.1] = 10\nm[E.2,D.2] = 20\nm[E.2,D.3] = 30 + 10 * TIME\nx[D] = D * 10";
const TABLES: &str = "dim D = a b c\nz = TIME\ng[a] = (0,0) (1,10) (2,20)\n\
                      g[b] = (0,0) (1,100) (2,200)\ng[c] = (0,0) (1,1000) (2,2000)\npicked[a] = 1\n\
                      picked[b] = 0\npicked[c] = 1";

/// Each row: an issue, and a model after `head` with a value of it at each step.
#[track_caller]
fn met(head: &str, rows: &[(u32, &str, &str, &[f64])]) {
    let rows: Vec<Row> = rows
        .iter()
        .map(|&(_, text, name, want)| (text, name, want))
        .collect();
    check_with(head, &rows);
}

#[test]
fn an_array_as_it_was_is_an_array() {
    met(
        ROWS,
        &[
            (517, "y[E] = SUM(PREVIOUS(x[*])) * E", "y[2]", &[0.0, 120.0]),
            (
                995,
                "y = SUM(INIT(m[1,*])) + SUM(m[1,*])",
                "y",
                &[12.0, 13.0, 14.0],
            ),
            (
                995,
                "y[D] = VECTOR SORT ORDER(PREVIOUS(m[2,D]), -1)",
                "y[1]",
                &[0.0, 2.0],
            ),
            (
                541,
                "y[D] = PREVIOUS(PREVIOUS(x, 1), 2)",
                "y[3]",
                &[2.0, 1.0, 30.0],
            ),
            (
                1001,
                "s[E.1,D.1] = 1\ns[E.1,D.2] = 0\ns[E.1,D.3] = 1\ns[E.2,D.1] = 0\ns[E.2,D.2] = 1\n\
                 s[E.2,D.3] = 0\ny[E] = VECTOR SELECT(s[E,*], PREVIOUS(m[E,*]), 0, 0, 0)",
                "y[1]",
                &[0.0, 4.0, 5.0],
            ),
            // In a module it is the module's own.
            (
                995,
                "one = 10 * (1 + TIME)\ntwo = 100 * one\nmodule p = sub in<-one\n\
                 module q = sub in<-two\ny = q.out - p.out\nmodel sub\nin = 0\na[D] = in * D\n\
                 out = SUM(PREVIOUS(a[*])) + SUM(a[*])",
                "y",
                &[5940.0, 17820.0, 29700.0],
            ),
        ],
    );
}

#[test]
fn a_function_goes_through_the_array_it_is_given() {
    met(
        ROWS,
        &[
            // Counted from the element that is named, however the call is wrapped.
            (
                578,
                "y[E] = 10 + VECTOR ELM MAP(x[2], E - 1)",
                "y[2]",
                &[40.0],
            ),
            (578, "y[D] = VECTOR ELM MAP(x[2], D - 1)", "y[3]", &[NAN]),
            // An order in each row, from 0 on, which a map can count by.
            (
                585,
                "y[E,D] = VECTOR SORT ORDER(m[E,D], -1)",
                "y[2,1]",
                &[2.0],
            ),
            (
                585,
                "o[E,D] = VECTOR SORT ORDER(m[E,D], -1)\ny[E,D] = VECTOR ELM MAP(m[E,1], o[E,D])",
                "y[2,1]",
                &[30.0, 40.0, 50.0],
            ),
            // Beside a row the whole of another counts once and not once an element.
            (
                789,
                "y[E] = SUM(x * m[E,*])",
                "y[2]",
                &[1400.0, 1700.0, 2000.0],
            ),
            // The array named alone is the element that the equation is at.
            (1051, "y[D] = SUM(x * 2)", "y[3]", &[60.0]),
            (1051, "y = SUM(x * 2)", "y", &[120.0]),
            // A direction for each element, and so an order for each.
            (0, "y[D] = VECTOR SORT ORDER(x[*], D - 2)", "y[1]", &[2.0]),
            (0, "y[D] = VECTOR SORT ORDER(x[*], D - 2)", "y[3]", &[2.0]),
        ],
    );
    // More orders than a small number counts (583).
    let many = "dim D = 300\nx[D] = D\ny[D] = SUM(VECTOR SORT ORDER(301 - x[*], 1)) + D";
    check(&[(many, "y[300]", &[299.0 * 150.0 + 300.0])]);
}

#[test]
fn an_arrays_tables_are_each_elements_own() {
    met(
        TABLES,
        &[
            (580, "y = SUM(LOOKUP(g[*], z))", "y", &[0.0, 1110.0, 2220.0]),
            (
                580,
                "y = VECTOR SELECT(picked[*], LOOKUP(g[*], z), 0, 0, 0)",
                "y",
                &[0.0, 1010.0, 2020.0],
            ),
            // One that is only a table is looked up in, level past its ends.
            (
                606,
                "y = LOOKUP(g[b], 5) - LOOKUP(g[b], 0 - 5)",
                "y",
                &[200.0],
            ),
            // A variable with an equation and a table is its equation looked up, each
            // element in its own; an element without a table is its equation.
            (
                909,
                "y[c] = (0,0) (1,7) of TIME\ny[a] = TIME * 5\ny[b] = (0,0) (1,9) of TIME",
                "y[c]",
                &[0.0, 7.0],
            ),
            (
                909,
                "y[c] = (0,0) (1,7) of TIME\ny[a] = TIME * 5\ny[b] = (0,0) (1,9) of TIME",
                "y[a]",
                &[0.0, 5.0, 10.0],
            ),
            (
                909,
                "y[D] = (0,0) (2,500) of z",
                "y[c]",
                &[0.0, 250.0, 500.0],
            ),
            // A point that is no number is that at its place alone.
            (
                0,
                "y = LOOKUP(h, z)\ntable h = (0,3) (1,NaN) (2,1)",
                "y",
                &[3.0, NAN, 1.0],
            ),
        ],
    );
}

#[test]
fn an_element_is_read_by_its_name() {
    const PARTS: &str = "dim D = a b c d\ndim P = a c\ndim O = x y\nm[D,O] = D * 10 + O\nv[D] = D";
    check_with(
        PARTS,
        &[
            // 1027 and 1029: a part whose elements are not side by side.
            ("y = SUM(m[*:P, *]')", "y", &[86.0]),
            ("y[O,P] = m[*:P, *]'", "y[x,c]", &[31.0]),
            ("y[P] = v[P]", "y[c]", &[3.0]),
        ],
    );
    met(
        "",
        &[
            // Each of the equation's two is one of the array's.
            (
                986,
                "dim D = r s\nv[r,r] = 11\nv[r,s] = 12\nv[s,r] = 21\nv[s,s] = 22\ny[D,D] = v[D,D]",
                "y[r,s]",
                &[12.0],
            ),
            // One that maps onto two goes with the one that has no other.
            (
                996,
                "dim L = one two\ndim S = day night\ndim B = pine oak\nmap B -> L:\n\
                 map B -> S: pine=night oak=day\nf[B,L] = B * 10 + L\nstock y[L,S] = 0 + f",
                "y[one,day]",
                &[0.0, 21.0, 42.0],
            ),
            // Groups that are mapped, in an argument.
            (
                580,
                "dim G = e f i j\ndim H = i j of G\ndim S = p q\nmap S -> G: p=e p=f q=i q=j\n\
                 v[S] = S\ny[G] = INIT(v[S])",
                "y[i]",
                &[2.0],
            ),
            // The argument of a function reads what the equation would.
            (
                1035,
                "dim R = p q\ndim S = s t\nmap S -> R: s=q t=p\nv[p] = 1\nv[q] = 2\n\
                 y[S] = SMTH1(v[S] * 10, 1)",
                "y[s]",
                &[20.0],
            ),
            // A variable has the name of a dimension.
            (
                1050,
                "dim O = a b\no[O] = O * 5\ny[O] = PREVIOUS(o[O])",
                "y[b]",
                &[0.0, 10.0],
            ),
            // As many dimensions as the array has, one of them a part by numbers.
            (
                0,
                "dim X = 3\ndim Y = 3\ndim Z = 3\ndim W = 2\nc[X,Y,Z] = X * 100 + Y * 10 + Z\n\
                 y[X,Y,W] = c[*, *, 2:3]",
                "y[2,1,2]",
                &[213.0],
            ),
        ],
    );
    // Two dimensions that say nothing of each other are not read by place (1044).
    let apart = "dim R = p q\ndim S = s t\nv[R] = R\ny[S] = v[S]";
    refuse(&[(apart, Dimensions, "has no element for 's'")]);
}

#[test]
fn a_function_by_a_builtins_name_is_that_and_calls_the_builtin() {
    met(
        "",
        &[
            (
                554,
                "y = INIT(TIME + 7, 3)\nmodel init(x, k) = init\nINIT = INIT(x) + k\nk = 0\nx = 0",
                "y",
                &[10.0],
            ),
            (
                554,
                "y = PREVIOUS(TIME + 1, 3)\nmodel previous(x, k) = previous\n\
                 previous = PREVIOUS(x) + k\nk = 0\nx = 0",
                "y",
                &[3.0, 4.0, 5.0],
            ),
            (
                554,
                "y = DELAYN(5, 2, 1)\nmodel delayn(x, t, i) = delayn\n\
                 delayn = DELAYN(x, t, 3, i)\nx = 0\nt = 0\ni = 0",
                "y",
                &[1.0, 1.0, 5.0],
            ),
            // What it gives is there as the run starts.
            (
                584,
                "y = INIT(f(5))\nmodel f(x) = f\nf = INIT(x)\nx = 0",
                "y",
                &[5.0],
            ),
            // What is given to one can be any equation, and keeps its brackets.
            (
                913,
                "a = 1\nb = 2\ny = SMTH1(IF NOT (a <> b) THEN 1 ELSE 0, 3)",
                "y",
                &[0.0],
            ),
            (913, "a = 3\ny = SMTH1(a ^ 2 ^ 2, 3)", "y", &[81.0]),
            (
                913,
                "y = SMTH1((IF 1 > 0 THEN 10 ELSE 20) / 2, 1)",
                "y",
                &[5.0],
            ),
            // The order of a delay can be 1.
            (0, "y = DELAYN(TIME * 4, 2, 1)", "y", &[0.0, 0.0, 2.0]),
            // A fixed delay has a time for each element.
            (
                0,
                "dim D = 2\ny[D] = DELAY(TIME, D, 0 - D)",
                "y[1]",
                &[-1.0, 0.0, 1.0],
            ),
            (
                0,
                "dim D = 2\ny[D] = DELAY(TIME, D, 0 - D)",
                "y[2]",
                &[-2.0, -2.0, 0.0],
            ),
        ],
    );
}

/// What a module gives is there as the run starts, whether it has a stock or not and
/// however deep it is (1028); and what a stock in one holds needs nothing that is
/// worked out at the step (591).
#[test]
fn a_stock_starts_by_what_a_module_gives() {
    const MODULES: &str = "k = 3\nmodule sub = plain in<-k\nmodule out = deep in<-k";
    const MODELS: &str = "model plain\nin = 0\nout = in * 10\nstaged = in * 10\n\
                          init staged = in * 100\nmodel deep\nin = 0\nmodule p = plain in<-in\n\
                          out = p.out\nstock level = 1 + in";
    let rows: &[Row] = &[
        ("stock y = sub.out + k", "y", &[30.0, 33.0, 36.0]),
        ("stock y = out.out + k", "y", &[30.0, 33.0, 36.0]),
        ("stock y = sub.staged + k", "y", &[300.0, 303.0, 306.0]),
        ("y = SMTH1(sub.out * 2, 2)", "y", &[60.0]),
        ("y = out.level", "y", &[1.0, 4.0, 7.0]),
    ];
    let rows: Vec<(String, &str, &[f64])> = rows
        .iter()
        .map(|(text, name, want)| (format!("{MODULES}\n{text}\n{MODELS}"), *name, *want))
        .collect();
    let rows: Vec<Row> = rows.iter().map(|r| (&r.0[..], r.1, r.2)).collect();
    check(&rows);
}

/// An initial equation can call what the equation itself calls, and each has its own
/// state (1034).
#[test]
fn an_initial_equation_has_functions_of_its_own() {
    met(
        "a = TIME + 1\nb = 2 * TIME + 3\ndim D = p q",
        &[
            (
                1034,
                "y = PREVIOUS(b * 3, 0)\ninit y = PREVIOUS(a * 2, 7)\nstock s = y",
                "y",
                &[0.0, 9.0, 15.0],
            ),
            (
                1034,
                "y = PREVIOUS(b * 3, 0)\ninit y = PREVIOUS(a * 2, 7)\nstock s = y",
                "s",
                &[7.0],
            ),
            (
                1034,
                "y[D] = SMTH1(b * D, 2)\ninit y[D] = SMTH1(a * D, 2)\nstock s[D] = y",
                "y[q]",
                &[6.0, 6.0, 8.0],
            ),
            (
                1034,
                "y[D] = SMTH1(b * D, 2)\ninit y[D] = SMTH1(a * D, 2)\nstock s[D] = y",
                "s[q]",
                &[2.0],
            ),
        ],
    );
}

/// An equation for no element is told, each with its name, and so is each element
/// that has none (905).
#[test]
fn an_array_with_other_elements_than_its_dimension_is_told() {
    let text = "dim D = a b\nx[a] = 1\nx[D.zeta] = 2\nx[D.bogus] = 3";
    let (project, _) = text::read(text);
    let found = crate::check(&project).findings;
    let told: Vec<_> = found.iter().map(|f| (f.kind, &f.message[..])).collect();
    let is_told = |kind, name: &str| told.iter().any(|t| t.0 == kind && t.1.contains(name));
    assert_eq!(told.len(), 3, "{told:?}");
    assert!(is_told(NoElement, "'zeta'") && is_told(NoElement, "'bogus'"));
    assert!(is_told(NoElementEquation, "'b'"), "{told:?}");
}

/// What is wrong with a dimension is told of it, and no element of it is said to be
/// missing; and a variable that is a table at one element and an equation at another
/// lacks nothing.
#[test]
fn nothing_is_told_beside_what_is_wrong() {
    let told = |text: &str| -> Vec<String> {
        let found = crate::check(&text::read(text).0).findings;
        found.into_iter().map(|f| f.message).collect()
    };
    let undeclared = told("y[Nosuch.a] = 1\ny[Nosuch.b] = 2");
    assert_eq!(undeclared, ["there is no dimension named 'Nosuch'"]);
    let mixed = "dim D = a b\ny[a] = (0,0) (1,7) of TIME\ny[b] = TIME * 5\nz[D] = y + 1";
    assert_eq!(told(mixed), [""; 0]);
}

/// Units go through modules in modules.
#[test]
fn units_are_wrong_however_many_modules_they_go_through() {
    let text = "clock month\nx = 1 ~ widget\nmodule m = middle in<-x\nmodel middle\nin = 0\n\
                module p = last in<-in\nmodel last\nin = 0 ~ gadget";
    let units = crate::check(&text::read(text).0).units;
    let told: Vec<_> = units
        .iter()
        .map(|f| (f.variable.as_deref(), &f.message[..]))
        .collect();
    let says = "its input 'in' is given units 'widget', but has 'gadget'";
    assert_eq!(told, [(Some("m"), says)]);
}

/// Elements with equations of one form are worked out at once. Those that only look
/// alike are not of one form, and those that are may not be side by side.
#[test]
fn elements_whose_equations_only_look_alike() {
    met(
        "dim D = a b c d\nz = TIME + 1\ntable t = (0,0) (10,100)",
        &[
            (
                0,
                "x[a] = z * TIME\nx[b] = z * DT",
                "x[b]",
                &[1.0, 2.0, 3.0],
            ),
            (
                0,
                "x[a] = z * TIME\nx[b] = z * DT",
                "x[a]",
                &[0.0, 2.0, 6.0],
            ),
            (
                0,
                "x[a] = INT(z / 2)\nx[b] = ABS(z / 2)",
                "x[b]",
                &[0.5, 1.0, 1.5],
            ),
            (
                0,
                "x[a] = IF z > 1 THEN z * 10 ELSE 3\nx[b] = IF z > 1 THEN z ELSE 4",
                "x[b]",
                &[4.0, 2.0, 3.0],
            ),
            (
                0,
                "x[a] = LOOKUP(t, z)\nx[b] = LOOKUP_FORWARD(t, z)",
                "x[b]",
                &[100.0],
            ),
            (
                0,
                "x[a] = z\nx[b] = z * 2\nx[c] = x[d] * 10\nx[d] = z * 4",
                "x[c]",
                &[40.0, 80.0, 120.0],
            ),
            (
                0,
                "x[a] = z * 1\nx[b] = z * 2\nx[c] = x[d] * 10\nx[d] = z * 4",
                "x[c]",
                &[40.0, 80.0, 120.0],
            ),
            // One table read by several rules at one place, past its end or not.
            (
                0,
                "y = LOOKUP(t, z * 20) + 1000 * LOOKUP_EXTRAPOLATE(t, z * 20)",
                "y",
                &[200_100.0, 400_100.0, 600_100.0],
            ),
            (
                0,
                "y = LOOKUP(t, z) + 1000 * LOOKUP_FORWARD(t, z) + 7 * LOOKUP_BACKWARD(t, z)\n\
                 also = LOOKUP(t, z) + LOOKUP_FORWARD(t, z) + LOOKUP_BACKWARD(t, z)",
                "y",
                &[100_010.0, 100_020.0, 100_030.0],
            ),
        ],
    );
}

/// What is as good as 0 does not hold, whatever it is the value of.
#[test]
fn a_condition_that_is_all_but_zero_does_not_hold() {
    met(
        "tiny = (TIME + 1) / 100000000000000000",
        &[
            (0, "y = IF tiny THEN 1 ELSE 2", "y", &[2.0]),
            (0, "y = IF ABS(tiny) THEN 1 ELSE 2", "y", &[2.0]),
            (
                0,
                "y = IF 1 / 100000000000000000 THEN 1 ELSE 2",
                "y",
                &[2.0],
            ),
            (
                0,
                "y = IF tiny THEN TIME * 3 + 1 ELSE TIME * 2 + 2",
                "y",
                &[2.0, 4.0, 6.0],
            ),
            (
                0,
                "y = IF ABS(tiny) THEN TIME * 3 + 1 ELSE TIME * 2 + 2",
                "y",
                &[2.0, 4.0, 6.0],
            ),
            (0, "y = IF NOT tiny THEN 1 ELSE 2", "y", &[1.0]),
            // Two numbers are one where no more than four others are between them:
            // at this size every second whole number is one.
            (
                0,
                "y = IF 10000000000000000 + TIME * 4 = 10000000000000000 THEN 1 ELSE 2",
                "y",
                &[1.0],
            ),
            (
                0,
                "y = IF 10000000000000000 + TIME * 10 = 10000000000000000 THEN 1 ELSE 2",
                "y",
                &[1.0, 2.0, 2.0],
            ),
        ],
    );
}

#[test]
fn a_function_of_time_or_of_rows_at_its_edges() {
    const ROWS: &str = "dim E = 2\ndim D = 3\ndim F = 2\ns[E,D] = IF E = 1 THEN 1 ELSE 0\n\
                        m[E,D] = E * 10 + D\nw[E,D,F] = E * 100 + D * 10 + F";
    met(
        ROWS,
        &[
            // One that ends before it starts is nothing yet as it starts.
            (0, "y = RAMP(1, 1, 0)", "y", &[0.0, 0.0, -1.0]),
            // How long a delay is has to be a number.
            (0, "y = DELAY(TIME, 0 / 0, 5)", "y", &[5.0, NAN]),
            // Where a row has nothing picked it is the row's own number.
            (
                0,
                "y[E] = VECTOR SELECT(s[E,*], m[E,*], E * 100, 0, 0)",
                "y[2]",
                &[200.0],
            ),
            (
                0,
                "y[E] = VECTOR SELECT(s[E,*], m[E,*], E * 100, 0, 0)",
                "y[1]",
                &[36.0],
            ),
            // A reduction of several numbers at each of several positions, for each row.
            (0, "y[E] = SUM(w[E,*,*])", "y[2]", &[1329.0]),
            (0, "y[E] = MAX(w[E,*,*])", "y[1]", &[132.0]),
            // Only some elements have another equation as the run starts.
            (
                0,
                "x[E] = TIME * E\nx[E.1] = TIME + 10\ninit x[E.1] = 7\ny = INIT(x[1])",
                "y",
                &[7.0],
            ),
            (
                0,
                "x[E] = TIME * E\nx[E.1] = TIME + 10\ninit x[E.1] = 7\nstock y[E] = x[E]",
                "y[1]",
                &[7.0],
            ),
        ],
    );
}

/// What one element reads by a number that is worked out is any of that row's, and
/// none of another's.
#[test]
fn a_row_that_reads_another_by_a_number() {
    met(
        "dim E = 2\ndim D = 2\nk = 1 + TIME",
        &[(
            0,
            "x[E.1,D.1] = x[2,k] + 1\nx[E.1,D.2] = x[2,k] + 2\n\
             x[E.2,D.1] = (TIME + 1) * 10\nx[E.2,D.2] = (TIME + 1) * 20",
            "x[1,2]",
            &[12.0, 42.0, NAN],
        )],
    );
}

/// An array function goes along the last dimension of what it is given, which are
/// those of each array in it in turn where none has all of them.
#[test]
fn an_argument_of_two_arrays_that_share_a_dimension() {
    let head = "dim D = 2\ndim E = 2\ndim F = 2\ndim G = 2\np[D,E] = 3 - D\nq[E,F,G] = G\n\
                y[D,E,F,G] = VECTOR SORT ORDER(p[D,E] * q[E,F,G], 1)";
    check(&[
        (head, "y[1,1,1,1]", &[0.0]),
        (head, "y[2,1,1,1]", &[0.0]),
        (head, "y[1,2,2,2]", &[1.0]),
    ]);
}

/// Whether an input is given, and which table: what a name that is not there says.
#[test]
fn a_part_or_a_table_that_is_not_an_elements_own() {
    met(
        "",
        &[
            // As long as the whole, by numbers, and not said to be a part.
            (
                0,
                "dim D = 3\ndim E = 3\nx[D] = D\ny = SUM(x[*:E])",
                "y",
                &[6.0],
            ),
            // One table is every element's, and of no element that there is not.
            (
                0,
                "dim D = 3\ntable g[D] = (0,1) (1,2)\ny[D] = LOOKUP(g[D + 1], 1)",
                "y[2]",
                &[2.0],
            ),
            (
                0,
                "dim D = 3\ntable g[D] = (0,1) (1,2)\ny[D] = LOOKUP(g[D + 1], 1)",
                "y[3]",
                &[NAN],
            ),
            (
                0,
                "dim D = 3\ntable g[D] = (0,1) (1,2)\ny = LOOKUP(g[2 + 2], 1)",
                "y",
                &[NAN],
            ),
            // The equation's first dimension by its place is that by its name.
            (
                0,
                "dim D = 3\nx[D] = D * 10\ny[D] = SUM(RANK(x[@1], 1))",
                "y[3]",
                &[3.0],
            ),
            (0, "y = 5 + ISMODULEINPUT(nosuch)", "y", &[5.0]),
            // `SELF` is the variable itself only in what it was a step ago.
            (0, "self = 5\ny = self * 2", "y", &[10.0]),
            // One table given to a model that has one for each element.
            (
                0,
                "table g = (0,1) (1,2)\ndim D = 2\nmodule m = sub t<-g\ny = m.o\nmodel sub\n\
                 table t[D] = (0,5) (1,6)\no = LOOKUP(t[2], 1)",
                "y",
                &[2.0],
            ),
        ],
    );
    refuse(&[(
        "dim D = 2\ntable g[D.1] = (0,1) (1,2)\ntable g[D.2] = (0,3) (1,4)\nmodule m = sub t<-g\n\
         y = m.o\nmodel sub\ntable t = (0,5) (1,6)\no = LOOKUP(t, 1)",
        Dimensions,
        "each element has a table, and the two are not over the same dimensions",
    )]);
}
