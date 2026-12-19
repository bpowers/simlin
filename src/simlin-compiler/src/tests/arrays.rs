// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Arrays: what a name or a subscript reads, reductions, and the functions that
//! give arrays.

use super::*;
use FindingKind::{Dimensions, Unsupported};

/// Which element a name reads: `x` over Region is 10, 20, 30, read from an
/// equation over State.
#[test]
fn a_subscript_reads_by_name_then_by_mapping() {
    let rows: &[(&str, &str, &str, &str, f64)] = &[
        ("p q r", "map State -> Region:", "x[State]", "p", 10.0),
        ("p q r", "map State -> Region:", "x", "q", 20.0),
        ("p q r", "map State -> Region:", "x[Region]", "r", 30.0),
        (
            "p q r",
            "map State -> Region: p=Cal q=Ann r=Bob",
            "x[State]",
            "p",
            30.0,
        ),
        (
            "p q r",
            "map State -> Region: p=Cal q=Ann r=Bob",
            "x[Region]",
            "q",
            10.0,
        ),
        (
            "p q r",
            "map Region -> State: Cal=p Ann=q Bob=r",
            "x",
            "r",
            20.0,
        ),
        // Where the names are all there a subscript on both sides goes by name,
        // one on the right alone by the mapping.
        (
            "Cal Ann Bob",
            "map State -> Region: Cal=Bob Ann=Cal Bob=Ann",
            "x[State]",
            "cal",
            30.0,
        ),
        (
            "Cal Ann Bob",
            "map State -> Region: Cal=Bob Ann=Cal Bob=Ann",
            "x[Region]",
            "cal",
            20.0,
        ),
    ];
    for (state, map, read, element, want) in rows {
        let head = format!(
            "dim Region = Ann Bob Cal\ndim State = {state}\n{map}\nx[Ann] = 10\nx[Bob] = 20\nx[Cal] = 30"
        );
        check_with(
            &head,
            &[(
                &format!("y[State] = {read}"),
                &format!("y[{element}]"),
                &[*want],
            )],
        );
    }
    // An aging chain over two overlapping parts of a dimension reads the group
    // before (Vensim's own output).
    let chain = "dim Age = Young Adult Old\ndim Younger = Young Adult\ndim Older = Adult Old\nmap Younger -> Older:\npop[Young] = 1\npop[Adult] = 2\npop[Old] = 3\ny[Older] = pop[Younger]";
    check(&[(chain, "y[adult]", &[1.0]), (chain, "y[old]", &[2.0])]);
}

const BASE: &str =
    "dim D = a b c\ndim R = p q\nx[a] = 1\nx[b] = 2\nx[c] = 4\nm[D,R] = x[D] * 10 + R";

