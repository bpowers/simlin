// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Functions of arrays in an equation that is over another dimension than the array,
//! one that goes with it: mapped, a part, of the same elements, or numbered alike.
//!
//! What an argument is, is told by a variable that holds it, over what the equation is
//! over: an ordinary equation, with no such function in it. The arguments are random,
//! with stars, ranges, parts and names, alone and two together. `VECTOR SELECT` is told
//! by the sum that it is.

use super::written_out::Random;
use super::*;

/// Dimensions that go with each other in every way there is, and an array over each.
const HEAD: &str = "dim D = a b c\ndim P = b c of D\ndim E = p q\ndim F = c a b\nmap F -> D: c=b a=c b=a\n\
    dim Big = i1 i2 i3 i4\ndim Few = i1 i2 i3 of Big\nmap Few -> D:\n\
    dim Turned = i1 i3 i2\nmap Turned -> D: i1=b i3=a i2=c\ndim Same = b c a\n\
    dim Num = 3\ndim Oth = 3\ndim Sub = 2 of Num\ndim Col = 4";

/// Each array with its dimension, that one's elements, and the parts it has.
type Array = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);
const ARRAYS: [Array; 10] = [
    ("x", "D", &["a", "b", "c"], &["P"]),
    ("w", "F", &["c", "a", "b"], &["P", "D"]),
    ("z", "P", &["b", "c"], &[]),
    ("u", "Few", &["i1", "i2", "i3"], &["Turned"]),
    ("v", "Big", &["i1", "i2", "i3", "i4"], &["Few", "Turned"]),
    ("g", "Turned", &["i1", "i3", "i2"], &["Few"]),
    ("o", "Same", &["b", "c", "a"], &["D", "P"]),
    ("n", "Num", &["1", "2", "3"], &["Sub"]),
    ("r", "Oth", &["1", "2", "3"], &["Sub"]),
    ("h", "Sub", &["1", "2"], &[]),
];
/// Arrays over two dimensions, and those.
const TWICE: [(&str, &str, &str); 4] = [
    ("de", "D", "E"),
    ("ed", "E", "D"),
    ("ef", "E", "F"),
    ("fe", "F", "E"),
];

/// The dimensions and the arrays, with for each array what weighs its elements, and a
/// profile in four columns.
fn head() -> String {
    let mut out = HEAD.to_string();
    for (k, (v, d, ..)) in ARRAYS.iter().enumerate() {
        out += &format!(
            "\n{v}[{d}] = 20 + 9 * SIN({d} * {})\nwt{v}[{d}] = 10 + 3 * SIN({d} * {})\n\
             pr{v}[{d},Col] = IF Col = 1 THEN 3 ELSE IF Col = 2 THEN {v}[{d}] / 5 ELSE 2",
            k + 2,
            k + 7
        );
    }
    for (k, (v, a, b)) in TWICE.iter().enumerate() {
        out += &format!("\n{v}[{a},{b}] = 20 + 9 * SIN({a} * {} + {b} * 3)", k + 13);
    }
    out + "\n"
}

/// A subscript for a dimension: all of it, a part, a range, or a name.
fn subscript(r: &mut Random, (_, d, elements, parts): &Array, over: &str) -> String {
    match r.below(16) {
        0..=6 => "*".into(),
        7..=8 => d.to_string(),
        9..=10 if !parts.is_empty() => format!("*:{}", r.pick(parts)),
        11..=12 => format!("1:{}", elements.len()),
        13 => "1:2".into(),
        _ => over.to_string(),
    }
}

/// An array, most of the time one that goes with a dimension.
fn array(r: &mut Random, over: &str) -> Array {
    let (named, numbered) = ARRAYS.split_at(7);
    let is_numbered = numbered.iter().any(|a| a.1 == over);
    match r.below(6) {
        0 => r.pick(&ARRAYS),
        _ if is_numbered => r.pick(numbered),
        _ => r.pick(named),
    }
}

fn read(r: &mut Random, over: &str) -> String {
    let array = array(r, over);
    if r.one_in(9) {
        return array.0.into();
    }
    format!("{}[{}]", array.0, subscript(r, &array, over))
}

