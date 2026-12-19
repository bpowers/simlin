// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Variables whose elements wait for each other, and equations for elements
//! that are worked out together.

use super::*;
use FindingKind::Circle;

#[test]
fn each_element_waits_for_the_one_before() {
    check(&[
        (
            "dim D = a b c\ny[D] = IF D = 1 THEN 1 ELSE y[D-1] * 2",
            "y[c]",
            &[4.0],
        ),
        (
            "dim D = a b c\ny[D] = IF D = 3 THEN 1 ELSE y[D+1] * 2",
            "y[a]",
            &[4.0],
        ),
        (
            "dim D = a b c\ndim E = p q\ny[E,D] = IF D = 1 THEN E ELSE y[E,D-1] * 10 + TIME",
            "y[q,c]",
            &[200.0, 211.0, 222.0],
        ),
        // Along both.
        (
            "dim D = a b c\ny[D,D] = 1\ny[c,c] = y[b,c] + y[c,b]",
            "y[c,c]",
            &[2.0],
        ),
        (
            "dim M = 3\ndim N = 3\ny[M,N] = IF M = 1 OR N = 1 THEN 1 ELSE y[M-1,N] + y[M,N-1]",
            "y[3,3]",
            &[6.0],
        ),
        // Two variables by turns, one of them of single elements.
        (
            "dim D = a b c\ne[a] = 1\ne[b] = f[a] * 2\ne[c] = f[b] * 2\nf[D] = e[D] + 1",
            "e[c]",
            &[10.0],
        ),
        // By a sum over the row before.
        (
            "dim D = a b c\ndim E = p q r\ny[E,D] = IF E = 1 THEN D ELSE SUM(y[E-1,*]) + D",
            "y[r,a]",
            &[6.0 * 3.0 + 6.0 + 1.0],
        ),
        // As the run starts, what holds then is what waits.
        (
            "dim D = a b c\nq[D] = TIME\ninit q = IF D = 1 THEN 1 ELSE q[D-1] * 2\nstock s[D] = q",
            "s[c]",
            &[4.0],
        ),
        (
            "dim D = a b c\nstock s[D] = IF D = 1 THEN 1 ELSE s[D-1] * 2",
            "s[c]",
            &[4.0],
        ),
        // Through a table, and where the first is told by what it is not.
        (
            "dim D = a b c\ntable t = (0,1) (9,10)\ny[D] = IF NOT (D > 1) THEN 1 ELSE t(y[D-1]) * 2",
            "y[c]",
            &[10.0],
        ),
        // Through a sum that goes past the end, which it says it does not take.
        (
            "dim D = a b c\ndim E = p q\ny[E,D] = IF E = 1 THEN D ELSE z[E]\nz[E] = SUM(IF D = 3 THEN 0 ELSE y[E - 1,D + 1])",
            "z[q]",
            &[5.0],
        ),
        (
            "dim D = a b c\ndim M = v w\nmap M -> D: v=c\ny[M] = IF M = 1 THEN D ELSE y[M-1] + D",
            "y[v]",
            &[3.0],
        ),
        (
            "dim D = a b c\ndim M = v w\nmap M -> D: v=c\ny[M] = IF M = 1 THEN D ELSE y[M-1] + D",
            "y[w]",
            &[NAN],
        ),
        // By an index that is worked out as the model runs, which can be any.
        (
            "dim D = a b c\ny[a] = 5\ny[b] = 6\ny[c] = 7\nz = y[TIME + 1]",
            "z",
            &[5.0, 6.0, 7.0],
        ),
    ]);
    refuse(&[
        (
            "dim D = a b c\ny[D] = y[D-1] + y[D+1]",
            Circle,
            "'y' depends on itself at one time: y \u{2192} y",
        ),
        (
            "dim D = a b c\ny[a] = 1\ny[b] = y[TIME + 1]",
            Circle,
            "'y' depends on itself at one time: y \u{2192} y",
        ),
        (
            "dim D = a b c\ny[D] = 1 + SUM(y[*])",
            Circle,
            "'y' depends on itself at one time: y \u{2192} y",
        ),
        (
            "dim D = a b c\nq[D] = TIME\ninit q = q[D-1] + q[D+1]\nstock s[D] = q",
            Circle,
            "at one time: q \u{2192} q",
        ),
    ]);
}