#[test]
fn what_a_reference_reads() {
    check_with(
        BASE,
        &[
            ("y[D] = x / SUM(x[*])", "y[c]", &[4.0 / 7.0]),
            ("y[R,D] = m", "y[q,b]", &[22.0]),
            ("y[D] = m[D,q]", "y[c]", &[42.0]),
            // A star is the equation's second D where another subscript is its
            // first.
            ("s[D,D] = 1\ns[a,b] = 5\ny[D,D] = s[D,*]", "y[a,b]", &[5.0]),
            ("s[D,D] = 1\ns[a,b] = 5\ny[D,D] = s[*,D]", "y[b,a]", &[5.0]),
            ("y[D] = x[D - 1]", "y[c]", &[2.0]),
            ("y[D] = x[D - 1]", "y[a]", &[NAN]),
            ("y = x[TIME + 1]", "y", &[1.0, 2.0, 4.0]),
            ("y = x[TIME + 2]", "y", &[2.0, 4.0, NAN]),
            ("y[D] = m[TIME + 1, MIN(D, 2)]", "y[c]", &[12.0, 22.0, 42.0]),
            ("y[D] = m[D, TIME + 1]", "y[b]", &[21.0, 22.0, NAN]),
            ("y[D,R] = m[D - 1, TIME + 1]", "y[a,p]", &[NAN]),
            // A number for a subscript, a fraction of one, and one below the
            // first.
            ("y = x[2] * 100 + x[2.9] * 10 + x[0]", "y", &[221.0]),
            ("y = x[b] + b", "y", &[4.0]),
            ("y = R.q * 10 + D.c", "y", &[23.0]),
            // By the place of the equation's dimension, or by the number where
            // it has none of that place.
            ("y[D] = x[@1]", "y[b]", &[2.0]),
            ("y[R,D] = m[@2,@1]", "y[q,b]", &[22.0]),
            ("y = x[@3]", "y", &[4.0]),
            ("y[R,D] = m'", "y[q,c]", &[42.0]),
            // A dimension's name is the place along it, whichever of the
            // equation's it is read by.
            (
                "dim F = c a b\nmap F -> D: c=c a=a b=b\ny[F] = D * 10 + x",
                "y[c]",
                &[34.0],
            ),
            (
                "dim F = c a b\nmap F -> D: c=c a=a b=b\ny[F.c] = D * 10\ny[F.a] = F",
                "y[c]",
                &[30.0],
            ),
            (
                "y[a] = D * 10\ny[b] = D * 10\ny[c] = D * 10",
                "y[b]",
                &[20.0],
            ),
            ("dim M = v w\nmap M -> D: v=c\ny[M] = D", "y[v]", &[3.0]),
            ("dim M = v w\nmap M -> D: v=c\ny[M] = D", "y[w]", &[NAN]),
            ("y[D] = x[IF D = 1 THEN 3 ELSE D - 1]", "y[a]", &[4.0]),
            ("y[D] = x[IF D = 1 THEN 3 ELSE D - 1]", "y[c]", &[2.0]),
            // A variable may have a dimension's name.
            ("R = 2\ny = x[R]", "y", &[2.0]),
            ("dim P = b c\ny[P] = x[*:P]", "y[c]", &[4.0]),
            // As a value a part's element counts in the whole; in a subscript
            // it counts along what is subscripted.
            ("dim P = b c\nw[b] = 7\nw[c] = 8\ny[P] = P", "y[b]", &[2.0]),
            (
                "dim P = b c\nv[P] = P + 5\ny[P] = v[P - 1]",
                "y[c]",
                &[2.0 + 5.0],
            ),
            ("dim P = b c\ny[P] = x[P - 1]", "y[b]", &[1.0]),
            // One dimension twice: the first is the row and the second the
            // column.
            ("s[D,D] = D * 10\nt[D,D] = s[D,D] + x[D]", "t[b,c]", &[22.0]),
        ],
    );
}

/// An element a dimension lists twice is where it is listed first.
#[test]
fn an_element_listed_twice() {
    check(&[(
        "dim D = a a b\nx[D] = D\ny = x[a] * 10 + x[b]",
        "y",
        &[13.0],
    )]);
}