fn argument(r: &mut Random, over: &str) -> String {
    let one = read(r, over);
    match r.below(4) {
        0 => one,
        1 => format!("{one} * {over}"),
        _ => format!("({one} + 2 * {})", read(r, over)),
    }
}

type Out = Result<Vec<f64>, String>;

fn run(text: &str, names: &[String]) -> Out {
    let (compiled, specs) = compile(text, Limits::default()).map_err(|found| {
        let wrong = found.into_iter().find(|f| !f.kind.is_warning());
        wrong.expect("something is wrong with it").message
    })?;
    let mut run = Run::new(compiled, specs).unwrap();
    run.to_end().unwrap();
    Ok(names.iter().map(|n| series(&run, n)[0]).collect())
}

/// Holds an equation to one that says the same with more variables, and tells whether
/// both run. What is refused is refused in one of these ways, and a dimension that is
/// named and that the equation is not over is one that a function goes through.
fn is_same(head: &str, equation: &str, spelled: &str, names: &[String]) -> bool {
    const REFUSED: [&str; 5] = [
        "give each as many",
        "only the order of writing says which it goes along",
        "where one value belongs",
        "a priority for each request",
        "the priorities are over more than the requests",
    ];
    let (own, by) = (
        run(&format!("{head}{equation}"), names),
        run(&format!("{head}{spelled}"), names),
    );
    match (&own, &by) {
        (Ok(a), Ok(b)) => {
            let near = |(a, b): (&f64, &f64)| (a - b).abs() < 1e-9 || a.is_nan() && b.is_nan();
            assert!(
                a.iter().zip(b).all(near),
                "{equation} is {a:?}, and {b:?} by\n{spelled}"
            );
        }
        (Err(why), Ok(_)) => assert!(
            REFUSED.iter().any(|r| why.contains(r)),
            "{equation} is refused: {why}\n{spelled}"
        ),
        (Ok(_), Err(why)) => assert!(why.contains("is not over"), "{equation} runs: {why}"),
        _ => {}
    }
    own.is_ok() && by.is_ok()
}

const LINES: [&str; 3] = [
    "VECTOR SORT ORDER(#, 1)",
    "RANK(#, 1)",
    "VECTOR ELM MAP(x[a], # / 20)",
];

/// One value for each element of an equation over one dimension.
fn in_an_equation(r: &mut Random, head: &str) -> bool {
    let (_, over, elements, _) = r.pick(&ARRAYS);
    let names: Vec<String> = elements.iter().map(|e| format!("y[{e}]")).collect();
    let one = argument(r, over);
    let (function, spelled) = match r.below(5) {
        0 => {
            let other = argument(r, over);
            let of = |a: &str, b: &str| format!("ALLOCATE BY PRIORITY({a}, {b}, 9, 1, 35)");
            let spelled = format!("held[{over}] = {one}\nby[{over}] = {other}\n");
            (
                of(&one, &other),
                spelled + &format!("y[{over}] = {}", of("held", "by")),
            )
        }
        1 => {
            let array = array(r, over);
            let at = subscript(r, &array, over);
            let of = |a: &str, b: &str| format!("ALLOCATE AVAILABLE({a}, {b}, 35)");
            let spelled = format!(
                "held[{over}] = {one}\nby[{over},Col] = pr{}[{at},Col]\n",
                array.0
            );
            (
                of(&one, &format!("pr{}[{at},1]", array.0)),
                spelled + &format!("y[{over}] = {}", of("held", &format!("by[{over},1]"))),
            )
        }
        _ => {
            let f = r.pick(&LINES);
            let spelled = format!(
                "held[{over}] = {one}\ny[{over}] = {}",
                f.replace('#', "held")
            );
            (f.replace('#', &one), spelled)
        }
    };
    is_same(head, &format!("y[{over}] = {function}"), &spelled, &names)
}