/// Equations for single elements in one form are worked out together, and one
/// that waits for another is not.
#[test]
fn a_chain_whose_first_element_is_like_the_rest() {
    check_with(
        "dim E = p q r\ng = 2\nk = 100",
        &[
            (
                "price[p] = k * g\nprice[q] = price[p] * g\nprice[r] = price[q] * g",
                "price[p]",
                &[200.0],
            ),
            (
                "price[p] = k * g\nprice[q] = price[p] * g\nprice[r] = price[q] * g",
                "price[q]",
                &[400.0],
            ),
            (
                "price[p] = k * g\nprice[q] = price[p] * g\nprice[r] = price[q] * g",
                "price[r]",
                &[800.0],
            ),
            (
                "price[p] = k + TIME\nprice[q] = price[p] + TIME\nprice[r] = price[q] + TIME",
                "price[q]",
                &[100.0, 102.0, 104.0],
            ),
            (
                "price[p] = k + TIME\nprice[q] = price[p] + TIME\nprice[r] = price[q] + TIME",
                "price[r]",
                &[100.0, 103.0, 106.0],
            ),
            (
                "price[p] = k * g\nprice[q] = k * g\nprice[r] = price[q] * g",
                "price[r]",
                &[400.0],
            ),
            // By another name for the element that is waited for.
            (
                "price[p] = k + TIME\nfirst = price[p]\nprice[q] = first + TIME\nprice[r] = first + TIME",
                "price[r]",
                &[100.0, 102.0, 104.0],
            ),
        ],
    );
}

#[test]
fn equations_in_one_form() {
    let head = "run 3 to 4 by 0.5\ndim D = a b c\nk[a] = 1\nk[b] = 2\nk[c] = 5\ntable t = (0,0) (9,18)\ntable u = (0,1) (9,10)";
    let each = |line: &str, want: [f64; 3]| {
        let lines: Vec<String> = ["a", "b", "c"]
            .iter()
            .enumerate()
            .map(|(i, e)| line.replace('#', e).replace('@', &(i + 1).to_string()))
            .collect();
        for (e, want) in ["a", "b", "c"].iter().zip(want) {
            check_with(head, &[(&lines.join("\n"), &format!("x[{e}]"), &[want])]);
        }
    };
    each("x[#] = @ + ABS(TIME) * 0 + k[#]", [2.0, 4.0, 8.0]);
    each("x[#] = ABS(k[#] - @ * TIME / TIME)", [0.0, 0.0, 2.0]);
    each(
        "x[#] = IF k[#] > 1 + TIME * 0 THEN k[#] ELSE 0 - @",
        [-1.0, 2.0, 5.0],
    );
    each(
        "x[#] = IF k[#] - 1 + TIME * 0 THEN k[#] ELSE 0 - @",
        [-1.0, 2.0, 5.0],
    );
    each(
        "x[#] = IF TIME > 9 THEN EXP(k[#]) ELSE k[#] * @ + INT(TIME) * 0",
        [1.0, 4.0, 15.0],
    );
    each("x[#] = LOOKUP(t, k[#] + TIME * 0)", [2.0, 4.0, 10.0]);
    each(
        "x[#] = MAX(k[#], @) + PULSE(1, 90) + TIME * 0",
        [1.0, 2.0, 5.0],
    );
    each(
        "x[#] = IF NOT (k[#] > 1 + TIME * 0) THEN k[#] ELSE 0 - @",
        [1.0, -2.0, -3.0],
    );
    each(
        "x[#] = IF k[#] THEN k[#] + TIME * 0 ELSE @",
        [1.0, 2.0, 5.0],
    );
    // One of them reads another table, and one is in no order.
    check_with(
        head,
        &[
            (
                "x[a] = t(TIME * 0 + 1)\nx[b] = u(TIME * 0 + 2)\nx[c] = t(TIME * 0 + 3)",
                "x[b]",
                &[3.0],
            ),
            (
                "x[c] = TIME * 0 + 3\nx[a] = TIME * 0 + 1\nx[b] = TIME * 0 + 2",
                "x[a]",
                &[1.0],
            ),
        ],
    );
    // What is one value for all of them is worked out once.
    let text = "run 3 to 4 by 0.5\ndim D = a b\nx[a] = 1 + ABS(TIME) + TIME*DT\nx[b] = 2 + ABS(TIME) + TIME*DT\nstock s[D] = x";
    check(&[(text, "s[b]", &[6.5])]);
}