#[test]
fn reductions() {
    check_with(
        BASE,
        &[
            ("y = SUM(x[*])", "y", &[7.0]),
            // Bare, the equation's own dimension fixes the element, inside a
            // reduction too.
            ("y[D] = SUM(x)", "y[b]", &[2.0]),
            ("y[D] = SUM(x * 2)", "y[b]", &[4.0]),
            ("y[D] = SUM(m)", "y[a]", &[23.0]),
            ("y[R] = SUM(m[*,R])", "y[q]", &[76.0]),
            ("y = SUM(x[*] * m[*,p])", "y", &[11.0 + 42.0 + 164.0]),
            // Different dimensions make every pair.
            ("z[R] = R\ny = SUM(x[*] + z[*])", "y", &[23.0]),
            (
                "y = MAX(x[*]) + MIN(x[*]) + MEAN(x[*]) + SIZE(x[*])",
                "y",
                &[4.0 + 1.0 + 7.0 / 3.0 + 3.0],
            ),
            ("y = PROD(x[*]) + STDDEV(x[1:2])", "y", &[8.5]),
            ("y = SUM(x[*:P])\ndim P = b c", "y", &[6.0]),
            ("y = SUM(x[P.*])\ndim P = b c", "y", &[6.0]),
            ("y = SUM(D * x[*])", "y", &[17.0]),
            ("y = SIZE(D)", "y", &[3.0]),
            ("y = VECTOR SELECT(x[*], m[*,p], -1, 2, 0)", "y", &[11.0]),
            (
                "y[R] = VECTOR SELECT(x[*] > 1, m[*,R], -1, 0, 0)",
                "y[q]",
                &[64.0],
            ),
            (
                "y = VECTOR SELECT(x[*] > 9, m[*,p], -1, 0, 0)",
                "y",
                &[-1.0],
            ),
            // One table for each element, one for none, and one for them all.
            (
                "t[a] = (0,1) (1,2) of 0+0\nt[c] = (0,5) (1,9) of 0+0\ny[D] = LOOKUP(t[D], 0.5)",
                "y[a]",
                &[1.5],
            ),
            (
                "t[a] = (0,1) (1,2)\nt[c] = (0,5) (1,9)\ny[D] = LOOKUP(t[D], 0.5)",
                "y[c]",
                &[7.0],
            ),
            (
                "t[a] = (0,1) (1,2)\nt[c] = (0,5) (1,9)\ny[D] = LOOKUP(t, 0.5)",
                "y[b]",
                &[NAN],
            ),
            ("t[D] = (0,1) (1,3) of x[D] / 4", "t[b]", &[2.0]),
            (
                "t[D] = (0,1) (1,3) of x[D] / 4\nt[c] = (0,7) (1,9) of 0",
                "t[c]",
                &[7.0],
            ),
            (
                "t[D] = (0,1) (1,3) of x[D] / 4\nt[c] = (0,7) (1,9) of 0",
                "t[b]",
                &[2.0],
            ),
            ("t[D] = (0,1) (1,3) of x[D] / 4\nt[c] = 5", "t[c]", &[3.0]),
            // Of a variable written for one element, the others have nothing.
            (
                "t[b] = (0,1) (1,3) of 0.5\ny = t[a] * 10 + t[b]",
                "y",
                &[2.0],
            ),
            ("t[b] = (0,1) (1,3)\ny[D] = LOOKUP(t, 0.5)", "y[a]", &[NAN]),
            // One table is every element's, and before the first there is none.
            (
                "t[D] = (0,1) (1,3)\ny[D] = LOOKUP(t[D - 1], 0.5)",
                "y[b]",
                &[2.0],
            ),
            (
                "t[D] = (0,1) (1,3)\ny[D] = LOOKUP(t[D - 1], 0.5)",
                "y[a]",
                &[NAN],
            ),
            // An element with an equation of its own, and the rest.
            ("y[D] = x[D] * 10\ny[b] = 5", "y[b]", &[5.0]),
            ("y[D] = x[D] * 10\ny[b] = 5", "y[c]", &[40.0]),
            // An equation for an element there is none of is left out.
            ("y[D] = x[D] * 10\ny[old] = 5", "y[b]", &[20.0]),
            ("y[a] = 7\ny[old] = no such thing", "y[a]", &[7.0]),
            ("y[a] = 7\ny[a,b] = 5", "y[b]", &[0.0]),
        ],
    );
}