/// The line is along the last dimension of the array that has all the others', by
/// whichever name it has it, and there is one for each element of its first.
fn over_two_dimensions(r: &mut Random, head: &str) -> bool {
    let (_, over, elements, _) = r.pick(&ARRAYS[..7]);
    let (array, first, last) = r.pick(&TWICE);
    let is_turned = r.one_in(2);
    let mut at = |d: &str| match r.below(4) {
        0 | 1 => "*".to_string(),
        2 if d != "E" => over.to_string(),
        _ => d.to_string(),
    };
    let wide = format!("{array}[{},{}]", at(first), at(last));
    let beside = read(r, over);
    let one = match r.below(4) {
        0 => wide,
        1 => format!("{wide} * {beside}"),
        2 => format!("({beside} + {wide})"),
        _ => format!("{wide} * E"),
    };
    let line = if last == "E" { "E" } else { over };
    let held = if last == "E" {
        [over, "E"]
    } else {
        ["E", over]
    }
    .join(",");
    let equation = if is_turned { ["E", over] } else { [over, "E"] }.join(",");
    let name = |a: &str, e: &str| match is_turned {
        true => format!("y[{e},{a}]"),
        false => format!("y[{a},{e}]"),
    };
    let names: Vec<String> = elements
        .iter()
        .flat_map(|a| ["p", "q"].map(|e| name(a, e)))
        .collect();
    let function = r.pick(&[
        LINES[0],
        LINES[1],
        "ALLOCATE BY PRIORITY(#, SIN(?), 1, 1, 35)",
    ]);
    let function = function.replace('?', line);
    let of = |x: &str| format!("y[{equation}] = {}", function.replace('#', x));
    let spelled = format!("held[{held}] = {one}\n{}", of(&format!("held[{held}]")));
    is_same(head, &of(&one), &spelled, &names)
}

/// In a reduction a star is the reduction's, be the equation over what goes with it or
/// not, and a name is where the equation is.
fn in_a_sum(r: &mut Random, head: &str) -> bool {
    let (own, over, elements, _) = r.pick(&ARRAYS);
    let names: Vec<String> = elements.iter().map(|e| format!("y[{e}]")).collect();
    let (star, d, ..) = r.pick(&ARRAYS);
    let f = r.pick(&LINES);
    let of = |x: &str| f.replace('#', x);
    if r.one_in(3) {
        let (by, ..) = array(r, d);
        let sum = |x: &str, by: &str| {
            format!(
                "y[{over}] = SUM(ALLOCATE BY PRIORITY({x}[*], {by}[*], 9, 1, 35) * wt{star}[*])"
            )
        };
        let spelled = format!("held[{d}] = {by}[*]\n{}", sum(star, "held"));
        return is_same(head, &sum(star, by), &spelled, &names);
    }
    if star == own {
        let equation = format!(
            "y[{over}] = SUM({} * wt{star}[*])",
            of(&format!("{star}[*]"))
        );
        let spelled = format!(
            "held[{d}] = {}\ny[{over}] = SUM(held[*] * wt{star}[*])",
            of(star)
        );
        return is_same(head, &equation, &spelled, &names);
    }
    // Of an array over two, the star is one and the name the other.
    let (wide, a, b) = r.pick(&TWICE);
    let is_last = r.one_in(2);
    let (named, d) = if is_last { (b, a) } else { (a, b) };
    let over = if named == "F" && r.one_in(2) {
        "D"
    } else {
        named
    };
    let elements: &[&str] = if over == "E" {
        &["p", "q"]
    } else {
        &["a", "b", "c"]
    };
    let names: Vec<String> = elements.iter().map(|e| format!("y[{e}]")).collect();
    let (at, dims, read) = if is_last {
        ([d, named], [d, over], ["*", over])
    } else {
        ([named, d], [over, d], [over, "*"])
    };
    let [at, dims, read] = [at, dims, read].map(|two| two.join(","));
    let one = match r.below(3) {
        0 => format!("{wide}[#]"),
        1 => format!("{wide}[#] * {over}"),
        _ => format!("{over} * {wide}[#]"),
    };
    let star = if is_last { ["*", named] } else { [named, "*"] }.join(",");
    let spelled = format!(
        "held[{dims}] = {}\nof[{dims}] = {} * {wide}[{at}]\ny[{over}] = SUM(of[{read}])",
        one.replace('#', &at),
        of(&format!("held[{dims}]")),
    );
    let equation = format!(
        "y[{over}] = SUM({} * {wide}[{star}])",
        of(&one.replace('#', &star))
    );
    is_same(head, &equation, &spelled, &names)
}