/// Equations of elements that wait for the same thing each wait for it.
#[test]
fn elements_that_wait_for_the_same_thing() {
    let head = "dim D = a b c\ndim E = p q r";
    check_with(
        head,
        &[
            (
                "y[E] = IF E = 1 THEN 5 ELSE z[E]\nz[E] = k\nk = y[p] + 1",
                "y[q]",
                &[6.0],
            ),
            (
                "y[E] = IF E = 1 THEN 5 ELSE z[E]\nz[E] = k\nk = y[p] + 1",
                "y[r]",
                &[6.0],
            ),
            (
                "y[E,D] = IF E = 1 THEN 10 - D ELSE z[E,D] + y[p,D]\nz[E,D] = VECTOR SORT ORDER(y[p,*], 1)",
                "y[q,a]",
                &[11.0],
            ),
            (
                "y[E,D] = IF E = 1 THEN 10 - D ELSE z[E,D] + y[p,D]\nz[E,D] = VECTOR SORT ORDER(y[p,*], 1)",
                "y[r,b]",
                &[9.0],
            ),
        ],
    );
    refuse_with(
        head,
        &[(
            "y[E] = IF E = 1 THEN 5 ELSE z[E]\nz[E] = k\nk = y[q] + 1",
            Circle,
            "at one time: k \u{2192} y \u{2192} z \u{2192} k",
        )],
    );
}

/// An array function in a loop gives its whole array at once, and waits for all
/// it reads. A map by offsets gives each element by its own offset, which can
/// lead to any element of its source.
#[test]
fn array_functions_among_elements_that_wait_for_each_other() {
    let head = "dim D = a b c\ndim E = p q r\nx[D] = D * 10\npr[D] = D\nxx[E,D] = E * 100 + D * 10";
    refuse_with(
        head,
        &[
            (
                "y[D] = IF D = 1 THEN 1 ELSE VECTOR ELM MAP(y[D - 1], 0) + 1",
                Circle,
                "at one time: y \u{2192} y",
            ),
            (
                "y[D] = IF D = 1 THEN 1 ELSE z[D] + 1\nz[D] = VECTOR ELM MAP(y[D - 1], D * 0)",
                Circle,
                "at one time: y \u{2192} z \u{2192} y",
            ),
            (
                "y[D] = IF D = 1 THEN 5 ELSE z[D - 1] + 1\nz[D] = RANK(y[*], 1)",
                Circle,
                "at one time: y \u{2192} z \u{2192} y",
            ),
            (
                "y[D] = IF D = 1 THEN 5 ELSE VECTOR SORT ORDER(y[*], 1)",
                Circle,
                "at one time: y \u{2192} y",
            ),
            (
                "y[D] = IF D = 1 THEN 5 ELSE z[D - 1] + 1\nz[D] = ALLOCATE BY PRIORITY(y[D], pr[D], 0, 1, 4)",
                Circle,
                "at one time: y \u{2192} z \u{2192} y",
            ),
        ],
    );
    // Along another dimension there is an order.
    let sorted = "y[E,D] = IF E = 1 THEN 10 - D ELSE z[E,D] + y[E - 1,D]\nz[E,D] = VECTOR SORT ORDER(y[E - 1,*], 1)";
    let mapped = "y[D] = IF D = 1 THEN 1 ELSE z[D]\nz[D] = VECTOR ELM MAP(x[a], y[D - 1])";
    // Counted from the source's own element, whether or not it is in a loop.
    let looped = "y[D] = IF D = 1 THEN 1 ELSE z[D - 1]\nw[D] = y[D] * 0 + 1\nz[D] = VECTOR ELM MAP(x[D], w[D])";
    let plain = "o[D] = 1\nz[D] = VECTOR ELM MAP(x[D], o[D])";
    let moved = "y[E,D] = IF E = 1 THEN 1 ELSE z[E,D]\nz[E,D] = VECTOR ELM MAP(xx[E - 1,D], y[E - 1,D] * 0)";
    check_with(
        head,
        &[
            (sorted, "y[q,a]", &[11.0]),
            (sorted, "y[r,a]", &[13.0]),
            (sorted, "y[r,b]", &[10.0]),
            (mapped, "y[b]", &[20.0]),
            (mapped, "y[c]", &[NAN]),
            (plain, "z[b]", &[30.0]),
            (plain, "z[c]", &[NAN]),
            (looped, "z[b]", &[30.0]),
            (looped, "z[c]", &[NAN]),
            (moved, "z[p,a]", &[NAN]),
            (moved, "y[q,a]", &[110.0]),
            (moved, "y[r,b]", &[220.0]),
        ],
    );
}