#[test]
fn functions_that_give_arrays() {
    let base = format!("{BASE}\nk[a] = 2\nk[b] = 1\nk[c] = 0");
    check_with(
        &base,
        &[
            ("y[D] = VECTOR SORT ORDER(x[D], -1)", "y[a]", &[2.0]),
            (
                "y[D] = VECTOR SORT ORDER(0/0 * (D - 2) + x[D], 1)",
                "y[a]",
                &[0.0],
            ),
            ("y[D] = RANK(x[D], -1)", "y[a]", &[3.0]),
            ("y[D] = RANK(x, -1)", "y[c]", &[1.0]),
            ("y[D] = RANK(x * -1, -1)", "y[c]", &[3.0]),
            ("y[D] = VECTOR ELM MAP(x[a], k[D])", "y[a]", &[4.0]),
            ("y[D] = VECTOR ELM MAP(x[a], k[D] - 1)", "y[c]", &[NAN]),
            ("y[D] = VECTOR ELM MAP(x[a], k[D] / 0 * 0)", "y[a]", &[NAN]),
            ("y[D,R] = VECTOR SORT ORDER(-m[D,R], 1)", "y[b,p]", &[1.0]),
        ],
    );
    // Everyone's request, and no one's.
    let base = "dim B = u v w\nr[u] = 10\nr[v] = 20\nr[w] = 5\npr[u] = 1\npr[v] = 5\npr[w] = 9";
    check(&[
        (
            &format!("{base}\ny[B] = ALLOCATE BY PRIORITY(r[B], pr[B], 3, 1, 40)"),
            "y[v]",
            &[20.0],
        ),
        // Who asks for nothing gets nothing, however high the priority.
        (
            &format!(
                "{base}\ny[B] = ALLOCATE BY PRIORITY(IF B = 3 THEN 0 ELSE r[B], pr[B], 3, 1, 20)"
            ),
            "y[w]",
            &[0.0],
        ),
        (
            &format!("{base}\ny[B] = ALLOCATE BY PRIORITY(r[B], pr[B], 3, 1, 0)"),
            "y[v]",
            &[0.0],
        ),
    ]);
    let shares = |kind: u32, extra: f64| {
        let text = format!(
            "dim B = u v w\ndim T = 4\nr[u] = 10\nr[v] = 20\nr[w] = 5\nq[B,T] = 0\npk[B] = {kind}\npr[u] = 1\npr[v] = 2\npr[w] = 3\np[B,T] = IF T = 1 THEN pk[B] ELSE IF T = 2 THEN pr[B] ELSE IF T = 3 THEN 2 ELSE {extra}\ny[B] = ALLOCATE AVAILABLE(r[B], p[B,1], 15)\nz = SUM(y[*])"
        );
        let mut run = ready(&text);
        run.to_end().unwrap();
        ["y[u]", "y[v]", "y[w]", "z"].map(|n| series(&run, n)[0])
    };
    for (kind, extra) in [(0, 0.0), (1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0), (5, 1.0)] {
        let [u, v, w, z] = shares(kind, extra);
        // All of what there is goes out, and the higher the priority the more
        // of what was asked for.
        assert!(
            w / 5.0 >= v / 20.0 && v / 20.0 >= u / 10.0,
            "kind {kind}: {u} {v} {w}"
        );
        assert!((z - 15.0).abs() < 1e-6 || kind == 0, "kind {kind}: {z}");
    }
    // By whole numbers.
    let [u, v, w, _] = shares(13, 0.0);
    assert!([u, v, w].iter().all(|x| x.fract() == 0.0));
}

