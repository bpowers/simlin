// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Arrays: what a name or a subscript reads, reductions, and the functions that
//! give arrays.

use super::*;
use FindingKind::{Dimensions, Unsupported};
use written_out::Random;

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
            ("y = x[b] + D.b", "y", &[4.0]),
            ("y = R.q * 10 + D.c", "y", &[23.0]),
            // By the place of the equation's dimension, or by the number where
            // it has none of that place.
            ("y[D] = x[@1]", "y[b]", &[2.0]),
            ("y[R,D] = m[@2,@1]", "y[q,b]", &[22.0]),
            ("y = x[@3]", "y", &[4.0]),
            ("y[R,D] = m'", "y[q,c]", &[42.0]),
            // Of a square one each number changes places with one of the same
            // dimension.
            (
                "dim N = 2\nsquare[N,N] = 0\nsquare[1,2] = 5\nsquare[2,1] = 7\ny[N,N] = square'",
                "y[1,2]",
                &[7.0],
            ),
            ("y[D] = x[D + 0.5]", "y[b]", &[2.0]),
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
            (
                "dim Mini = v w\nmap Mini -> D: v=c\ny[Mini] = D",
                "y[v]",
                &[3.0],
            ),
            (
                "dim Mini = v w\nmap Mini -> D: v=c\ny[Mini] = D",
                "y[w]",
                &[NAN],
            ),
            ("y[D] = x[IF D = 1 THEN 3 ELSE D - 1]", "y[a]", &[4.0]),
            ("y[D] = x[IF D = 1 THEN 3 ELSE D - 1]", "y[c]", &[2.0]),
            ("dim P = b c\ny[P] = x[*:P]", "y[c]", &[4.0]),
            // As a value a part's element counts in the part, or in the whole
            // where the part is declared to be of one; in a subscript that one
            // counts along what is subscripted.
            ("dim P = b c\ny[P] = P", "y[b]", &[1.0]),
            ("dim P = b c of D\ny[P] = P", "y[b]", &[2.0]),
            ("dim P = c b of D\ny[P] = P", "y[c]", &[3.0]),
            ("dim P = b c\ny[P] = x[P - 1]", "y[c]", &[1.0]),
            ("dim P = b c of D\ny[P] = x[P - 1]", "y[c]", &[2.0]),
            (
                "dim P = b c of D\ny[P] = x[P - 1 + 0 * TIME]",
                "y[b]",
                &[1.0],
            ),
            ("dim P = b c\nv[P] = P + 5\ny[P] = v[P - 1]", "y[c]", &[6.0]),
            (
                "dim P = b c of D\nv[P] = P + 5\ny[P] = v[P - 1]",
                "y[c]",
                &[2.0 + 5.0],
            ),
            (
                "dim P = b c of D\ny[D] = IF D = P.b THEN 1 ELSE 0",
                "y[a]",
                &[1.0],
            ),
            (
                "dim P = b c of D\ny = SUM(IF P = 3 THEN x[*:P] ELSE 0)",
                "y",
                &[4.0],
            ),
            // By a mapping onto the part, which is of another.
            (
                "dim P = b c of D\ndim G = u v\nmap G -> P: u=c v=b\ny[G] = P",
                "y[u]",
                &[3.0],
            ),
            ("dim P = 2 of N\ndim N = 3\ny[P] = P", "y[2]", &[2.0]),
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
            // A table for one element, and one for all the others.
            (
                "dim N = 3\ntable t[R,N] = (0,0) (10,100)\ntable t[p,1] = (0,0) (10,50)\ny[R,N] = LOOKUP(t, 5)",
                "y[q,3]",
                &[50.0],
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

/// The table to look up in can be picked as the model runs, by what picks an
/// element of any array: it gives what the values of all the tables, were they a
/// variable, would give by that index, before the first and past the last too.
#[test]
fn a_table_is_picked_as_an_element_is() {
    let head = "dim D = a b c\ndim E = p q\nrun 0 to 5 by 0.5 save 0.5\ni = TIME - 1\nj = 1 + INT(TIME) MOD 2\nx[D] = D / 4\nz = TIME / 6\nk[D] = 4 - D\ntable t[a] = (0,1) (1,2)\ntable t[b] = (0,5) (1,9)\ntable t[c] = (0,3) (0.5,30) (1,3)\ntable w[a,p] = (0,1) (1,2)\ntable w[a,q] = (0,10) (1,20)\ntable w[b,p] = (0,3) (1,4)\ntable w[b,q] = (0,30) (1,40)\ntable w[c,p] = (0,5) (1,6)\ntable w[c,q] = (0,50) (1,60)\none[D] = (0,1) (1,3)\nall[D,E] = (0,1) (1,3)";
    for (picked, named) in [
        ("y = LOOKUP(t[i], z)", "u[D] = LOOKUP(t[D], z)\ny = u[i]"),
        ("y = LOOKUP(one[i], z)", "u[D] = LOOKUP(one, z)\ny = u[i]"),
        (
            "v[D] = LOOKUP(all[D - 1,j], z)\ny = v[b] + (IF v[a] > 0 THEN 100 ELSE 0)",
            "u[E] = LOOKUP(one, z)\ny = u[j]",
        ),
        // An element's name is the element, whatever else has it.
        ("b = 3\ny = LOOKUP(t[b], z)", "y = LOOKUP(t[D.b], z)"),
        // Along one dimension, the other or both.
        (
            "y = LOOKUP(w[b,j], z)",
            "u[E] = LOOKUP(w[b,E], z)\ny = u[j]",
        ),
        (
            "y = LOOKUP(w[i,q], z)",
            "u[D] = LOOKUP(w[D,q], z)\ny = u[i]",
        ),
        (
            "y = LOOKUP(w[i,j], z)",
            "u[D,E] = LOOKUP(w[D,E], z)\ny = u[i,j]",
        ),
        // For each element of an equation, by what each has.
        (
            "v[D] = LOOKUP(w[D,j], x[D])\ny = v[b]",
            "u[D,E] = LOOKUP(w[D,E], x[D])\nv[D] = u[D,j]\ny = v[b]",
        ),
        (
            "v[D] = LOOKUP(t[k[D]], x[D] + z)\ny = v[a]",
            "y = LOOKUP(t[c], x[a] + z)",
        ),
        // In a reduction, and with one in what is looked up.
        (
            "y = SUM(LOOKUP(w[*,j], x[*]))",
            "u[D,E] = LOOKUP(w[D,E], x[D])\ny = SUM(u[*,j])",
        ),
        (
            "y = SUM(LOOKUP(t[k[*]], x[*]))",
            "y = LOOKUP(t[c], x[a]) + LOOKUP(t[b], x[b]) + LOOKUP(t[a], x[c])",
        ),
        (
            "y = LOOKUP(t[j], SUM(x[*]) / 2) + PREVIOUS(LOOKUP(t[j], z), 7)",
            "u[D] = LOOKUP(t[D], SUM(x[*]) / 2)\no[D] = LOOKUP(t[D], z)\ny = u[j] + PREVIOUS(o[j], 7)",
        ),
        (
            "y = LOOKUP_EXTRAPOLATE(t[j], 2 + z) + LOOKUP_FORWARD(t[j], z)",
            "u[D] = LOOKUP_EXTRAPOLATE(t[D], 2 + z)\no[D] = LOOKUP_FORWARD(t[D], z)\ny = u[j] + o[j]",
        ),
    ] {
        let run = |text: &str, compile: &dyn Fn(&str) -> Result<_, Vec<Finding>>| {
            let text = format!("{head}\n{text}");
            let (compiled, specs) = compile(&text).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
            let mut run = Run::new(compiled, specs).unwrap();
            run.to_end().unwrap();
            let bits = series(&run, "y").into_iter();
            bits.map(|v| if v.is_nan() { 0 } else { v.to_bits() })
                .collect::<Vec<_>>()
        };
        let named = run(named, &|text| compile(text, Limits::default()));
        for limits in [Limits::default(), in_loops(), in_parts()] {
            assert_eq!(
                run(picked, &|text| compile(text, limits)),
                named,
                "{picked}"
            );
        }
        assert_eq!(run(picked, &compile_alone), named, "{picked}");
    }
}

#[test]
fn functions_that_give_arrays() {
    let base = format!("{BASE}\nk[a] = 2\nk[b] = 1\nk[c] = 0");
    check_with(
        &base,
        &[
            ("y[D] = VECTOR SORT ORDER(x[D], -1)", "y[a]", &[2.0]),
            (
                "y[D] = VECTOR SORT ORDER(IF D = 1 THEN 0/0 ELSE x[D], 1)",
                "y[c]",
                &[0.0],
            ),
            // What is no number is after all that are, whichever way they go.
            (
                "y[D] = VECTOR SORT ORDER(IF D = 2 THEN 0/0 ELSE x[D], -1)",
                "y[b]",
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

/// Two who ask for 10 each, where there is 10: by two like curves the price is where
/// one is as far above half of its request as the other is below.
#[test]
fn an_allocation_by_the_width_and_the_elasticity_of_a_curve() {
    let text = |kind: u32, priorities: [f64; 2], width: f64, extra: f64| {
        let [u, v] = priorities;
        format!(
            "dim B = u v\ndim T = 4\nr[B] = 10\np[u,T.1] = {kind}\np[u,T.2] = {u}\np[u,T.3] = {width}\np[u,T.4] = {extra}\n\
             p[v,T.1] = {kind}\np[v,T.2] = {v}\np[v,T.3] = {width}\np[v,T.4] = {extra}\n\
             y[B] = ALLOCATE AVAILABLE(r[B], p[B,1], 10)"
        )
    };
    // Exponential, of width 2: at the price 2, which is 1 from each priority.
    let exponential = text(4, [1.0, 3.0], 2.0, 0.0);
    let below = 5.0 * f64::exp(-0.5);
    // Of an elasticity of 1: at the price 0.5, where 0.25 / 0.5 is one over 1 / 0.5.
    let elastic = text(5, [0.25, 1.0], 1.0, 1.0);
    let nothing = text(5, [0.0, 1.0], 1.0, 1.0).replace(", 10)", ", 5)");
    // A fixed quantity in whole numbers is what is whole of it, or nothing.
    let fixed = "dim B = u v\ndim T = 4\nr[u] = 2.5\nr[v] = 10\n\
                 p[B,T] = IF T = 1 THEN 10 ELSE IF T = 2 THEN 9 - 4 * B ELSE IF T = 3 THEN 1 ELSE 0\n\
                 y[B] = ALLOCATE AVAILABLE(r[B], p[B,1], 5)";
    check(&[
        (&exponential, "y[u]", &[below]),
        (&exponential, "y[v]", &[10.0 - below]),
        (&elastic, "y[u]", &[10.0 / 3.0]),
        (&elastic, "y[v]", &[20.0 / 3.0]),
        (fixed, "y[u]", &[2.0]),
        (fixed, "y[v]", &[0.0]),
        // The part of it that is no whole one needs nothing.
        (&fixed.replace(", 5)", ", 2.2)"), "y[u]", &[2.0]),
        // One of no priority gets nothing while there is a price.
        (&nothing, "y[u]", &[0.0]),
        (&nothing, "y[v]", &[5.0]),
    ]);
}

/// An argument of an array function means what a variable that holds it would:
/// everything in it moves with the element.
#[test]
fn an_argument_is_what_a_variable_of_it_would_be() {
    let head = "dim D = a b c\ndim P = b c of D\ndim E = p q\ndim F = c a b\nmap F -> D: c=c a=a b=b\nx[a] = 30\nx[b] = 20\nx[c] = 11\ns[D] = x[D] * 10\nw[F] = x[F]\nm[D,E] = IF E = 1 THEN x[D] ELSE x[D] * D\npr[D] = 4 - D\n\
        dim Big = d e f h\ndim Few = d e f of Big\nmap Few -> D:\ndim Turned = d f e\nmap Turned -> D: d=b f=a e=c\ndim Same = b c a\nu[Few] = 20 + 5 * SIN(Few * 2)\nv[Big] = 20 + 5 * SIN(Big * 3)\no[Same] = 20 + 5 * SIN(Same * 4)";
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
        // A star goes with the equation's element, of whichever dimension it is.
        "x[*]",
        "x[*] * D",
        "x[1:3]",
        "w[*]",
        "w[1:3]",
        "w[*] * D",
        "x[D] * w[*]",
        "w[*] * x[*]",
        "x[*] * w",
        "m[*,q]",
        "SUM(m)",
        "u[*]",
        "u[*] * D",
        "x[*] * u[*] * w[F]",
        "u[*:Turned]",
        "v[*:Few]",
        "v[*:Few] * x[*]",
        // One that only has the same elements, in another order.
        "o[*]",
        "o[*] * D",
        "x[D] * o[*]",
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
            // In a reduction too, a part's element counts in what it is of.
            ("y = SUM(P * x[*:P])", "y", &[2.0 * 20.0 + 3.0 * 11.0]),
            ("y[P] = P * x[P]", "y[c]", &[33.0]),
            // A rank is along the last dimension, as a sort is.
            ("y[E,D] = RANK(m[D,E], 0)", "y[q,b]", &[1.0]),
            ("y[E,D] = RANK(m[D,E - 0], 0)", "y[q,b]", &[1.0]),
            ("y[E,D] = RANK(m', 1)", "y[p,a]", &[3.0]),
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
            // Numbered dimensions of one length go together.
            (
                "dim N = 3\ndim Oth = 3\nl[Oth] = SIN(Oth * 2)\ny[N] = RANK(l[*], 1)",
                "y[1]",
                &[3.0],
            ),
            (
                "dim N = 3\ndim Oth = 3\nl[Oth,N] = SIN(5 * Oth + 7 * N)\ny[N,Oth] = RANK(l[*,*], 1)",
                "y[3,3]",
                &[1.0],
            ),
        ],
    );
    refuse_with(
        head,
        &[
            // Neither says whose priority is whose.
            (
                "y[D] = ALLOCATE BY PRIORITY(x[a], pr[*], 3, 1, 50)",
                Dimensions,
                "the priorities are over more than the requests",
            ),
            (
                "y[D] = ALLOCATE BY PRIORITY(x[D], pr[a], 3, 1, 50)",
                Dimensions,
                "a priority for each request, and this is one for all of them",
            ),
            (
                "y[P] = ALLOCATE BY PRIORITY(x[P], pr, 2, 1, 50)",
                Dimensions,
                "the priorities are over more than the requests",
            ),
            // A part has no element for each of the equation's.
            (
                "y[D] = RANK(x[1:2], 1)",
                Dimensions,
                "3 elements of 'd' and 2: give each as many",
            ),
            (
                "y[D] = RANK(w[1:2], 1)",
                Dimensions,
                "3 elements of 'f' and 2: give each as many",
            ),
            // A line for each element of another dimension is no one number.
            (
                "l[D,F] = D * F\ny[D] = RANK(l[*,*], 1)",
                Dimensions,
                "an array over 'f' where one value belongs",
            ),
            (
                "l[D,F] = D * F\ny[F] = RANK(l[*,*], 1)",
                Dimensions,
                "an array over 'd' where one value belongs",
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
        "y[E,Part] = VECTOR ELM MAP(m[E,a], off[Part])",
        ["y[p,b]", "y[q,b]", "y[q,d]"],
        [90.0, 190.0, 195.0],
    );
    each(
        "y[E,Part] = VECTOR SORT ORDER(m[E,Part], 1)",
        ["y[p,b]", "y[q,c]", "y[q,d]"],
        [0.0, 2.0, 1.0],
    );
    let within = "\nmodel f(s) = out\ns = 0\nv[All] = s * All\nw[All] = IF All = 4 THEN 0 ELSE 1\n";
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
                "y = SUM(VECTOR ELM MAP(x[*:Part], off[*:Part]) * 1)",
                "y",
                &[60.0],
            ),
            // Inside a function called for each element, its arrays are of that
            // call, and there is nothing after the last element of one.
            (
                &format!("y[E] = f(E * 100){within}out = VECTOR ELM MAP(v[c], 2)"),
                "y[p]",
                &[NAN],
            ),
            (
                &format!("y[E] = f(E * 100){within}out = VECTOR ELM MAP(v[b], -2)"),
                "y[q]",
                &[NAN],
            ),
            (
                &format!("y[E] = f(E * 100){within}out = VECTOR ELM MAP(v[b], -1)"),
                "y[q]",
                &[200.0],
            ),
            (
                &format!("y[E] = f(E * 100){within}out = MAX(VECTOR ELM MAP(v[*], w[*]))"),
                "y[q]",
                &[800.0],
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

/// The one rule of `VECTOR ELM MAP`: it counts from the element that its source
/// names, a star being the element that each term of a reduction is for. So a
/// map in a reduction is the same map as a variable, which is then reduced.
#[test]
fn a_map_in_a_reduction_is_a_variable_first() {
    let head = "dim D = a b c\ndim Late = b c of D\ndim R = r1 r2\nx[a] = 10\nx[b] = 20\nx[c] = 30\noff[a] = 1\noff[b] = 1\noff[c] = -2\nzero[D] = 0\nback[a] = 1\nback[b] = 0\nback[c] = -2\nup[D] = D - 1\nrow[r1] = 0\nrow[r2] = -1\none = 1\nm[R,D] = D * IF R = 1 THEN 1 ELSE 10";
    // The dimensions it is reduced over, its arguments, and the sum of it.
    let maps = [
        ("D", "x[D!], off[D!]", 60.0),
        ("D", "x[D!], zero[D!]", 60.0),
        ("D", "x[D!], 0", 60.0),
        ("D", "x[D!], one * 0", 60.0),
        ("R,D", "m[R!,D!], zero[D!]", 66.0),
        ("R,D", "m[R!,D!], row[R!]", 39.0),
        ("R,D", "m[R!,D!], 0", 66.0),
        ("D", "m[r2,D!], zero[D!]", 60.0),
        ("D", "m[r2,D!], back[D!]", 50.0),
        ("R", "m[R!,a], one", 22.0),
        ("Late,R", "x[Late!], row[R!]", 80.0),
        ("Late", "x[Late!], off[Late!]", 40.0),
        ("Late", "x[Late!], zero[Late!]", 50.0),
        ("Late,D", "x[Late!], zero[D!]", 150.0),
        ("D", "x[a], up[D!]", 60.0),
    ];
    for (over, arguments, sum) in maps {
        let stars = |text: &str| {
            let text = text.replace("Late!", "*:Late");
            text.replace("D!", "*").replace("R!", "*")
        };
        let whole: Vec<&str> = over.split(',').map(|_| "*").collect();
        let whole = whole.join(",");
        for function in ["SUM", "MAX", "MIN", "MEAN"] {
            let by = format!(
                "map[{over}] = VECTOR ELM MAP({})\ny = {function}(map[{whole}])",
                arguments.replace('!', "")
            );
            let mut run = ready(&format!("{head}\n{by}"));
            run.to_end().unwrap();
            let want = series(&run, "y");
            if function == "SUM" {
                assert_eq!(want, [sum; 3], "{arguments}");
            }
            for beside in ["", "0 + "] {
                let inside = format!(
                    "y = {function}({beside}VECTOR ELM MAP({}))",
                    stars(arguments)
                );
                check_with(head, &[(&inside, "y", &want)]);
            }
        }
    }
    check_with(
        head,
        &[
            // The row is the one that the equation is at, or that is named.
            ("y[R,D] = VECTOR ELM MAP(m[R,a], up[D])", "y[r2,c]", &[30.0]),
            ("y[D] = VECTOR ELM MAP(m[r2,D], 0)", "y[b]", &[20.0]),
            (
                "y[R] = SUM(VECTOR ELM MAP(m[R,a], up[*]))",
                "y[r2]",
                &[60.0],
            ),
            ("y[D] = SUM(VECTOR ELM MAP(x[a], up[D]))", "y[c]", &[30.0]),
            ("y = VECTOR ELM MAP(x[b], TIME)", "y", &[20.0, 30.0, NAN]),
            // The offset is rounded by itself, wherever it is counted from.
            ("y = VECTOR ELM MAP(x[c], -1.5)", "y", &[10.0]),
            // One that is known to be none before the run.
            ("y = VECTOR ELM MAP(x[2 - 2], 1)", "y", &[NAN]),
            // Each term is of no element, and there are as many.
            (
                "y[R] = 1\ny[r2] = SIZE(RANK(m[R + 1,*], 1))",
                "y[r2]",
                &[3.0],
            ),
            (
                "y[R] = 1\ny[r2] = SIZE(VECTOR ELM MAP(m[R + 1,*], 0))",
                "y[r2]",
                &[3.0],
            ),
            // As an argument of another function.
            (
                "y[D] = VECTOR SORT ORDER(VECTOR ELM MAP(x[a], up[D]), 0)",
                "y[a]",
                &[2.0],
            ),
            (
                "y[D] = VECTOR SORT ORDER(VECTOR ELM MAP(x[D], zero[D]), 0)",
                "y[a]",
                &[2.0],
            ),
        ],
    );
}

/// A reduction of one array over a range whose ends the model works out (XMILE
/// 1.0, section 3.7.1.2, which does not say what an end outside the dimension
/// or a range of nothing is). The rules are Simlin's own: an end is cut to a whole
/// number and to the dimension, one that is no number is before the first, and of
/// nothing the sum and the size are 0 and the rest no number.
#[test]
fn a_range_whose_ends_move() {
    let head = "dim D = a b c e\nx[a] = 10\nx[b] = 20\nx[c] = 40\nx[e] = 80";
    let ranges: &[(&str, &str, &[f64])] = &[
        ("2", "3", &[20.0, 40.0]),
        ("3", "2", &[]),
        ("3", "3", &[40.0]),
        ("0", "2", &[10.0, 20.0]),
        ("-5", "2", &[10.0, 20.0]),
        ("3", "9", &[40.0, 80.0]),
        ("0", "9", &[10.0, 20.0, 40.0, 80.0]),
        ("7", "9", &[]),
        ("1.6", "2.9", &[10.0, 20.0]),
        ("0/0", "2", &[10.0, 20.0]),
        ("2", "0/0", &[]),
        ("2", "INF", &[20.0, 40.0, 80.0]),
    ];
    for (from, to, xs) in ranges {
        let n = xs.len() as f64;
        let mean = xs.iter().sum::<f64>() / n;
        let variance = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
        let of = |f: fn(f64, f64) -> f64| xs.iter().copied().reduce(f).unwrap_or(NAN);
        for (function, want) in [
            ("SUM", xs.iter().sum()),
            ("PROD", xs.iter().product()),
            ("SIZE", n),
            ("MEAN", mean),
            ("STDDEV", variance.sqrt()),
            ("MAX", of(f64::max)),
            ("MIN", of(f64::min)),
        ] {
            let text = format!(
                "from = {from} + 0 * TIME\nto = {to} + 0 * TIME\ny = {function}(x[from:to])"
            );
            check_with(head, &[(&text, "y", &[want])]);
        }
    }
    let head = format!("{head}\ndim R = p q\nm[R,D] = R * 100 + D\nsq[D,D] = x[D]\nn = 1 + TIME");
    check_with(
        &head,
        &[
            // The ends as they change.
            ("y = SUM(x[n:3])", "y", &[70.0, 60.0, 40.0]),
            ("y = SUM(x[b:n])", "y", &[0.0, 20.0, 60.0]),
            // The equation's element is an end.
            ("y[D] = SUM(x[1:D])", "y[c]", &[70.0]),
            ("y[D] = SUM(x[D-1:D+1])", "y[a]", &[30.0]),
            ("y[D] = MAX(x[D+1:n])", "y[a]", &[NAN, 20.0, 40.0]),
            // Beside a dimension that is named, picked, or gone through whole.
            ("y = SUM(m[q,n:3])", "y", &[606.0, 405.0, 203.0]),
            ("y = SUM(m[n,2:n])", "y", &[0.0, 202.0, NAN]),
            ("y = SUM(m[*,1:n])", "y", &[302.0, 606.0, 912.0]),
            ("y = MEAN(m[*,1:n])", "y", &[151.0, 151.5, 152.0]),
            ("y = SIZE(m[*,1:n])", "y", &[2.0, 4.0, 6.0]),
            (
                "y = STDDEV(m[*,1:n])",
                "y",
                &[50.0, 2500.25_f64.sqrt(), (2500.0_f64 + 2.0 / 3.0).sqrt()],
            ),
            ("y[R] = SUM(m[R,1:n])", "y[q]", &[201.0, 403.0, 606.0]),
            ("y = SUM(m[1:n,1:n])", "y", &[101.0, 606.0, 912.0]),
            // One dimension twice: the range is along the first alone.
            (
                "y = SUM(sq[1:n,*]) - IF n < 2 THEN SUM(sq[1:1,*]) ELSE IF n < 3 THEN SUM(sq[1:2,*]) ELSE SUM(sq[1:3,*])",
                "y",
                &[0.0],
            ),
            // As a part of an equation, and as a part of another reduction.
            ("y = SUM(x[1:n]) + SUM(x[*])", "y", &[160.0, 180.0, 220.0]),
            (
                "y = SUM(SUM(x[1:n]) * x[*])",
                "y",
                &[1500.0, 4500.0, 10500.0],
            ),
            ("y = SUM(x[SUM(x[1:n]) / 10:4])", "y", &[150.0, 120.0, 0.0]),
        ],
    );
}

/// What goes along one dimension in a reduction goes together: all of it with
/// all of it, and a slice with one of its length, by place. A slice beside a
/// longer one, or beside all, says nothing of what goes with what.
#[test]
fn slices_that_go_together_have_one_length() {
    let head = "dim D = a b c\ndim E = p q\nx[D] = D\ny[D] = D * 10\nm[D,D] = x[@1] * 10 + x[@2]\nn[D,E] = 1\nz[E] = E";
    check_with(
        head,
        &[
            ("s = SUM(x[1:2] * y[1:2])", "s", &[50.0]),
            ("s = SUM(x[1:2] * y[2:3])", "s", &[80.0]),
            // One array along two dimensions, and another along the one of its
            // length, whichever is first.
            ("s = SUM(m[1:2,*] * x[*])", "s", &[208.0]),
            ("s = SUM(x[*] * m[1:2,*])", "s", &[208.0]),
            ("s = SUM(m[1:2,*])", "s", &[102.0]),
            // Two dimensions are two, and every pair of theirs is meant.
            ("s = SUM(x[1:2] * z[*])", "s", &[9.0]),
        ],
    );
    let says = "are gone through together, and are 2 elements of 'd' and 3";
    for (equation, says) in [
        ("s = SUM(x[1:2] * y[*])", says),
        ("s = SUM(x[*] * y[1:2])", "are 3 elements of 'd' and 2"),
        ("s = SUM(x[1:2] * y[1:3])", says),
        ("s = MAX(x[2:3] + n[*,p])", says),
        ("s = SUM(RANK(x[1:2] * y[*], 1))", says),
    ] {
        refuse_with(head, &[(equation, Dimensions, says)]);
    }
}

/// A part of a longer array is no second name for it: its elements are not side
/// by side there.
#[test]
fn a_part_by_a_second_name() {
    let head =
        "dim N = 5\ndim P = 3 of N\ndim E = p q\nx[E,N] = E * 10 + N + TIME * 0\ny[E,P] = x[E,P]";
    check(&[(head, "y[q,1]", &[21.0]), (head, "y[q,3]", &[23.0])]);
    let both = "dim N = 5\ndim P = 3 of N\ndim M = 4\ndim Q = 2 of M\n\
                x[N,M] = N * 10 + M + TIME * 0\ny[P,Q] = x[P,Q]";
    check(&[(both, "y[2,1]", &[21.0]), (both, "y[3,2]", &[32.0])]);
}

/// What an allocation is: nobody gets more than was asked for, together they get
/// no more than there is, and they get all of it but for what whole numbers and
/// a fixed quantity leave over. Whatever the curves are, how far apart, and how
/// little there is.
#[test]
fn an_allocation_gives_out_what_there_is() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for _ in 0..600 {
        let whole = if random.one_in(4) { 10 } else { 0 };
        let mut text = "dim D = a b c\ndim K = kind priority width extra".to_string();
        let mut asked = Vec::new();
        for d in ["a", "b", "c"] {
            let request = random.pick(&[0.0, 0.25, 1.0, 10.0, 100.5, 1e6, -5.0]);
            let kind = random.below(6) + whole;
            asked.push((f64::max(request, 0.0), kind));
            let priority = random.pick(&["0", "1", "5", "5", "-3", "100"]);
            let width = random.pick(&["0", "0.1", "1", "30"]);
            let extra = random.pick(&["0", "0.5", "1", "3"]);
            text += &format!(
                "\nr[{d}] = {request}\np[{d},kind] = {kind}\np[{d},priority] = {priority}\np[{d},width] = {width}\np[{d},extra] = {extra}"
            );
        }
        let wanted: f64 = asked.iter().map(|a| a.0).sum();
        let available = wanted * random.pick(&[0.0, 1e-7, 1e-4, 0.3, 0.999, 1.2]);
        text += &format!("\ny[D] = ALLOCATE AVAILABLE(r[D], p[D,kind], {available})");
        let (compiled, specs) = compile(&text, Limits::default()).unwrap();
        let mut run = Run::new(compiled, specs).unwrap();
        run.to_end().unwrap();
        let given = ["y[a]", "y[b]", "y[c]"].map(|y| series(&run, y)[0]);
        let near = 1e-9 * available.max(1.0);
        let short = available < wanted;
        for (given, (asked, kind)) in given.iter().zip(&asked) {
            assert!(*given >= 0.0 && *given <= asked + near, "{text}\n{given}");
            let whole = *kind < 10 || !short || given.fract() == 0.0;
            assert!(whole, "{text}\n{given}");
            let fixed = *kind != 0 || *given == 0.0 || given == asked;
            assert!(fixed, "{text}\n{given}");
        }
        let all: f64 = given.iter().sum();
        assert!(all <= available + near, "{text}\n{given:?} is {all}");
        if asked.iter().all(|(_, kind)| (1..=5).contains(kind)) {
            assert!(
                all >= available.min(wanted) - near,
                "{text}\n{given:?} is {all}"
            );
        }
    }
    // Far past the priorities, and by curves that no price brings down, which
    // are all cut alike.
    let three = "dim D = a b c\ndim K = 4\nr[D] = 100\ny = SUM(ALLOCATE AVAILABLE(r[*], p[*,1], 10))\np[D,K] = IF K = 1 THEN 5 ELSE IF K = 2 THEN 1 ELSE IF K = 3 THEN 1 ELSE #";
    let near = |extra: &str| three.replace('#', extra) + "\nz = ROUND(y * 1000000) / 1000000";
    check(&[(&near("1"), "z", &[10.0]), (&near("0"), "z", &[10.0])]);
}

/// Every action there is, on the selection 1, 0, 3, -2 and the values 2, 4, 6,
/// 0.5, whose products are 2, 18 and -1. An action that Vensim's run does not
/// use, or one that is no number, gives no number.
#[test]
fn each_action_of_vector_select() {
    let weighted = [19.0, -36.0, -1.0, 18.0, 19.0 / 3.0];
    let alone = [8.5, 6.0, 0.5, 6.0, 8.5 / 3.0];
    // 2^1 * 6^3 * 0.5^-2.
    let raised = 1728.0;
    let head = "dim D = a b c d\ns[a] = 1\ns[b] = 0\ns[c] = 3\ns[d] = -2\nx[a] = 2\nx[b] = 4\nx[c] = 6\nx[d] = 0.5";
    let actions = (weighted.into_iter().chain([raised]).chain(alone))
        .enumerate()
        .map(|(action, want)| (action.to_string(), want));
    let others = ["11", "-1", "0/0"].map(|action| (action.to_string(), NAN));
    for (action, want) in actions.chain(others) {
        let text = format!("y = VECTOR SELECT(s[*], x[*], -9, {action}, 0)");
        check_with(head, &[(&text, "y", &[want])]);
    }
}

/// A row is the same row whichever way the equation says it, and so it is inside
/// a function that has a value for each element: every kind of call there is but
/// a reduction, which leaves one number.
#[test]
fn a_row_can_be_what_a_function_gives_for_each_element() {
    let head = "dim D = a b c\nx[D] = IF D = 1 THEN 20 ELSE IF D = 2 THEN 30 ELSE 10\ntable w = (0,0) (100,100)";
    for of in ["x", "x[D]", "x[*]"] {
        for row in [
            of.to_string(),
            format!("ABS({of})"),
            format!("MAX({of}, 0)"),
            format!("MEAN({of}, 0)"),
            format!("INIT({of})"),
            format!("SMTH1({of}, 2)"),
            format!("RANK({of}, 1)"),
            format!("w({of})"),
            format!("LOOKUP(w, {of})"),
            format!("(IF {of} > 5 THEN {of} ELSE 0)"),
            format!("({of} + SUM(x[*]) + VECTOR SELECT(x[*], x[*], 0, 0, 0))"),
        ] {
            for (function, want) in [
                ("RANK", [2.0, 3.0, 1.0]),
                ("VECTOR SORT ORDER", [2.0, 0.0, 1.0]),
            ] {
                let text = format!("y[D] = {function}({row}, 1)");
                for (e, value) in ["a", "b", "c"].iter().zip(want) {
                    check_with(head, &[(&text, &format!("y[{e}]"), &[value])]);
                }
            }
        }
        // At the first step the lag of all is 0, and a row of the same number is
        // in the order it is listed.
        let text = format!("y[D] = RANK(PREVIOUS({of}), 1)");
        check_with(
            head,
            &[(&text, "y[a]", &[1.0, 2.0]), (&text, "y[c]", &[3.0, 1.0])],
        );
    }
}

/// A function of a row has a row for each element of the other dimensions: of
/// those that the equation is over the one that it is at, whether or not it is
/// in a reduction.
#[test]
fn a_row_for_each_element_of_the_other_dimensions() {
    let head = "dim R = A B C\ndim F = c1 c2 c3 c4 c5\nv[A,c1] = 140\nv[A,c2] = 5788\nv[A,c3] = 5685\nv[A,c4] = 4946\nv[A,c5] = 5890\nv[B,c1] = 8036\nv[B,c2] = 3975\nv[B,c3] = 1449\nv[B,c4] = 9261\nv[B,c5] = 8141\nv[C,c1] = 8050\nv[C,c2] = 6614\nv[C,c3] = 927\nv[C,c4] = 1263\nv[C,c5] = 4399\nw[F,R] = v[R,F]\nfirst[F] = 3 * F\nby[R,F] = IF R = 2 THEN 18 - 3 * F ELSE 3 * F\nk = 7";
    check_with(
        head,
        &[
            // Vensim's ranks of these numbers: the first step of its run in
            // test/test-models/tests/vector_order.
            ("y[R,F] = RANK(v[R,F], 1)", "y[a,c2]", &[4.0]),
            ("y[R,F] = RANK(v[R,F], 1)", "y[b,c1]", &[3.0]),
            ("y[R,F] = RANK(v[R,F], 0)", "y[b,c1]", &[3.0]),
            ("y[R,F] = RANK(v[R,F], 0)", "y[c,c3]", &[5.0]),
            ("y[F,R] = RANK(w[F,R], 1)", "y[c5,b]", &[3.0]),
            ("y[R,F] = RANK(v[R,F], 0.4)", "y[a,c2]", &[4.0]),
            ("y[R,F] = RANK(v[R,F], -2)", "y[a,c2]", &[2.0]),
            ("y[F] = RANK(v[B,F], 1)", "y[c4]", &[5.0]),
            ("y = SUM(RANK(v[*,*], 1))", "y", &[45.0]),
            // The dimension it goes along is the equation's, so a reduction over
            // another has the equation's place in it.
            (
                "one[R] = 1\ny[F] = SUM(one[*] * RANK(v[A,F], 1))",
                "y[c2]",
                &[12.0],
            ),
            (
                "one[R] = 1\nfew[F] = v[A,F]\ny[F] = SUM(one[*] * RANK(few, 0))",
                "y[c2]",
                &[6.0],
            ),
            (
                "one[R] = 1\ny[F] = SUM(one[*] * VECTOR SORT ORDER(v[A,F], 1))",
                "y[c2]",
                &[9.0],
            ),
            ("y[F] = SUM(RANK(v[*,F], 1))", "y[c1]", &[9.0]),
            // A star is the reduction's, though the equation is over the same
            // dimension: beside it `F` is where the equation is.
            ("y[F] = SUM(RANK(v[A,*], 1))", "y[c1]", &[15.0]),
            ("y[F] = SUM(RANK(v[A,*] + v[A,F], 1))", "y[c1]", &[15.0]),
            ("y[F] = SUM(RANK(v[A,F] + v[A,*], 1))", "y[c1]", &[15.0]),
            (
                "y[F] = SUM(RANK(RANK(v[A,*], 1), 0) * v[A,*])",
                "y[c1]",
                &[2.0 * 5788.0 + 5.0 * 140.0 + 3.0 * 5685.0 + 4.0 * 4946.0 + 5890.0],
            ),
            (
                "y[R,F] = SUM(w[*,R] * 0 + RANK(v[R,F], 1))",
                "y[b,c1]",
                &[15.0],
            ),
            (
                "one[R] = 1\ny[F] = ROUND(SUM(one[*] * ALLOCATE BY PRIORITY(v[A,F] / 100, first[F], 3, 1, 100)) * 1000) / 1000",
                "y[c5]",
                &[176.7],
            ),
            // The region is the equation's, in a reduction too.
            ("y[R] = SUM(RANK(v[R,*], 1))", "y[b]", &[15.0]),
            ("y[R] = SUM(VECTOR SORT ORDER(v[R,*], 1))", "y[b]", &[10.0]),
            (
                "y[R] = SUM(RANK(v[R,*], 1) * v[R,*])",
                "y[a]",
                &[140.0 + 4.0 * 5788.0 + 3.0 * 5685.0 + 2.0 * 4946.0 + 5.0 * 5890.0],
            ),
            // 100 for each region, by the same priorities or by its own.
            (
                "y[R,F] = ROUND(ALLOCATE BY PRIORITY(v[R,F], first[F], 3, 1, 100) * 1000) / 1000",
                "y[b,c5]",
                &[100.0],
            ),
            (
                "y[R,F] = ROUND(ALLOCATE BY PRIORITY(v[A,F] / 100, by[R,F], 3, 1, 100) * 1000) / 1000",
                "y[b,c3]",
                &[40.72],
            ),
            (
                "y[R,F] = ROUND(ALLOCATE BY PRIORITY(v[A,F] / 100, by[R,F], 3, 1, R) * 1000) / 1000",
                "y[c,c5]",
                &[3.0],
            ),
            (
                "y[F,R] = ROUND(ALLOCATE BY PRIORITY(v[A,F] / 100, first[F], 3, 1, 1) * 1000) / 1000",
                "y[c5,b]",
                &[1.0],
            ),
            (
                "y = ROUND(SUM(ALLOCATE BY PRIORITY(v[*,*], first[*], 3, 1, 100)))",
                "y",
                &[300.0],
            ),
            (
                "y[R] = ROUND(SUM(ALLOCATE BY PRIORITY(v[R,*], first[*], 3, 1, 100)))",
                "y[c]",
                &[100.0],
            ),
            // An element that has the name of a dimension is the element.
            (
                "dim E = r x\nu[F,E] = F * 10\ny[F] = RANK(u[F,r], 0)",
                "y[c5]",
                &[1.0],
            ),
            // A row that there is not has no order.
            (
                "y[R,F] = VECTOR SORT ORDER(v[R - 1,F], 1)",
                "y[a,c1]",
                &[NAN],
            ),
            (
                "y[R,F] = VECTOR SORT ORDER(v[R - 1,F], 1)",
                "y[b,c4]",
                &[1.0],
            ),
            ("y[F] = RANK(v[k,F], 1)", "y[c1]", &[NAN]),
            // One number is a row of one.
            ("y[R] = RANK(k, 1)", "y[c]", &[1.0]),
            ("y[R] = VECTOR SORT ORDER(v[B,c1], 1)", "y[c]", &[0.0]),
            (
                "y[R] = ROUND(ALLOCATE BY PRIORITY(v[A,c1], k, 1, 1, 200) * 1000) / 1000",
                "y[a]",
                &[140.0],
            ),
            (
                "y = ROUND(ALLOCATE BY PRIORITY(k, k, 1, 1, 5) * 1000) / 1000",
                "y",
                &[5.0],
            ),
            ("y = SUM(RANK(k, 1))", "y", &[1.0]),
        ],
    );
}

/// Priorities over another dimension than the requests' go with those that have
/// the same names, or that they are mapped to, in whichever order.
#[test]
fn a_priority_goes_with_the_request_of_its_name() {
    let head = "dim Farm = f1 f2 f3\ndim Order = f3 f1 f2\ndim Again = f1 f2 f3\ndim Owner = o1 o2 o3\ndim Turned = u1 u2 u3\ndim Other = f1 f2 g\nmap Owner -> Farm:\nmap Turned -> Farm: u1=f3 u2=f2 u3=f1\ndim Row = 3\ndim Col = 3\ndemand[Farm] = 10\nwant[Row,Col] = 10\nflipped[Col,Row] = Col * 10 + Row";
    for (over, element) in [
        ("Farm", "f1"),
        ("Again", "f1"),
        ("Owner", "o1"),
        // By place `f1` would have the priority of `f3`.
        ("Order", "f1"),
        ("Turned", "u3"),
    ] {
        for prio in ["prio[*]", &format!("prio[{over}]"), "prio"] {
            let text = format!(
                "prio[{over}] = IF {over} = {over}.{element} THEN 9 ELSE 1\ny[Farm] = ALLOCATE BY PRIORITY(demand[*], {prio}, 0, 1, 10)"
            );
            check_with(head, &[(&text, "y[f1]", &[10.0]), (&text, "y[f3]", &[0.0])]);
        }
        // In a reduction too: a stock of 10 is all given to `f1`, who has 100 of it.
        let text = format!(
            "prio[{over}] = IF {over} = {over}.{element} THEN 9 ELSE 1\nworth[Farm] = IF Farm = 1 THEN 100 ELSE 1\ny = SUM(ALLOCATE BY PRIORITY(demand[*] * worth[*] / worth[*], prio[*], 0, 1, 10) * worth[*])"
        );
        check_with(head, &[(&text, "y", &[1000.0])]);
    }
    check_with(
        head,
        &[
            // The same dimensions in another order are not another's.
            (
                "y[Row,Col] = ALLOCATE BY PRIORITY(want[*,*], flipped[*,*], 0, 1, 10)",
                "y[2,3]",
                &[10.0],
            ),
            // By a part of the priorities' own dimension that has the requesters
            // in another order: `f2` has 9 and `f3` 5.
            (
                "dim Some = f2 f3 of Farm\ndim Back = f3 f2\nprio[Farm] = IF Farm = 2 THEN 9 ELSE 5\nof[Some] = 10\ny[Some] = ROUND(ALLOCATE BY PRIORITY(of[Some], prio[Back], 0, 1, 15))",
                "y[f2]",
                &[10.0],
            ),
            (
                "dim Some = f2 f3 of Farm\ndim Back = f3 f2\nprio[Farm] = IF Farm = 2 THEN 9 ELSE 5\nof[Some] = 10\ny[Some] = ROUND(ALLOCATE BY PRIORITY(of[Some], prio[Back], 0, 1, 15))",
                "y[f3]",
                &[5.0],
            ),
            (
                "dim Kind = curve priority width extra\npp[Order,Kind] = IF Kind = 2 THEN IF Order = 2 THEN 9 ELSE 1 ELSE 1\ny[Farm] = ALLOCATE AVAILABLE(demand[Farm], pp[Order,curve], 10)",
                "y[f1]",
                &[10.0],
            ),
        ],
    );
    refuse_with(
        head,
        &[(
            "prio[Other] = 1\ny[Farm] = ALLOCATE BY PRIORITY(demand[*], prio[*], 0, 1, 10)",
            Dimensions,
            "the priorities are over more than the requests",
        )],
    );
}

/// What an argument is sorted along: the last dimension of the array in it that has all
/// the others'. Where none has, or two have and end with different ones, only the order
/// of writing would say, and it is refused.
#[test]
fn a_sort_is_along_the_last_dimension_that_an_array_says() {
    let head = "dim I = p q\ndim J = u v w\na[p] = 1\na[q] = 2\nb[u] = 30\nb[v] = 10\nb[w] = 20\nm[I,J] = b[J] * a[I]\nt[J,I] = m[I,J]\ns[I,I] = 5\ns[p,q] = 3\ns[q,p] = 7";
    let [over_b, over_a] = [("y[q,v]", 2.0), ("y[q,v]", 1.0)];
    for (argument, (name, is)) in [
        ("a[I] + m[I,J]", over_b),
        ("m[I,J] + a[I]", over_b),
        ("b[J] + m[I,J]", over_b),
        ("m[I,J] * a[*]", over_b),
        ("m[*,*] + b[*] * a[*]", over_b),
        ("m[I,J] + I * J", over_b),
        ("m[I,J] * m[I,J]", over_b),
        ("m[I,J] + t[u,I]", over_b),
        ("a[I] + t[J,I]", over_a),
        ("t[J,I] + b[J]", over_a),
        ("m'", over_a),
    ] {
        let equation = format!("y[I,J] = VECTOR SORT ORDER({argument}, 1)");
        check_with(head, &[(&equation, name, &[is])]);
    }
    check_with(
        head,
        &[
            // The rows are 5 3 and 7 5, and the columns 5 7 and 3 5.
            ("y[I,I] = VECTOR SORT ORDER(s[I,I], 1)", "y[p,q]", &[0.0]),
            ("y[I,I] = VECTOR SORT ORDER(s[I,I], 1)", "y[p,p]", &[1.0]),
            ("y[I,I] = VECTOR SORT ORDER(s[I,I], 1)", "y[q,p]", &[1.0]),
        ],
    );
    let says = "and only the order of writing says which it goes along";
    for argument in [
        "a[I] + b[J]",
        "b[J] + a[I]",
        "a[*] * b[*]",
        "b * a",
        "a[I] * J",
        "IF a[I] > 1 THEN b[J] ELSE 0",
        "m[I,J] + t[J,I]",
        "t[J,I] + m[I,J]",
    ] {
        for function in [
            "VECTOR SORT ORDER(#, 1)",
            "RANK(#, 1)",
            "ALLOCATE BY PRIORITY(#, #, 1, 1, 9)",
        ] {
            let equation = format!("y[I,J] = {}", function.replace('#', argument));
            refuse_with(head, &[(&equation, FindingKind::Dimensions, says)]);
        }
    }
    // In a sum the star is the sum's, and still another dimension than the equation's.
    for line in ["b[*] * a[I]", "a[I] * b[*]"] {
        let equation = format!("y[I] = SUM(RANK({line}, 1))");
        refuse_with(head, &[(&equation, FindingKind::Dimensions, says)]);
    }
    check_with(
        head,
        &[("y[I] = SUM(RANK(b[*] * SUM(a[*]), 1))", "y[p]", &[6.0])],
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
    let head = "dim D = a b c\ndim E = p q r\ndim F = c a b\ndim G = a b\ndim N = 5\ndim M = 3\ndim K = 2 of N\nx[D] = D * 10\nz[E] = E\nnum[N] = N * 10";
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
            ("y[D] = num[D]", Dimensions, "has no element for 'a'"),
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
            ("y[K] = num[K] + SUM(num[*:K])", "y[2]", &[50.0]),
            ("y = SUM(num[*:M])", "y", &[60.0]),
            // What the text says to read by place is.
            ("y[E] = x[E + 0]", "y[q]", &[20.0]),
            ("y[E] = num[2:4]", "y[r]", &[40.0]),
            ("y[E] = num[2:3]", "y[r]", &[NAN]),
            ("y[E] = num[1:5]", "y[r]", &[30.0]),
            // Of a range of its own dimension, an equation reads the element of
            // its own that the range has.
            ("y[N] = num[2:4]", "y[1]", &[NAN]),
            ("y[N] = num[2:4]", "y[3]", &[30.0]),
        ],
    );
}

/// A range beside a dimension that has just its elements is read by their names, and
/// beside one that has others and none of the same names by the order. One that has
/// some of the names at other places can mean either, and is refused.
#[test]
fn a_range_has_one_reading_or_is_refused() {
    let head = "dim D = a b c\ndim P = a b of D\ndim T = b c of D\ndim U = b c\ndim R = b a\n\
        dim Q = q r\ndim E = e1 e2 e3\nmap E -> D: e1=a e2=b e3=c\n\
        x[D.a] = 29\nx[D.b] = 11\nx[D.c] = 20\nw[E.e1] = 30\nw[E.e2] = 10\nw[E.e3] = 20\n";
    for (equation, first, second) in [
        ("y[P] = x[a:b]", ("y[a]", 29.0), ("y[b]", 11.0)),
        ("y[R] = x[a:b]", ("y[a]", 29.0), ("y[b]", 11.0)),
        ("y[T] = x[b:c]", ("y[b]", 11.0), ("y[c]", 20.0)),
        ("y[T] = w[e2:e3]", ("y[b]", 10.0), ("y[c]", 20.0)),
        ("y[Q] = x[a:b]", ("y[q]", 29.0), ("y[r]", 11.0)),
        ("y[D] = x[b:c]", ("y[a]", NAN), ("y[b]", 11.0)),
        ("y[R] = RANK(w[e1:e2], 1)", ("y[a]", 2.0), ("y[b]", 1.0)),
    ] {
        let text = format!("{head}{equation}");
        check(&[(&text, first.0, &[first.1]), (&text, second.0, &[second.1])]);
    }
    for equation in [
        "y[T] = x[a:b]",
        "y[U] = x[a:b]",
        "y[T] = w[e1:e2]",
        "y[T] = RANK(w[e1:e2], 1)",
        "y[T] = VECTOR ELM MAP(w[e1], x[a:b])",
    ] {
        let of = if equation.contains("[U]") { 'u' } else { 't' };
        let says = format!("has other elements by the names of '{of}' than by their order");
        refuse(&[(&format!("{head}{equation}"), FindingKind::Dimensions, &says)]);
    }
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