/// Where only some of a stock's dimensions wait for each other, the equations
/// that are left are of parts of it.
#[test]
fn parts_of_an_array() {
    let head = "dim D = a b c\ndim E = p q";
    check_with(
        head,
        &[
            // A map counts along the elements as they were declared, however
            // those are kept that wait for each other along the second.
            (
                "x[E,D] = IF D = 1 THEN E * 10 ELSE x[E,D-1] + 1\ny = VECTOR ELM MAP(x[p,a], 1)",
                "y",
                &[11.0],
            ),
            // The dimension that is not the last is the one taken apart, and
            // the other way about.
            (
                "y[D,E] = IF D = 1 THEN E ELSE y[D-1,E] * 10",
                "y[c,q]",
                &[200.0],
            ),
            (
                "y[E,D] = IF D = 1 THEN E ELSE y[E,D-1] * 10",
                "y[q,c]",
                &[200.0],
            ),
            (
                "y[E,D] = IF D = 1 THEN E ELSE y[E,D-1] * 10\nz = SUM(y[q,*]) + y[p,b]\nw[D] = y[p,D]",
                "z",
                &[232.0],
            ),
            (
                "y[E,D] = IF D = 1 THEN E ELSE y[E,D-1] * 10\nz = SUM(y[q,*]) + y[p,b]\nw[D] = y[p,D]",
                "w[c]",
                &[100.0],
            ),
            (
                "y[E,D] = IF D = 1 THEN E ELSE y[E,D-1] * 10\nstock s[E,D] = y",
                "s[q,b]",
                &[20.0],
            ),
            // An equation for each element, along the dimension that is not the
            // first.
            (
                "y[p,a] = 1\ny[q,a] = 2\ny[p,b] = y[p,a] * 10\ny[q,b] = y[q,a] * 10 + TIME\ny[p,c] = y[p,b] + 1\ny[q,c] = y[q,b] + 1\nz[E] = y[E,c]",
                "z[q]",
                &[21.0, 22.0, 23.0],
            ),
            // What starts from its elements in another order.
            (
                "stock s[E,D] = IF D = 1 THEN E ELSE s[E,D-1] * 10 + f\nf[E,D] = E + D",
                "s[q,b]",
                &[20.0, 24.0, 28.0],
            ),
            (
                "y[E,D] = PREVIOUS(y[E,D] + 1, IF D = 1 THEN 0 ELSE D)",
                "y[q,c]",
                &[3.0, 4.0, 5.0],
            ),
        ],
    );
}

/// What a sort, a rank or an allocation makes has its rows along its last
/// dimension, whichever the elements that wait for each other are along.
#[test]
fn a_row_stays_a_row_where_its_elements_wait() {
    let head = "dim D = a b c\ndim E = p q\nx[E,D] = 10 - D * E\nw[D] = IF D > 1 THEN w[D - 1] + s ELSE 1\ns = SUM(r[*,a]) * 0 + 1";
    for (function, want) in [
        ("RANK(x[E,D] + w[a], 1)", [3.0, 2.0, 1.0]),
        ("VECTOR SORT ORDER(x[E,D] + w[a], 1)", [2.0, 1.0, 0.0]),
        (
            "ROUND(ALLOCATE BY PRIORITY(x[E,D] + w[a], D, 0, 1, 1))",
            [0.0, 0.0, 1.0],
        ),
    ] {
        let text = format!("r[E,D] = {function}");
        for (e, d) in [("p", 0), ("p", 1), ("p", 2), ("q", 0), ("q", 1), ("q", 2)] {
            let name = format!("r[{e},{}]", ["a", "b", "c"][d]);
            check_with(head, &[(&text, &name, &[want[d]])]);
        }
    }
}

/// Whether a value is needed as the run starts is asked of a variable and not of
/// each of its elements. So a circle at the start among elements that nothing
/// needs then is refused where another element of the same variable is needed,
/// though the model could run. The bytecode compiler refuses it too, and also
/// where no element is needed. It has been seen in random models alone.
#[test]
fn a_circle_at_the_start_that_nothing_needs() {
    let head = "dim D = a b\nx[D] = 1\ninit x = IF D = 1 THEN 2 ELSE z[D]\nz[D] = x[D]";
    refuse_with(
        head,
        &[(
            "stock s = x[a]",
            FindingKind::Circle,
            "the initial value of 'x' depends on itself at one time: x \u{2192} z \u{2192} x",
        )],
    );
    check_with(head, &[("stock s = 1", "z[b]", &[1.0])]);
}