/// An argument of an array function means what a variable that holds it would:
/// everything in it moves with the element.
#[test]
fn an_argument_is_what_a_variable_of_it_would_be() {
    let head = "dim D = a b c\ndim P = b c\ndim E = p q\ndim F = c a b\nmap F -> D: c=c a=a b=b\nx[a] = 30\nx[b] = 20\nx[c] = 11\ns[D] = x[D] * 10\nw[F] = x[F]\nm[D,E] = IF E = 1 THEN x[D] ELSE x[D] * D\npr[D] = 4 - D";
    let functions = [
        "VECTOR SORT ORDER(#, 1)",
        "RANK(#, 1)",
        "ALLOCATE BY PRIORITY(#, pr[D], 3, 1, 50)",
        "ALLOCATE BY PRIORITY(pr[D], #, 3, 1, 4)",
    ];
    for argument in [
        "x[D] * D",
        "x * D",
        "IF D = 3 THEN 100 ELSE x[D]",
        "x[D] * SUM(m[D,*])",
        "x[D] * SUM(IF E = 1 THEN 1 ELSE m[D,*])",
        "x[@1] * D",
        "x[D] * w",
        "x[D] * w[F]",
        "x[D] * F",
        "x[D] * PREVIOUS(D, D)",
        "x[D - 1] * D",
        "m[D,q]",
    ] {
        for function in functions {
            let run = |inside: &str| {
                let y = function.replace('#', inside);
                let mut run = ready(&format!("{head}\nq[D] = {argument}\ny[D] = {y}"));
                run.to_end().unwrap();
                run
            };
            let (own, named) = (run(argument), run("q[D]"));
            for y in ["y[a]", "y[b]", "y[c]"] {
                let same = series(&own, y)
                    .iter()
                    .zip(series(&named, y))
                    .all(|(a, b)| (a - b).abs() < 1e-9 || a.is_nan() && b.is_nan());
                assert!(
                    same,
                    "{function} of {argument}: {y} is {:?} and {:?}",
                    series(&own, y),
                    series(&named, y)
                );
            }
        }
    }
    check_with(
        head,
        &[
            // In a reduction too, a part's element counts in the whole.
            ("y = SUM(P * x[*:P])", "y", &[2.0 * 20.0 + 3.0 * 11.0]),
            ("y[P] = P * x[P]", "y[c]", &[33.0]),
            // A rank is among all that the argument goes over.
            ("y[E,D] = RANK(m[D,E], 1)", "y[p,a]", &[3.0]),
            ("y[E,D] = RANK(m[D,E - 0], 1)", "y[p,a]", &[3.0]),
            ("y[E,D] = VECTOR SORT ORDER(m', 1)", "y[p,a]", &[2.0]),
            // A sort is along the last dimension of the widest array in it,
            // whichever order the equation has them in.
            (
                "g[E] = 3 - E * 2\ny[E,D] = VECTOR SORT ORDER(g[E] * m[D,E] * 0 + m[D,E], 1)",
                "y[q,b]",
                &[1.0],
            ),
            (
                "g[E] = 3 - E * 2\nn[E,D] = m[D,E]\ny[E,D] = VECTOR SORT ORDER(g[E] * n[E,D], 1)",
                "y[p,a]",
                &[2.0],
            ),
            (
                "n[E,D] = m[D,E]\ny[E,D] = VECTOR SORT ORDER(E * n[E,D], 1)",
                "y[p,a]",
                &[2.0],
            ),
            ("y[E,D] = VECTOR SORT ORDER(m[D,E], 1)", "y[q,b]", &[1.0]),
            (
                "y[E,D] = VECTOR SORT ORDER(m[D,E] * 1, 1)",
                "y[q,c]",
                &[1.0],
            ),
            ("y[E,D] = VECTOR SORT ORDER(m[D,E], 1)", "y[p,a]", &[0.0]),
        ],
    );
    refuse_with(
        head,
        &[
            (
                "y[D] = ALLOCATE BY PRIORITY(x[a], pr[D], 3, 1, 50)",
                Dimensions,
                "an allocation is among the last of the requests' dimensions, and this is one request",
            ),
            (
                "y[P] = ALLOCATE BY PRIORITY(x[P], pr, 2, 1, 50)",
                Dimensions,
                "the priorities are over more than the requests",
            ),
        ],
    );
}