/// What is selected and what by are read as in the sum of what is selected.
fn select(r: &mut Random, head: &str) -> bool {
    let (_, over, elements, _) = r.pick(&ARRAYS);
    let names: Vec<String> = elements.iter().map(|e| format!("y[{e}]")).collect();
    let (by, x) = (format!("({} > 18)", read(r, over)), argument(r, over));
    let equation = format!("y[{over}] = VECTOR SELECT({by}, {x}, 0, 0, 0)");
    let sum = format!("y[{over}] = SUM(IF {by} THEN {x} ELSE 0)");
    is_same(head, &equation, &sum, &names)
}

/// Checks some of each, of which `least` in a hundred have to run.
#[track_caller]
fn check_some(some: usize, least: usize) {
    let head = head();
    for one in [in_an_equation, over_two_dimensions, in_a_sum, select] {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let ran = (0..some).filter(|_| one(&mut random, &head)).count();
        assert!(ran * 100 >= some * least, "{ran} of {some} run");
    }
}

#[test]
fn an_argument_goes_with_the_equation_by_any_dimension() {
    check_some(60, 25);
}

#[test]
#[ignore = "twenty thousand models; run under the gates profile"]
fn every_argument_goes_with_the_equation_by_any_dimension() {
    check_some(5_000, 25);
}

/// One request beside a priority for each element is no share of anything: each would
/// get all that it asks for, as if it were alone.
#[test]
fn one_request_beside_many_priorities_is_refused() {
    let head = head();
    let by_priority = ["w[*]", "w[F]", "w[D]", "x[D]", "x"]
        .map(|by| format!("y[D] = ALLOCATE BY PRIORITY(20, {by}, 9, 1, 35)"));
    let by_profile =
        ["prw[*,1]", "prx[D,1]"].map(|by| format!("y[D] = ALLOCATE AVAILABLE(x[a], {by}, 35)"));
    for equation in by_priority.iter().chain(&by_profile) {
        refuse(&[(
            &format!("{head}{equation}"),
            FindingKind::Dimensions,
            "the priorities are over more than the requests",
        )]);
    }
    // It has a line of its own beside one priority.
    let alone = format!("{head}y[D] = ALLOCATE BY PRIORITY(20 * D, x[a], 9, 1, 35)");
    refuse(&[(
        &alone,
        FindingKind::Dimensions,
        "a priority for each request",
    )]);
    let alone = format!("{head}y = ALLOCATE BY PRIORITY(20, x[a], 9, 1, 35)");
    check(&[(&alone, "y", &[20.0])]);
}

/// Where the equation is over a part of what a star goes through, the line could be
/// all of it or what the equation has of it, whatever the two are called.
#[test]
fn a_line_is_as_long_as_the_equation() {
    let head = "dim D = a b c\ndim P = a b of D\ndim E = e1 e2 e3\nmap E -> D: e1=a e2=b e3=c\n\
        x[D] = 10 * D\nw[E.e1] = 30\nw[E.e2] = 10\nw[E.e3] = 20\n";
    for function in [
        "RANK(#, 1)",
        "VECTOR SORT ORDER(#, 1)",
        "ALLOCATE BY PRIORITY(#, x[P], 9, 1, 35)",
        "ALLOCATE BY PRIORITY(x[P], #, 9, 1, 35)",
        "RANK(x[P] * #, 1)",
    ] {
        let of = |line: &str| format!("{head}y[P] = {}", function.replace('#', line));
        let says = "is an array over 'e' where one value belongs";
        for line in ["w[*]", "w", "w[E]"] {
            refuse(&[(&of(line), FindingKind::Dimensions, says)]);
        }
        refuse(&[(&of("x[*]"), FindingKind::Dimensions, "")]);
    }
    let whole = format!("{head}of[E] = RANK(w[E], 1)\ny[P] = of[*]");
    check(&[(&whole, "y[a]", &[3.0]), (&whole, "y[b]", &[1.0])]);
}