/// A part of a dimension in an array function is that part: what the same would
/// be of an array over it.
#[test]
fn array_functions_over_a_part_of_a_dimension() {
    let head = "dim All = a b c d\ndim Part = b c d\ndim E = p q\nx[a] = 5\nx[b] = 30\nx[c] = 10\nx[d] = 20\noff[All] = 4 - All\nm[E,All] = E * 100 - x[All]";
    let each = |text: &str, names: [&str; 3], want: [f64; 3]| {
        names
            .iter()
            .zip(want)
            .for_each(|(n, w)| check_with(head, &[(text, n, &[w])]));
    };
    let y = ["y[b]", "y[c]", "y[d]"];
    each(
        "y[Part] = VECTOR SORT ORDER(x[Part], 1)",
        y,
        [1.0, 2.0, 0.0],
    );
    each(
        "y[Part] = VECTOR SORT ORDER(x[Part], 0)",
        y,
        [0.0, 2.0, 1.0],
    );
    each("y[Part] = RANK(x[Part], 1)", y, [3.0, 1.0, 2.0]);
    each(
        "y[Part] = VECTOR SORT ORDER(x[Part] + 0 * TIME, 1) * 10",
        y,
        [10.0, 20.0, 0.0],
    );
    each(
        "y[Part] = ROUND(ALLOCATE BY PRIORITY(x[Part], off[Part], 3, 1, 25))",
        y,
        [25.0, 0.0, 0.0],
    );
    // From an element, an offset goes over all of the variable it is of.
    each(
        "y[Part] = VECTOR ELM MAP(x[a], off[Part])",
        y,
        [10.0, 30.0, 5.0],
    );
    each(
        "y[Part] = VECTOR ELM MAP(x[b], off[Part])",
        y,
        [20.0, 10.0, 30.0],
    );
    each("y[Part] = VECTOR ELM MAP(x[Part], off[Part])", y, [20.0; 3]);
    each(
        "y[Part] = VECTOR ELM MAP(x[c], off[Part])",
        y,
        [NAN, 20.0, 10.0],
    );
    each(
        "y[Part] = VECTOR ELM MAP(x, off[Part])",
        y,
        [10.0, 30.0, 5.0],
    );
    each(
        "y[Part] = VECTOR ELM MAP(x[Part] * 1, off[Part])",
        y,
        [20.0, 10.0, 30.0],
    );
    each(
        "y[E,Part] = VECTOR ELM MAP(m[E,a], off[Part])",
        ["y[p,b]", "y[q,b]", "y[q,d]"],
        [90.0, 190.0, 195.0],
    );
    each(
        "y[E,Part] = VECTOR SORT ORDER(m[E,Part], 1)",
        ["y[p,b]", "y[q,c]", "y[q,d]"],
        [0.0, 2.0, 1.0],
    );
    let within = "\nmodel f(s) = out\ns = 0\nv[All] = s * All\nw[All] = 1\n";
    check_with(
        head,
        &[
            ("y = SUM(VECTOR SORT ORDER(x[Part], 1))", "y", &[3.0]),
            (
                "y = SUM(VECTOR SORT ORDER(x[*:Part], 1) * x[*:Part])",
                "y",
                &[50.0],
            ),
            ("y = SUM(RANK(x[Part], 1))", "y", &[6.0]),
            ("y = SUM(VECTOR ELM MAP(x[a], off[Part]) * 1)", "y", &[45.0]),
            (
                "y = SUM(VECTOR ELM MAP(x[*], off[*:Part]) * 1)",
                "y",
                &[45.0],
            ),
            (
                "y[E] = SUM(VECTOR ELM MAP(m[E,*], off[*:Part]) * 1)",
                "y[q]",
                &[555.0],
            ),
            // Inside a function called for each element, its arrays are of that
            // call.
            (
                &format!("y[E] = f(E * 100){within}out = MAX(VECTOR ELM MAP(v[*], w[*]))"),
                "y[q]",
                &[400.0],
            ),
            (
                &format!("y[E] = f(E * 100){within}out = MIN(VECTOR ELM MAP(v[*], w[*]))"),
                "y[q]",
                &[400.0],
            ),
        ],
    );
    refuse_with(
        head,
        &[(
            "y[Part] = VECTOR SORT ORDER(x[All], 1)",
            Dimensions,
            "this is an array over 'all' where one value belongs",
        )],
    );
}