/// A line of an array that maps is in the order of the equation's elements.
#[test]
fn a_line_is_in_the_order_of_the_equation() {
    let head = "dim D = a b c\ndim G = g1 g2 g3\nmap G -> D: g1=c g2=a g3=b\n\
        x[G.g1] = 100\nx[G.g2] = 201\nx[G.g3] = 50\n";
    for line in ["x[G]", "x[*]", "x"] {
        let sorted = format!("{head}y[D] = VECTOR SORT ORDER({line}, 1)");
        let ranked = format!("{head}y[D] = RANK({line}, 1)");
        for (name, order, rank) in [("y[a]", 1.0, 3.0), ("y[b]", 2.0, 1.0), ("y[c]", 0.0, 2.0)] {
            check(&[(&sorted, name, &[order]), (&ranked, name, &[rank])]);
        }
    }
}

/// An array that goes into a person's own module, comes out of one, or is given to a
/// function of theirs is lined up with where it goes, as in an equation. One that has
/// more or fewer elements there is refused.
#[test]
fn an_array_goes_into_a_module_and_out_by_what_maps() {
    let head = "dim D = a b c\ndim P = b c of D\ndim F = c a b\ndim G = i j k\nmap G -> D: i=b j=c k=a\n\
        dim N = 3\ndim O = 3\nx[D] = D * 10\nw[G] = G * 100\nz[P] = P * 1000\ncount[N] = N";
    let into = |from: &str, over: &str, out: &str| {
        format!("module m = sub in<-{from}\nmodel sub\nin[{over}] = 0\nout[{over}] = {out}\n")
    };
    let function = "\nmodel f(in) = out\nin = 0\nout = in + 1";
    for (read, rest, names, want) in [
        (
            "y[D] = m.out",
            into("w", "D", "in * 2"),
            ["a", "b", "c"],
            [600.0, 200.0, 400.0],
        ),
        (
            "y[G] = m.out[*]",
            into("w", "D", "in * 2"),
            ["i", "j", "k"],
            [200.0, 400.0, 600.0],
        ),
        (
            "y[G] = m.out[*]",
            into("x", "G", "in + G"),
            ["i", "j", "k"],
            [21.0, 32.0, 13.0],
        ),
        (
            "y[F] = m.out[F]",
            into("x", "F", "in + 1"),
            ["a", "b", "c"],
            [11.0, 21.0, 31.0],
        ),
        (
            "y[O] = m.out[O]",
            into("count", "O", "in + 1"),
            ["1", "2", "3"],
            [2.0, 3.0, 4.0],
        ),
        (
            "y[G] = RANK(m.out[*], 1)",
            into("x", "D", "0 - in"),
            ["i", "j", "k"],
            [2.0, 1.0, 3.0],
        ),
        (
            "y[D] = f(w[*])",
            function.into(),
            ["a", "b", "c"],
            [301.0, 101.0, 201.0],
        ),
        (
            "y[G] = f(x)",
            function.into(),
            ["i", "j", "k"],
            [21.0, 31.0, 11.0],
        ),
    ] {
        let text = format!("{head}\n{read}\n{rest}");
        for (name, want) in names.iter().zip(want) {
            check(&[(&text, &format!("y[{name}]"), &[want])]);
        }
    }
    for (from, over, whose) in [("x", "P", "d"), ("z", "D", "p"), ("count", "D", "n")] {
        let text = format!("{head}\ny = SUM(m.out[*])\n{}", into(from, over, "in"));
        let says = format!(
            "in its connection from '{from}' to 'm\u{b7}in', '{from}' is an array over '{whose}' where one value belongs"
        );
        refuse(&[(&text, FindingKind::Dimensions, &says)]);
    }
}