/// What an argument is sorted along: the last dimension of the widest array in
/// it, or of all of them in the order they are written where none has the
/// others' dimensions.
#[test]
fn a_sort_is_along_the_last_dimension_that_is_written() {
    let head = "dim A = p q\ndim B = u v w\na[p] = 1\na[q] = 2\nb[u] = 30\nb[v] = 10\nb[w] = 20\nm[A,B] = b[B] * a[A]\ns[A,A] = 5\ns[p,q] = 3\ns[q,p] = 7";
    check_with(
        head,
        &[
            (
                "y[A,B] = VECTOR SORT ORDER(a[A] + b[B], 1)",
                "y[q,u]",
                &[1.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(a[A] + b[B], 1)",
                "y[q,v]",
                &[2.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(b[B] + a[A], 1)",
                "y[p,v]",
                &[0.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(b[B] + a[A], 1)",
                "y[q,v]",
                &[1.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(a[A] + m[A,B], 1)",
                "y[q,v]",
                &[2.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(b[B] + m[A,B], 1)",
                "y[q,v]",
                &[2.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(a[*] + b[*], 1)",
                "y[q,v]",
                &[2.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(b[*] + a[*], 1)",
                "y[q,v]",
                &[1.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(a[A] + b[*], 1)",
                "y[q,v]",
                &[2.0],
            ),
            (
                "y[A,B] = VECTOR SORT ORDER(b[*] + a[A], 1)",
                "y[q,v]",
                &[1.0],
            ),
            // The rows are 5 3 and 7 5, and the columns 5 7 and 3 5.
            ("y[A,A] = VECTOR SORT ORDER(s[A,A], 1)", "y[p,q]", &[0.0]),
            ("y[A,A] = VECTOR SORT ORDER(s[A,A], 1)", "y[p,p]", &[1.0]),
            ("y[A,A] = VECTOR SORT ORDER(s[A,A], 1)", "y[q,p]", &[1.0]),
        ],
    );
}

/// However many reductions an equation has, only those inside each other need
/// axes at once.
#[test]
fn many_reductions_in_one_equation() {
    let many =
        |n: usize, one: &dyn Fn(usize) -> String| (0..n).map(one).collect::<Vec<_>>().join(" + ");
    let head = "dim D = a b c\ndim E = p q\nx[D] = D\nz[E] = E * 100\nm[D,E] = D * 10 + E";
    check_with(
        head,
        &[
            (
                &format!("y = {}", many(100, &|i| format!("SUM(x[*] * {i})"))),
                "y",
                &[4950.0 * 6.0],
            ),
            (
                &format!(
                    "y[E] = {}",
                    many(40, &|i| format!("SUM(m[*,*] * {i}) * SUM(m[*,E])"))
                ),
                "y[p]",
                &[780.0 * 129.0 * 63.0],
            ),
            // The outer one's axis is not the inner one's, whichever is met
            // first.
            ("y = SUM(SUM(x[*]) * x[*])", "y", &[36.0]),
            ("y = SUM(x[*] * SUM(x[*]) * x[*])", "y", &[84.0]),
            (
                "y = SUM(SUM(x[*]) * SUM(x[*] * SUM(x[*])) * x[*])",
                "y",
                &[6.0 * 36.0 * 6.0],
            ),
            (
                "y = SUM(x[*]) + SUM(SUM(m[*,*]) * x[*]) + SUM(z[*] * SUM(m[*,*] * x[*]))",
                "y",
                &[6.0 + 129.0 * 6.0 + 300.0 * 298.0],
            ),
            // Nor is one an array function works along, or what it gives.
            (
                "y = SUM(VECTOR SORT ORDER(x[*] * SUM(x[*]), -SUM(x[*])) * x[*])",
                "y",
                &[4.0],
            ),
            (
                "y = SUM(x[*] * VECTOR SELECT(x[*], x[*], SUM(x[*]), 0, 0))",
                "y",
                &[84.0],
            ),
            (
                "y = SUM(PREVIOUS(SUM(x[*] * TIME) * x[*], SUM(x[*])))",
                "y",
                &[18.0, 0.0, 36.0],
            ),
            (
                "y = SUM(SMTH1(SUM(x[*]) * x[*], SUM(x[*])) * SUM(x[*]))",
                "y",
                &[216.0],
            ),
        ],
    );
    let own = (0..40)
        .map(|i| format!("dim D{i} = {}\nx{i}[D{i}] = 1\n", i + 1))
        .collect::<String>();
    refuse(&[
        (
            &format!("{own}y = {}", many(40, &|i| format!("SUM(x{i}[*])"))),
            Unsupported,
            "more than 31 dimensions",
        ),
        (
            &format!("{own}y = SUM({})", many(40, &|i| format!("x{i}[*]"))),
            Unsupported,
            "more than 31 dimensions",
        ),
        (
            &format!("{own}y[{}] = 1", vec!["D0"; 33].join(",")),
            Unsupported,
            "more than 31 dimensions",
        ),
    ]);
}

/// A sum over two dimensions is of every pair, whether or not they happen to be
/// of one length.
#[test]
fn two_dimensions_in_a_sum_are_two() {
    let head = |n: usize| {
        format!(
            "dim P = 3\ndim Q = {n}\ndim D = a b c\ndim E = p q r\nv[P] = P\nw[Q] = Q * 10\nm[P,Q] = P * w[Q]\nx[D] = D\nz[E] = E * 10"
        )
    };
    check_with(
        &head(4),
        &[
            ("y = SUM(v[*] * w[*])", "y", &[600.0]),
            ("y[P] = w[P]", "y[2]", &[20.0]),
        ],
    );
    check_with(
        &head(3),
        &[
            ("y = SUM(v[*] * w[*])", "y", &[360.0]),
            ("y = SUM(x[*] * z[*])", "y", &[360.0]),
            ("y = SUM(m[*,*])", "y", &[360.0]),
            // In step where both are of one dimension.
            ("y = SUM(v[*] * m[*,1])", "y", &[140.0]),
            ("y = SUM(v[1:2] * v[2:3])", "y", &[8.0]),
            ("y = MAX(v[*] - w[*])", "y", &[-7.0]),
            // One value for each element, by place.
            ("y[P] = w", "y[2]", &[20.0]),
            ("y[P] = SUM(v[*] * w)", "y[2]", &[120.0]),
        ],
    );
}

/// An array of one dimension is read over another by its elements' names, or by
/// a mapping, or not at all.
#[test]
fn dimensions_that_have_nothing_to_do_with_each_other() {
    let head = "dim D = a b c\ndim E = p q r\ndim F = c a b\ndim G = a b\ndim N = 5\ndim M = 3\ndim K = 2 of N\nx[D] = D * 10\nz[E] = E\nn[N] = N * 10";
    refuse_with(
        head,
        &[
            (
                "y[E] = x",
                Dimensions,
                "'x' is an array over 'd' where one value belongs",
            ),
            (
                "y[E] = x[*]",
                Dimensions,
                "is an array over 'd' where one value belongs",
            ),
            (
                "y[E] = x[E]",
                Dimensions,
                "'x' has no element for 'p' of the equation's dimension 'e'",
            ),
            (
                "y[D] = x[D] * z",
                Dimensions,
                "is an array over 'e' where one value belongs",
            ),
            (
                "stock y[E] = 0 + x",
                Dimensions,
                "is an array over 'd' where one value belongs",
            ),
            // Numbers are not names.
            ("y[M] = x[M]", Dimensions, "has no element for '1'"),
            ("y[D] = n[D]", Dimensions, "has no element for 'a'"),
            (
                "y[G] = x",
                Dimensions,
                "is an array over 'd' where one value belongs",
            ),
            (
                "y = SUM(x[*:E])",
                Dimensions,
                "'e' is not a part of the dimension 'd'",
            ),
            (
                "y = RANK(x[E], 1)",
                Dimensions,
                "'e' is not a part of the dimension 'd'",
            ),
            (
                "y[D] = E",
                Dimensions,
                "the equation is not over the dimension 'e'",
            ),
        ],
    );
    check_with(
        head,
        &[
            ("y[F] = x", "y[a]", &[10.0]),
            ("y[F] = x[F]", "y[c]", &[30.0]),
            ("stock y[F] = 0 + x", "y[b]", &[0.0, 20.0, 40.0]),
            ("y[G] = x[G]", "y[b]", &[20.0]),
            ("y[K] = n[K] + SUM(n[*:K])", "y[2]", &[50.0]),
            ("y = SUM(n[*:M])", "y", &[60.0]),
            // What the text says to read by place is.
            ("y[E] = x[E + 0]", "y[q]", &[20.0]),
            ("y[E] = n[2:4]", "y[r]", &[40.0]),
            ("y[E] = n[2:3]", "y[r]", &[NAN]),
            ("y[E] = n[1:5]", "y[r]", &[30.0]),
            // Of a range of its own dimension, an equation reads the element of
            // its own that the range has.
            ("y[N] = n[2:4]", "y[1]", &[NAN]),
            ("y[N] = n[2:4]", "y[3]", &[30.0]),
        ],
    );
}

/// Two reductions of one number over different dimensions are two values.
#[test]
fn a_reduction_of_a_number_is_its_own_for_each_size() {
    check_with(
        "dim D = a b\ndim E = p q r\ndim F = 5\nx[D] = 1\nz[E] = 1\nw[F] = 1",
        &[
            (
                "y = SUM(IF 1 THEN 5 ELSE x[*]) + TIME\nv = SUM(IF 1 THEN 5 ELSE z[*]) + TIME",
                "v",
                &[15.0, 16.0, 17.0],
            ),
            (
                "y = SUM(IF 1 THEN TIME ELSE x[*])\nv = SUM(IF 1 THEN TIME ELSE w[*])",
                "v",
                &[0.0, 5.0, 10.0],
            ),
            (
                "y = VECTOR SELECT(IF 1 THEN 1 ELSE x[*], TIME, 0, 0, 0)\nv = VECTOR SELECT(IF 1 THEN 1 ELSE w[*], TIME, 0, 0, 0)",
                "v",
                &[0.0, 5.0, 10.0],
            ),
        ],
    );
}
