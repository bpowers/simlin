// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What is said of a project that is wrong: what kind of fault, whose, and
//! where in its text.

use super::*;
use crate::compiled::check;
use crate::finding::{Misread, Place};
use crate::lower::Models;
use crate::project::{At, Kind};
use FindingKind::{
    Arguments, Dimensions, Duplicate, NoElement, NoEquation, NoPoints, NoPort, OneValue, PastEnd,
    Subscript, Syntax, Table, Unfinished, UnknownDimension, UnknownFunction, UnknownModel,
    UnknownVariable, Unsupported,
};
use simlin_base::datamodel::DimensionElements;
use simlin_base::function::Function as F;

/// Each finding as `model.variable kind clause[initial] start..end`.
fn told(text: &str) -> Vec<String> {
    shown(&compile(text, Limits::default()).err().unwrap_or_default())
}

fn shown(found: &[Finding]) -> Vec<String> {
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
            vec!["main.x Unfinished 1 2..3"],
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
        // One that goes through another function too can be undone in the first.
        (
            "a = f(1)\nmodel f(p) = o\np = 0\no = g(o)\nmodel g(p) = o\np = 0\no = p",
            vec!["f.o Circle"],
        ),
        // Two variables that there is no variable of each are two faults, and one in
        // an equation for the elements that are not listed is one.
        (
            "module m = nosuch\nmodule n = nope",
            vec!["main.m UnknownModel", "main.n UnknownModel"],
        ),
        (
            "dim D = a b c\nx[a] = 1\nx[D] = nosuch",
            vec!["main.x UnknownVariable 1 0..6"],
        ),
    ] {
        assert_eq!(told(text), want, "{text}");
    }
}

/// What an input would be if nothing gave it a value stops no run, and is looked at in
/// each input that a module has and in each of its elements.
#[test]
fn an_input_that_is_given_is_looked_at_by_itself() {
    for (text, want) in [
        (
            "k = 1\nmodule m = sub p<-k q<-k\ny = m.o\nmodel sub\np = 1 + 1\nq = nosuch\no = p + q",
            "sub.q UnknownVariable 0 0..6: there is no variable named 'nosuch'",
        ),
        (
            "dim D = a b\nk[D] = 1\nmodule m = sub p<-k\ny = m.o\nmodel sub\np[a] = 1\n\
             p[b] = nosuch\no = p[b]",
            "sub.p UnknownVariable 1 0..6: there is no variable named 'nosuch'",
        ),
    ] {
        assert!(compile(text, Limits::default()).is_ok(), "{text}");
        assert_eq!(all(text), [want], "{text}");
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
            "ABS takes 1 argument, but 2 are given",
        ),
        (
            "x = SAFEDIV(1)",
            Arguments,
            "SAFEDIV takes 2 or 3 arguments, but 1 is given",
        ),
        (
            "x = MEAN()",
            Arguments,
            "MEAN takes 1 or more arguments, but 0 are given",
        ),
        (
            "a = b\nb = a",
            FindingKind::Circle,
            "'a' depends on itself at one time: a \u{2192} b \u{2192} a",
        ),
        // The smooth starts at what it smooths, and that at the smooth (GH #595).
        (
            "a = SMTH1(b, 1)\nb = a + 1",
            FindingKind::Circle,
            "'a' depends on itself at one time: a \u{2192} b \u{2192} a",
        ),
        // By way of a module, whose output comes from its input (GH #1095).
        (
            "a = 100 + b * 0.5\nb = m.out\nmodule m = twice in<-a\nmodel twice\nin = 0\nout = in * 2",
            FindingKind::Circle,
            "'a' depends on itself at one time: a \u{2192} b \u{2192} m\u{b7}out \u{2192} m\u{b7}in \u{2192} a",
        ),
        (
            "x = x",
            FindingKind::Circle,
            "'x' depends on itself at one time: x \u{2192} x",
        ),
        (
            "stock s = t + f\nt = s\nf = 1",
            FindingKind::Circle,
            "the initial value of 's' depends on itself at one time: s \u{2192} t \u{2192} s",
        ),
        ("x = 1 1", Syntax, "there is more here than one expression"),
        ("x = [1]", Syntax, "a value belongs here"),
        ("x = {nothing}", NoEquation, "the variable has no equation"),
        (
            "x = 1\nx2 = 2\nX2 = 3",
            Duplicate,
            "two variables have one name: 'x2' and 'X2'",
        ),
        // Of whatever kind the two are.
        (
            "table g = (0,1) (1,2)\ntable G = (0,5) (1,6)\nx = LOOKUP(g, 1)",
            Duplicate,
            "two variables have one name: 'g' and 'G'",
        ),
        (
            "module m = sub\nmodule M = sub\nx = m.y\nmodel sub\ny = 1",
            Duplicate,
            "two variables have one name: 'm' and 'M'",
        ),
        (
            "table t[Nosuch] = (0,1) (1,2)\nx = LOOKUP(t, 1)",
            UnknownDimension,
            "there is no dimension named 'Nosuch'",
        ),
        (
            "table t = (0,1) (1,2) of 0 +",
            Unfinished,
            "the equation ends unexpectedly",
        ),
        (
            "model sub\nmodel Sub",
            Duplicate,
            "two models have one name: 'sub' and 'Sub'",
        ),
        (
            "dim D = a b\ndim d = p q",
            Duplicate,
            "two dimensions have one name: 'D' and 'd'",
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
                Dimensions,
                "'x' has 1 dimension, but 2 subscripts are given",
            ),
            (
                "y = n[1]",
                Dimensions,
                "'n' has no dimensions, but 1 subscript is given",
            ),
            // In a sum that an equation over one of them has (#781).
            (
                "dim E = 2\nm[D,E] = 1\ny[D] = SUM(m[D,*]) + SUM(m[*])",
                Dimensions,
                "'m' has 2 dimensions, but 1 subscript is given",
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
            // Under a function that goes along an array that is easily meant (#1052).
            (
                "y = SUM(x[D])",
                Dimensions,
                "the equation is not over the dimension 'd': write '*' for all of its elements",
            ),
            (
                "dim E = p of D\ny[D] = SUM(x[E] * 2)",
                Dimensions,
                "the equation is not over the dimension 'e': write '*:e' for all of its elements",
            ),
            (
                "dim G = g\ny[D] = SUM(x[G])",
                Dimensions,
                "the equation is not over the dimension 'g'",
            ),
            (
                "y[p] = 1\ny[D] = 1\nz[D] = y[D,D]",
                Dimensions,
                "'y' has 1 dimension, but 2 subscripts are given",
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

/// What helps is said with a circle: a smooth or a delay that starts where its input does
/// is to be given a start, and where an element is worked out as the model runs there
/// may be no circle at all.
#[test]
fn a_circle_is_told_with_what_helps() {
    let start = |kind: &str| {
        format!(
            "starts where its input does: give it a value to start from as its last argument|the {kind} "
        )
    };
    let nothing = String::new();
    for (function, helps) in [
        ("SMTH1(b, 3)", start("smooth")),
        ("SMTH3(b, 3)", start("smooth")),
        ("SMTHN(b, 3, 2)", start("smooth")),
        ("DELAY1(b, 3)", start("delay")),
        ("DELAYN(b, 3, 2)", start("delay")),
        ("DELAY(b, 3)", start("delay")),
        // It starts from what it is given, or from what is no argument of it.
        ("SMTH1(1, 3, b)", nothing.clone()),
        ("DELAY(1, 3, b)", nothing.clone()),
        ("TREND(b, 3)", nothing.clone()),
        ("INIT(b)", nothing),
    ] {
        let text = format!("a = {function}\nb = 100 - a * 0.5");
        let found = check(&text::read(&text).0).findings;
        let [one] = &found[..] else {
            panic!("{function}: {found:?}")
        };
        let circle = "'a' depends on itself at one time: a \u{2192} b \u{2192} a";
        let (_, rest) = one.message.split_once(circle).unwrap_or_else(|| {
            panic!("{function}: {}", one.message);
        });
        assert_eq!(rest.is_empty(), helps.is_empty(), "{function}: {rest}");
        assert!(
            helps.split('|').all(|h| rest.contains(h)),
            "{function}: {rest}"
        );
    }
    ready("a = SMTH1(b, 3, 10)\nb = 100 - a * 0.5");

    let head = "dim T = a b c\nidx[T] = T - 1\n";
    let says = |whose: &str| {
        format!(
            "at an element that is worked out as the model runs, so {whose} elements cannot be put in an order: "
        )
    };
    for (rest, want) in [
        (
            "x[T] = IF T = 1 THEN 1 ELSE x[idx[T]] + 1",
            format!("'x' reads itself {}x \u{2192} x", says("its")),
        ),
        (
            "x[T] = IF T = 1 THEN 1 ELSE y[idx[T]] + 1\ny[T] = x[T] * 2",
            format!("'x' reads 'y' {}x \u{2192} y \u{2192} x", says("their")),
        ),
    ] {
        let found = check(&text::read(&format!("{head}{rest}")).0).findings;
        assert_eq!((found.len(), &found[0].message), (1, &want), "{rest}");
    }
    // One that waits for itself whatever is worked out.
    let found = check(&text::read("dim T = a b\nx[T] = x[T] + 1").0).findings;
    assert!(
        found[0]
            .message
            .starts_with("'x' depends on itself at one time")
    );
    // Two functions that call each other say so, and so does one that calls itself.
    for (text, want) in [
        (
            "y = f(1)\nmodel f(p) = f\np = 0\nf = f(p) + 1",
            "this function calls itself",
        ),
        (
            "y = f(1)\nmodel f(p) = o\np = 0\no = f(p) + 1",
            "this function calls itself",
        ),
    ] {
        refuse(&[(text, FindingKind::Circle, want)]);
    }
}

/// A variable with the name of a dimension would be the one here and the other there: an
/// equation over the dimension reads `other` as its place along it, whatever the
/// variable is. It is told where it is defined, of whatever kind it is and in whatever
/// model, and of the compiler's own functions nothing is.
#[test]
fn a_variable_with_the_name_of_a_dimension_is_refused() {
    let says = "'Other' is the name of a dimension too: give one of the two another name";
    for (text, model) in [
        ("other[Other] = 1\ny[Other] = other", "main"),
        ("other = 1\ny = other", "main"),
        ("\"OTHER\" = 1", "main"),
        ("stock other = 1 + y\ny = 1", "main"),
        ("table other = (0,1) (1,2)\ny = other(1)", "main"),
        ("module other = sub\nmodel sub\nx = 1", "main"),
        ("module m = sub\nmodel sub\nother = 1", "sub"),
        ("y = f(1)\nmodel f(other) = o\nother = 0\no = other", "f"),
    ] {
        let found = check(&text::read(&format!("dim Other = a b\n{text}")).0).findings;
        let told: Vec<_> = found.iter().filter(|f| f.kind == Duplicate).collect();
        let [one] = &told[..] else {
            panic!("{text}: {found:?}")
        };
        assert_eq!((&one.message[..], &one.model[..]), (says, model), "{text}");
        let named = one.variable.as_deref().unwrap_or_default();
        assert_eq!(simlin_base::common::canonicalize(named), "other", "{text}");
    }
    // Its elements' names are another matter, and so are the names in a trend.
    let text =
        "dim Stock = a b\ndim Input = p q\na = 3\ny[Stock] = TREND(Stock * a, 5) + SMTH1(1, 2)";
    super::check(&[(text, "y[a]", &[1.0])]);
}

/// A function that keeps something can be left to start where its input does, and has to
/// be given the rest: with a time that nobody wrote it would be another function, and
/// nothing would say so. XMILE 1.0 section 3.5.3 has the smooths, the delays and the
/// trends with as many.
#[test]
fn a_function_of_the_librarys_is_given_all_but_its_start() {
    let known = crate::lower::library_functions();
    let takes = |name: &str| known.iter().find(|f| f.0 == name).unwrap().1;
    for name in ["smth1", "smth3", "delay1", "delay3", "trend"] {
        assert_eq!(takes(name), (2, 3), "{name}");
    }
    assert_eq!((takes("forcst"), takes("npv")), ((3, 3), (2, 4)));
    for (name, (fewest, most)) in &known {
        for given in 0..=most + 1 {
            let call = format!("y = {name}({})", vec!["5"; given].join(", "));
            if (*fewest..=*most).contains(&given) {
                ready(&call);
            } else {
                let says = format!("{} takes {fewest}", name.to_uppercase());
                refuse(&[(&call, Arguments, &says)]);
            }
        }
    }
}

/// A function that a person wrote takes as many arguments as it has parameters.
#[test]
fn a_persons_function_takes_all_its_arguments() {
    let of = |equation: &str| {
        format!(
            "{equation}\nmodel mymac(p, q) = o\np = 3\nq = 4\no = p + q\nmodel one(p) = p\np = 0"
        )
    };
    for (equation, want) in [
        ("x = mymac(1)", "MYMAC takes 2 arguments, but 1 is given"),
        ("x = mymac()", "MYMAC takes 2 arguments, but 0 are given"),
        (
            "x = mymac(1, 2, 3)",
            "MYMAC takes 2 arguments, but 3 are given",
        ),
        ("x = 1 + one()", "ONE takes 1 argument, but 0 are given"),
    ] {
        let found = check(&text::read(&of(equation)).0).findings;
        let of_main: Vec<_> = found.iter().filter(|f| f.model == "main").collect();
        assert_eq!(of_main.len(), 1, "{equation}: {found:?}");
        let one = of_main[0];
        assert_eq!(
            (one.kind, &one.message[..]),
            (Arguments, want),
            "{equation}"
        );
        assert!(one.place.is_some(), "{equation}");
    }
    super::check(&[
        (&of("x = mymac(1, 2)"), "x", &[3.0]),
        (&of("x = SMTH1(5, 2)"), "x", &[5.0]),
    ]);
}

/// In a subscript an element's name alone is one of the dimension at that place,
/// however deep it is, and no other's: the number of that one would read the
/// element that has it there.
#[test]
fn an_element_of_another_dimension_is_no_subscript() {
    let of = |x: &str| {
        format!(
            "dim Row = r1 r2 r3\ndim Column = c1 c2 c3\ndim Part = r2 r3 of Row\nv[Column] = Column\nrate[Row,Column] = 10 * Row + Column\nsome[Part] = Part\nc3 = 1\nx = {x}"
        )
    };
    for (x, element, dimension, at) in [
        ("rate[c2, c1]", "c2", "Row", (5, 7)),
        ("rate[r2, r1]", "r1", "Column", (9, 11)),
        ("rate[c2 + 1, c1]", "c2", "Row", (5, 7)),
        ("rate[r1, 4 - MAX(c1, r2)]", "r2", "Column", (21, 23)),
        ("rate[SMTH1(c1, 1), c1]", "c1", "Row", (11, 13)),
        ("SUM(rate[c1, *])", "c1", "Row", (9, 11)),
        ("SUM(rate[1:c2, c1])", "c2", "Row", (11, 13)),
        ("some[r1]", "r1", "Part", (5, 7)),
        // Each is of the innermost subscript that it is in.
        ("rate[v[r1], c1]", "r1", "Column", (7, 9)),
    ] {
        let found = check(&text::read(&of(x)).0).findings;
        let [one] = &found[..] else {
            panic!("{x}: {found:?}")
        };
        let want = format!("'{element}' is not an element of '{dimension}'");
        assert_eq!((one.kind, &one.message), (Subscript, &want), "{x}");
        let span = one.place.unwrap().span;
        assert_eq!((span.start, span.end), at, "{x}");
    }
    for (x, want) in [
        ("rate[r2, c1]", 21.0),
        ("rate[r1 + 1, c1]", 21.0),
        ("rate[r1, 4 - MAX(c1, c2)]", 12.0),
        ("rate[v[c2], c1]", 21.0),
        // Its number on another is written out.
        ("rate[Column.c2, c1]", 21.0),
        ("rate[Column.c2 + 1, c1]", 31.0),
        // A variable's name is the variable, but where the dimension has it.
        ("rate[c3, c1]", 11.0),
        ("rate[c3 + 1, c1]", 21.0),
        ("rate[r1, c3]", 13.0),
    ] {
        super::check(&[(&of(x), "x", &[want])]);
    }
}

/// In what is worked out for a subscript an element's name alone stands for one
/// number. One that has another on the dimension it is a part of, or on one that
/// is named beside it, is no number to work with till it is written out.
#[test]
fn an_element_of_two_numbers_is_written_out_in_a_subscript() {
    let of = |equation: &str| {
        format!(
            "dim Row = r1 r2 r3\ndim Part = r2 r3 of Row\ndim Tail = r2 r3\ndim Back = r3 r2 r1\ndim D = a b c\ndim F = b c d\ndim Odd = p-q r-s\ndim End = r-s of Odd\nv[Row] = 10 * Row\nsome[Part] = 10 * Part\nturn[Back] = Row.r1\ng[F] = 10 * F\nodds[End] = 1\n{equation}"
        )
    };
    let two = |name: &str, (n, one, a): (u32, &str, &str), (m, other, b): (u32, &str, &str)| {
        format!("'{name}' is number {n} in '{one}' and number {m} in '{other}': write {a} or {b}")
    };
    let part = two("r2", (1, "Part", "Part.r2"), (2, "Row", "Row.r2"));
    let back = two("r3", (1, "Back", "Back.r3"), (3, "Row", "Row.r3"));
    let overlap = two("b", (1, "F", "F.b"), (2, "D", "D.b"));
    let tail = two("r2", (2, "Row", "Row.r2"), (1, "Tail", "Tail.r2"));
    let odd = two(
        "r-s",
        (1, "End", "\"End\u{b7}r-s\""),
        (2, "Odd", "\"Odd\u{b7}r-s\""),
    );
    for (equation, want, at) in [
        ("x = some[r2 + 1]", &part, (5, 7)),
        ("x = some[MAX(1, r2)]", &part, (12, 14)),
        ("x = SUM(some[r2:MIN(r2, 2)])", &part, (16, 18)),
        ("x[Row] = some[IF Row = r2 THEN 1 ELSE 2]", &part, (14, 16)),
        ("x = turn[r3 + 1]", &back, (5, 7)),
        ("x = odds[\"r-s\" * 1]", &odd, (5, 10)),
        // Of dimensions that neither is a part of the other, and of a part that
        // is not declared to be one.
        ("x[D] = g[IF D = b THEN 1 ELSE 2]", &overlap, (9, 10)),
        ("x[Tail] = v[IF Tail = r2 THEN 1 ELSE 3]", &tail, (12, 14)),
    ] {
        let found = check(&text::read(&of(equation)).0).findings;
        let [one] = &found[..] else {
            panic!("{equation}: {found:?}")
        };
        assert_eq!((one.kind, &one.message), (Subscript, want), "{equation}");
        let span = one.place.unwrap().span;
        assert_eq!((span.start, span.end), at, "{equation}");
    }
    for (equation, name, want) in [
        ("x = some[r2]", "x", 20.0),
        ("x = SUM(some[r2:r3])", "x", 50.0),
        ("x = some[Part.r2 + 1]", "x", 30.0),
        ("x = some[Row.r2 - 1]", "x", 20.0),
        (
            "x[Row] = some[IF Row = Row.r2 THEN 1 ELSE 2]",
            "x[r2]",
            20.0,
        ),
        ("x[D] = g[IF D = D.b THEN 1 ELSE 2]", "x[b]", 10.0),
        // One number on both, or one that nothing here has another of.
        ("x = some[MAX(1, v[r2] / 10 - 1)]", "x", 20.0),
        ("x = v[r2 + 1]", "x", 30.0),
        ("x = g[b + 1]", "x", 20.0),
        ("x[Part] = v[IF Part = r2 THEN 1 ELSE 3]", "x[r2]", 10.0),
        // A variable of the name is that.
        ("r2 = 1\nx = some[r2 + 1]", "x", 30.0),
    ] {
        super::check(&[(&of(equation), name, &[want])]);
    }
}

/// An element by its name alone is one in a subscript, at any depth, and nowhere
/// else (XMILE 1.0 sections 2.1 and 3.7.1): what is a slip for a variable's name
/// is no number.
#[test]
fn an_element_by_its_name_alone_is_no_value() {
    let head = "dim Sales Region = North_East south\ndim Area = south west\ndim Odd = 1st a-b\nx[Sales Region] = 10 * Sales_Region\nmodel f(p) = p\np = 0";
    // The equation is the main model's, which is first.
    let of = |equation: &str| {
        let (own, rest) = head.split_once("\nmodel").unwrap();
        format!("{own}\n{equation}\nmodel{rest}")
    };
    let hint = |name: &str, how: &str| format!("there is no variable named '{name}'; {how}");
    for (equation, want) in [
        (
            "y = North_East * 2",
            hint(
                "north_east",
                "the element of 'Sales Region' is written Sales_Region.North_East",
            ),
        ),
        (
            "y = 1 + MAX(\"North East\", 1)",
            hint(
                "north_east",
                "the element of 'Sales Region' is written Sales_Region.North_East",
            ),
        ),
        (
            "y[Area] = IF Area = south THEN 1 ELSE 0",
            hint(
                "south",
                "the elements of that name are written Sales_Region.south and Area.south",
            ),
        ),
        (
            "y = SMTH1(west, 1)",
            hint("west", "the element of 'Area' is written Area.west"),
        ),
        (
            "y = f(west)",
            hint("west", "the element of 'Area' is written Area.west"),
        ),
        (
            "y = x[1] + west",
            hint("west", "the element of 'Area' is written Area.west"),
        ),
        (
            "y = \"1st\"",
            hint("1st", "the element of 'Odd' is written Odd.1st"),
        ),
        (
            "y = \"a-b\"",
            hint("a-b", "the element of 'Odd' is written \"Odd\u{b7}a-b\""),
        ),
    ] {
        let mut project = text::read(&of(equation)).0;
        // As a person names one.
        if let DimensionElements::Named(names) = &mut project.dimensions[0].elements {
            names[0] = "North East".to_string();
        }
        let found = check(&project).findings;
        let [one] = &found[..] else {
            panic!("{equation}: {found:?}")
        };
        assert_eq!(
            (one.kind, &one.message),
            (UnknownVariable, &want),
            "{equation}"
        );
    }
    for (equation, want) in [
        ("y = x[North_East]", 10.0),
        ("y = x[south - 1]", 10.0),
        ("y = x[MAX(north_east, south)]", 20.0),
        ("y = x[f(north_east)]", 10.0),
        ("y = x[PREVIOUS(south, south)]", 20.0),
        ("y = x[x[north_east] / 10]", 10.0),
        ("y = SUM(x[north_east:south])", 30.0),
        ("y = Sales_Region.south * 3", 6.0),
        ("y = Area.south * 3", 3.0),
        ("y = \"Odd\u{b7}a-b\" * 3 + Odd.1st", 7.0),
        // A variable of the name is what it is.
        ("y = west * 2\nwest = 7", 14.0),
    ] {
        super::check(&[(&of(equation), "y", &[want])]);
    }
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
        "the equation for 'young' reads 'c' before the first element of 'a', which is not a number";
    for (equation, want) in [
        ("d[A] = c[A - 1]", Some(first)),
        (
            "d[A] = c[A + 1]",
            Some("the equation for 'old' reads 'c' past the last element of 'a'"),
        ),
        ("d[A] = c[A - 1] + DELAY(TIME, 1)", Some(first)),
        (
            "d[A] = SUM(m[A - 1, *])",
            Some("the equation for 'young' reads 'm' before the first element of 'a'"),
        ),
        (
            "d[A] = c[A]\nd[adult] = c[A + 2]",
            Some("the equation for 'adult' reads 'c'"),
        ),
        (
            "d = c[2 + 2]",
            Some("the equation reads 'c' past the last element of 'a', which is not a number"),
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
        // In what is worked out on the way for more than the equation is for.
        (
            "table t[A,R] = (0,1) (1,2)\nd[A] = LOOKUP(t[A - 1,n], 1)",
            Some("the equation for 'young' reads 't'"),
        ),
        (
            "d[A] = SUM(VECTOR SORT ORDER(m[A - 1,*], 1))",
            Some("the equation for 'young' reads 'm'"),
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
    // Of each element whose equation makes it.
    let read =
        |e: &str| format!("the equation for '{e}' reads 'm' before the first element of 'a'");
    warns(
        &format!("{head}d[A,R] = m[A - 1, R]"),
        &[
            ("main.d", PastEnd, &read("young,p")),
            ("main.d", PastEnd, &read("young,q")),
        ],
    );
    // In a module once, however many there are.
    warns(
        "dim A = young old\nmodule m = sub\nmodule n = sub\nmodel sub\nc[A] = A\nd[A] = c[A - 1]",
        &[("sub.d", PastEnd, "the equation for 'young' reads 'c'")],
    );
}

/// A function that makes one value of an array, where what it is given has arrays and
/// goes along none of them (#1051): each is the value for the equation's element.
#[test]
fn a_function_of_an_array_that_is_given_one_value_is_told() {
    let head = "dim R = north south east\ndim P = p1 p2\npop[R] = R\n\"w 2\"[R] = 2\nm[R,P] = R\n\
                n = 1\ntable t[R] = (0,1) (1,2)\nt[north] = (0,1) (1,3)\n";
    let whole = |x: &str| format!("write '{x}' for all elements");
    let call = |f: F, given: usize, x: &str| {
        let reduced = f.reduced(given);
        let args: Vec<&str> = (0..given)
            .map(|i| if i < reduced { x } else { "0" })
            .collect();
        format!("{}({})", f.name(), args.join(", "))
    };
    // Of each function there is, however many arguments it may be given.
    let mut told = Vec::new();
    for &f in F::ALL {
        let (fewest, most) = f.arity();
        for given in fewest..=most.min(5) {
            if f.reduced(given) == 0 {
                continue;
            }
            told.push(f);
            let says = format!(
                "so {} has one value: ",
                f.name().to_uppercase().replace('_', " ")
            );
            let one = format!("{head}y[R] = {}", call(f, given, "pop * 2"));
            warns(
                &one,
                &[("main.y", OneValue, &format!("{says}{}", whole("pop[*]")))],
            );
            warns(
                &format!("{head}y[R] = {}", call(f, given, "pop[*] * 2")),
                &[],
            );
            warns(&format!("{head}y[R] = {}", call(f, given, "n * 2")), &[]);
        }
    }
    let all = [
        F::Max,
        F::Min,
        F::Mean,
        F::Sum,
        F::Prod,
        F::Size,
        F::Stddev,
        F::VectorSelect,
    ];
    assert_eq!(told, all);

    for (over, x, want) in [
        (
            "R",
            "pop",
            Some(
                "'pop' is here the value for this element alone, so SUM has one value: write 'pop[*]' for all elements",
            ),
        ),
        (
            "R",
            "pop[R] + 1",
            Some(
                "'pop[R]' is here the value for this element alone, so SUM has one value: write 'pop[*]' for all elements",
            ),
        ),
        (
            "R",
            "pop * \"w 2\" / pop",
            Some(
                "'pop' and '\"w 2\"' are here the values for this element alone, so SUM has one value: write 'pop[*]' and '\"w 2\"[*]' for all elements",
            ),
        ),
        ("R", "-pop", Some("write 'pop[*]'")),
        ("R", "IF pop > 1 THEN n ELSE 0", Some("write 'pop[*]'")),
        ("R", "pop[@1]", Some("write 'pop[*]'")),
        ("R", "m[R, p1]", Some("write 'm[*, p1]'")),
        ("R,P", "m", Some("write 'm[*,*]'")),
        ("R,P", "m[R,P]", Some("write 'm[*,*]'")),
        ("R", "MAX(pop, 2)", Some("write 'pop[*]'")),
        ("R", "PREVIOUS(pop, 0)", Some("write 'pop[*]'")),
        ("R", "SMTH1(pop, 2)", Some("write 'pop[*]'")),
        ("R", "LOOKUP(t, n)", Some("write 't[*]'")),
        // What a function in it goes along is that one's.
        ("R", "pop * SUM(pop[*])", Some("write 'pop[*]'")),
        // What is said to be written runs, and there is no more to say of it.
        ("R", "pop[*] * \"w 2\"[*] / pop[*]", None),
        ("R", "-pop[*]", None),
        ("R", "IF pop[*] > 1 THEN n ELSE 0", None),
        ("R", "m[*, p1]", None),
        ("R,P", "m[*,*]", None),
        ("R", "MAX(pop[*], 2)", None),
        ("R", "PREVIOUS(pop[*], 0)", None),
        ("R", "SMTH1(pop[*], 2)", None),
        ("R", "LOOKUP(t[*], n)", None),
        ("R", "pop[*] * SUM(pop[*])", None),
        // Something goes along an array, and the rest is beside each of its elements.
        ("R", "pop * \"w 2\"[*]", None),
        ("R", "m", None),
        ("R", "m[R,*]", None),
        ("P", "pop", None),
        ("R", "pop[1:n]", None),
        ("R", "SUM(pop[*])", None),
        ("R", "RANK(pop, 1)", None),
        // One element that is named, or worked out, is one that somebody chose.
        ("R", "pop[north]", None),
        ("R", "pop[2]", None),
        ("R", "\"w 2\"[pop]", None),
        ("R", "R", None),
        ("R", "3", None),
    ] {
        let want: Vec<_> = want
            .iter()
            .map(|says| ("main.y", OneValue, *says))
            .collect();
        warns(&format!("{head}y[{over}] = SUM({x})"), &want);
    }
    warns(&format!("{head}y = SUM(pop) + SUM(n)"), &[]);
    warns(&format!("{head}y[R] = MAX(pop, 2) + MEAN(pop, n)"), &[]);
    warns(
        &format!("{head}y[R] = VECTOR SELECT(\"w 2\"[*], pop, 0, 0, 0)"),
        &[],
    );

    // Once, for however many elements and wherever the model is used, and at its place.
    let once = "write 'pop[*]'";
    for (rest, whose) in [
        ("y[R] = 1\ny[north] = SUM(pop)", "main.y"),
        ("y[R] = SUM(pop)\ny[north] = 1", "main.y"),
        ("y[R] = 1\ninit y = SUM(pop)", "main.y"),
        ("stock y[R] = SUM(pop) + pop", "main.y"),
    ] {
        warns(&format!("{head}{rest}"), &[(whose, OneValue, once)]);
    }
    warns(
        "dim R = a b\nmodule k = sub\nmodule l = sub\nmodel sub\npop[R] = 1\ny[R] = SUM(pop)",
        &[("sub.y", OneValue, once)],
    );
    // What no element has is not a part of the model.
    warns(
        &format!("{head}y[R] = SUM(pop)\ny[north] = 1\ny[south] = 1\ny[east] = 1"),
        &[],
    );
    let (compiled, _) =
        compile(&format!("{head}y[R] = 1 + SUM(pop * 2)"), Limits::default()).unwrap();
    assert_eq!(shown(compiled.warnings()), ["main.y OneValue 0 8..15"]);

    // A conveyor by itself has what is on it, which is many.
    let belt = "dim R = a b\nconveyor c[R] = 6 + in - out | len 3\nin[R] = 1\n";
    warns(&format!("{belt}y[R] = SUM(c) + MAX(c)"), &[]);
    warns(
        &format!("{belt}y[R] = SUM(c * 2)"),
        &[("main.y", OneValue, "write 'c[*]'")],
    );
}

/// It is looked for where an index can miss, and among what guards that, and no
/// longer than a compile may take: past so many points there is no word of it.
#[test]
fn a_read_of_no_element_in_a_large_array_is_told() {
    let head = "dim D = 65536\ndim E = 65537\nx[D] = D\nw[E] = E\n";
    let told = "the equation for '65536' reads 'x' past the last element of 'd'";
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
    // Of one that is picked as the model runs nobody knows that it will be.
    assert_eq!(model("y = LOOKUP(t[TIME], 0.5)"), vec![]);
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
        let Kind::Module { inputs, .. } = &mut module.kind else {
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

/// The equation for the elements that have none of their own is told of where
/// each has one: a person sees it. Which of them it would be for nobody says, so
/// it is told what is wrong whichever that is.
#[test]
fn an_equation_for_all_others_is_looked_at_where_there_are_none() {
    let of = |rest: &str| {
        format!("dim D = a b\ndim S = b of D\nk[S] = 5\nx[D] = {rest}\nx[a] = 1\nx[b] = 2")
    };
    for (rest, want) in [
        ("1 + nosuch", vec!["main.x UnknownVariable 0 4..10"]),
        ("nofunc(3)", vec!["main.x UnknownFunction 0 0..9"]),
        ("1 + ABS(1, 2, 3)", vec!["main.x Arguments 0 4..16"]),
        ("SMTH1(nosuch, 2)", vec!["main.x UnknownVariable 0 6..12"]),
        ("k[D] * nosuch", vec!["main.x UnknownVariable 0 7..13"]),
        ("SUM(k[*:Gone])", vec!["main.x UnknownDimension 0 6..12"]),
        // Right for one of them, and for none that there is.
        ("k[D] * 2", vec![]),
        ("k[S] * 2", vec![]),
        ("x[D]", vec![]),
        ("SMTH1(TIME, 2)", vec![]),
    ] {
        assert_eq!(told(&of(rest)), want, "{rest}");
    }
    // Nothing is made of it.
    let variables = |rest: &str| {
        let project = text::read(&of(rest)).0;
        let mut models = Models::new(&project, Limits::default());
        let main = models.main().unwrap();
        models.lower(main).flat.vars.len()
    };
    assert_eq!(variables("SMTH1(TIME, 2)"), variables("3"));
}

/// Which connection of a module it is that is wrong, and what is wrong with it.
#[test]
fn a_connection_that_is_wrong_is_named() {
    for (from, to, want) in [
        (
            "nosuch",
            "m.p",
            "in its connection from 'nosuch' to 'm\u{b7}p', there is no variable named 'nosuch'",
        ),
        (
            "n",
            "m.p",
            "in its connection from 'n' to 'm\u{b7}p', 'n' is a module: name one of its variables",
        ),
        ("", "m.p", "its connection to 'm\u{b7}p' is from nothing"),
        ("k", "", "its connection from 'k' is to nothing"),
        (
            "k",
            "m.nosuch",
            "its connection from 'k' to 'm\u{b7}nosuch' has no effect: the model 'sub' has no input 'nosuch'",
        ),
        (
            "k",
            "p",
            "its connection from 'k' to 'p' has no effect: 'p' is not in 'm'",
        ),
        (
            "m.o",
            "m.p",
            "its connection from 'm\u{b7}o' to 'm\u{b7}p' has no effect: what it is from is in 'm' itself",
        ),
    ] {
        let model =
            format!("k = 5\nmodule m = sub {to}<-{from}\nmodule n = sub\nmodel sub\np = 1\no = p");
        let mut project = text::read(&model).0;
        let module = &mut project.models[0].variables[1];
        let Kind::Module { inputs, .. } = &mut module.kind else {
            unreachable!("it is a module")
        };
        (inputs[0].source, inputs[0].port) = (from.to_string(), to.to_string());
        let found = check(&project).findings;
        let said: Vec<_> = found
            .iter()
            .map(|f| (f.variable.as_deref(), &f.message[..]))
            .collect();
        assert_eq!(said, [(Some("m"), want)], "{from} to {to}");
    }
}

/// Models that are inside each other are told of where the circle closes, by
/// the way round it, and in the model that runs, which has no other word of it.
#[test]
fn models_in_a_circle_are_told_by_the_way_round() {
    let it = "Circle: this module contains itself";
    for (model, want) in [
        ("module m = main", vec![format!("main.m {it}")]),
        (
            "module m = sub\nmodel sub\nmodule up = main",
            vec![
                "main.m Circle: a module in this one contains itself: main \u{2192} sub \u{2192} main".to_string(),
                format!("sub.up {it}: main \u{2192} sub \u{2192} main"),
            ],
        ),
        (
            "module x = A\nmodule y = A\nmodel A\nmodule m = B\nmodel B\nmodule n = C\nmodel C\nmodule o = B",
            vec![
                "main.x Circle: a module in this one contains itself: B \u{2192} C \u{2192} B".to_string(),
                "main.y Circle: a module in this one contains itself: B \u{2192} C \u{2192} B".to_string(),
                format!("C.o {it}: B \u{2192} C \u{2192} B"),
            ],
        ),
    ] {
        assert_eq!(all(model), want, "{model}");
    }
}

/// All that is said of a project, each as `told` has it with its message after.
fn all(text: &str) -> Vec<String> {
    let found = check(&text::read(text).0).findings;
    let shown = shown(&found).into_iter().zip(&found);
    shown.map(|(s, f)| format!("{s}: {}", f.message)).collect()
}

/// A model that the one that runs does not use is looked at as if it ran, and
/// stops nothing. One that a function or a module uses is looked at there.
#[test]
fn a_model_that_nothing_uses_is_looked_at_too() {
    let main =
        "x = 1\ny = f(2)\nmodule m = used\nmodel f(p) = o\np = 0\no = p\nmodel used\nz = 1\n";
    assert_eq!(all(main), Vec::<String>::new());
    let draft = "model draft\na = nosuch\nb = b\nmodule n = part\nmodel part\nc = SIN()";
    let text = format!("{main}{draft}");
    let checked = check(&text::read(&text).0);
    assert!(checked.compiled.is_ok());
    let circle = "'b' depends on itself at one time: b \u{2192} b";
    assert_eq!(
        all(&text),
        [
            "draft.a UnknownVariable 0 0..6: there is no variable named 'nosuch'".to_string(),
            format!("draft.b Circle: {circle}"),
            "part.c Arguments 0 0..5: SIN takes 1 argument, but 0 are given".to_string(),
        ]
    );
    // One whose name a later one has is not that name's model.
    let twice = "x = 1\nmodel sub\na = nosuch\nmodel Sub\na = 1";
    assert_eq!(
        all(twice),
        [
            " Duplicate: two models have one name: 'sub' and 'Sub' differ only in capitals, spaces or underscores"
        ]
    );
}

/// The equation of an input that is given its value in every use is read by
/// nothing, and is wrong all the same if it is.
#[test]
fn the_equation_of_an_input_is_looked_at_too() {
    let of = |own: &str, uses: &str| {
        let text = format!("k = 1\n{uses}\nmodel sub\np = {own}\no = p + 1");
        let checked = check(&text::read(&text).0);
        let found: Vec<String> = shown(&checked.findings);
        (checked.compiled.is_ok(), found.join(", "))
    };
    let given = "module m = sub p<-k";
    for (own, want) in [
        ("0", ""),
        ("{none}", ""),
        ("k2 * 2", "sub.p UnknownVariable 0 0..2"),
        ("2 +", "sub.p Unfinished 0 2..3"),
        ("p", "sub.p Circle"),
        // One that goes by other variables too.
        ("o * 2", "sub.p Circle"),
    ] {
        assert_eq!(of(own, given), (true, want.to_string()), "{own}");
        let twice = format!("{given}\nmodule n = sub p<-k");
        assert_eq!(of(own, &twice), (true, want.to_string()), "{own}");
    }
    // Once, and where something reads it, what stops the model.
    let not_given = format!("{given}\nmodule n = sub");
    let want = "sub.p Unfinished 0 2..3".to_string();
    assert_eq!(of("2 +", &not_given), (false, want));
}

/// Whatever else is wrong, each thing that is gets its word.
#[test]
fn everything_that_is_wrong_is_said_at_once() {
    for (text, want) in [
        // Each of an array's texts, and once for all the elements it is for.
        (
            "dim D = a b c\nx[D] = 1 + p\nx[a] = 2 +\nx[b] = 3 *",
            vec!["main.x Unfinished 1 2..3", "main.x Unfinished 2 2..3"],
        ),
        (
            "dim D = a b c\nx[D] = 1 + p\nx[a] = q",
            vec![
                "main.x UnknownVariable 0 4..5",
                "main.x UnknownVariable 1 0..1",
            ],
        ),
        // An initial equation beside the other.
        (
            "x = 1 + p\ninit x = q",
            vec![
                "main.x UnknownVariable 0 4..5",
                "main.x UnknownVariable 0 initial 0..1",
            ],
        ),
        // A circle beside an equation that cannot be read, and a read past the
        // end.
        (
            "dim D = a b\na = b\nb = a\nc = nosuch\nv[D] = 1\nw[D] = v[D - 1]",
            vec![
                "main.a Circle",
                "main.c UnknownVariable 0 0..6",
                "main.w PastEnd 0 0..8",
            ],
        ),
        // Two of one name, and what is wrong with a variable all the same.
        (
            "dim D = a b\ndim d = p q\nx = nosuch",
            vec![" Duplicate", "main.x UnknownVariable 0 0..6"],
        ),
    ] {
        assert_eq!(told(text), want, "{text}");
    }
}

/// A circle is told by a shortest way around it, and by its variables' names in
/// the model that runs. One that there is at every step is told once.
#[test]
fn a_circle_is_told_by_a_way_around_it() {
    for (text, want) in [
        (
            "d = c\nc = b + e\ne = d + b\nb = a\na = d",
            "'a' depends on itself at one time: a \u{2192} d \u{2192} c \u{2192} b \u{2192} a",
        ),
        (
            "stock s = a + f\na = b\nb = s\nf = a",
            "the initial value of 'a' depends on itself at one time: a \u{2192} b \u{2192} s \u{2192} a",
        ),
        (
            "stock s = a + a\na = b\nb = a",
            "'a' depends on itself at one time: a \u{2192} b \u{2192} a",
        ),
        (
            "x = PREVIOUS(x, 0) + SMTH1(x, 1, x)",
            "the initial value of 'x' depends on itself at one time: x \u{2192} x",
        ),
    ] {
        let found = compile(text, Limits::default()).unwrap_err();
        let said: Vec<&str> = found.iter().map(|f| &f.message[..]).collect();
        assert_eq!(said, [want], "{text}");
    }
}

/// What a host needs to say it in words of its own: whose element it is, where
/// in its text, and what of the read is wrong.
#[test]
fn a_misread_is_told_in_parts() {
    let head = "dim A = young adult old\ndim R = p q\nc[A] = A\nm[A,R] = A\nn = 1\n";
    let past = |before_first| {
        Some(Misread::PastEnd {
            dimension: "a".into(),
            before_first,
        })
    };
    let unpaired = |variable: &str, dimensions: &[&str]| {
        Some(Misread::Unpaired {
            variable: variable.into(),
            dimensions: dimensions.iter().map(|d| d.to_string()).collect(),
        })
    };
    type Told<'a> = (Option<&'a str>, Option<(usize, u32, u32)>, Option<Misread>);
    let rows: Vec<(&str, Vec<Told>)> = vec![
        (
            "d[A] = 1 + c[A - 1]",
            vec![(Some("young"), Some((0, 4, 12)), past(true))],
        ),
        // At each element that makes it, the last here twice over.
        (
            "d[A] = c[A + 2]",
            vec![
                (Some("adult"), Some((0, 0, 8)), past(false)),
                (Some("old"), Some((0, 0, 8)), past(false)),
            ],
        ),
        ("d = c[2 - 2]", vec![(None, Some((0, 0, 8)), past(true))]),
        (
            "d[A] = 1\nd[old] = c[A + 1]",
            vec![(Some("old"), Some((1, 0, 8)), past(false))],
        ),
        // Where one position is both before and past, by what is asked.
        (
            "d[A] = c[IF A = 1 THEN 0 ELSE 9]",
            vec![
                (Some("young"), Some((0, 0, 25)), past(true)),
                (Some("adult"), Some((0, 0, 25)), past(false)),
                (Some("old"), Some((0, 0, 25)), past(false)),
            ],
        ),
        // In what is made of an equation on the way, and given to a function.
        (
            "d[A] = PREVIOUS(c[A - 1], 0)",
            vec![(Some("young"), Some((0, 9, 17)), past(true))],
        ),
        (
            "d[A] = 2 * SMTH1(c[A - 1], 1)",
            vec![(Some("young"), Some((0, 10, 18)), past(true))],
        ),
        // The element of a function's argument that is over less than the
        // equation is no element of the equation's variable.
        (
            "d[A,R] = R + SMTH1(c[A - 1], 1)",
            vec![(None, Some((0, 10, 18)), past(true))],
        ),
        (
            "d = 1 + c",
            vec![(None, Some((0, 4, 5)), unpaired("c", &["a"]))],
        ),
        (
            "d = m + 1",
            vec![(None, Some((0, 0, 1)), unpaired("m", &["a", "r"]))],
        ),
        (
            "d = n[1]",
            vec![(None, Some((0, 0, 4)), unpaired("n", &[]))],
        ),
        ("stock d = 0 + c", vec![(None, None, unpaired("c", &["a"]))]),
        // Too few subscripts are no dimensions to add or to take.
        ("d = m[young]", vec![(None, Some((0, 0, 8)), None)]),
    ];
    for (text, want) in rows {
        let found = check(&text::read(&format!("{head}{text}")).0).findings;
        let one = |f: &Finding| {
            let place = f.place.map(|p| (p.clause, p.span.start, p.span.end));
            (f.element.clone(), place, f.misread.clone())
        };
        let told: Vec<_> = found.iter().map(one).collect();
        let told: Vec<Told> = told
            .iter()
            .map(|(e, p, m)| (e.as_deref(), *p, m.clone()))
            .collect();
        assert_eq!(told, want, "{text}");
    }
}

/// What a model has that does not stop it, whether or not anything uses the
/// model.
#[test]
fn what_a_model_is_written_like_is_told() {
    let twice = |lists: &str| format!("RepeatedFlow: it has {lists}: each flow counts once");
    for (text, want) in [
        (
            "stock s = 0 + in + In + b - out - out\nin = 1\nb = 1\nout = 1",
            vec![twice("'in' twice among its inflows, and 'out' twice among its outflows")],
        ),
        ("stock s = 0 + in - in\nin = 1", vec![]),
        (
            "dim D = a b c\nx[a] = 1\nx[b] = nosuch",
            vec!["NoElementEquation: it has no equation for 'c', and none for the elements that are not listed, so that is 0".to_string(), "UnknownVariable 1 0..6: there is no variable named 'nosuch'".to_string()],
        ),
        ("dim D = a b c\nx[D] = 0\nx[a] = 1", vec![]),
        // An equation that cannot be read is one all the same.
        (
            "dim D = a b\nx[a] = 1\nx[b] = 1 +",
            vec!["Unfinished 1 2..3: the equation ends unexpectedly".to_string()],
        ),
        // A table of its own is what an element is.
        ("dim D = a b\ntable t[a] = (0,1)\ntable t[b] = (0,1)", vec![]),
        ("x = nan", vec![unwritten("")]),
        ("x = (nan)", vec![unwritten("")]),
        ("x = nan + 1", vec![]),
        ("x = nan\nNaN = 3", vec![]),
        ("dim D = a b\nx[D] = nan", vec![unwritten("")]),
        ("dim D = a b\nx[D] = nan\nx[a] = 1", vec![unwritten(" for every element with no equation of its own")]),
        ("dim D = a b\nx[D] = 1\nx[b] = nan", vec![unwritten(" for 'b'")]),
        ("dim D = a b\nx[D] = 1\nx[a] = nan\nx[b] = nan", vec![unwritten("")]),
        ("dim D = a b\nx[D] = nan\nx[a] = 1\nx[b] = 2", vec![]),
    ] {
        for (model, text) in [
            ("main", text.to_string()),
            ("other", with_dimensions_first("model other\n", text)),
        ] {
            let told: Vec<String> = all(&text)
                .into_iter()
                .map(|s| s.split_once(' ').unwrap().1.to_string())
                .collect();
            assert_eq!(told, want, "{text}");
            assert!(all(&text).iter().all(|s| s.starts_with(model)), "{text}");
        }
    }
    let text = "stock s = nan + f\nf = 1";
    assert!(all(text)[0].contains("it has no initial value yet"));
    // Of two models of one name the last is the one there is.
    let told = all("x = 1\nmodel sub\ny = nan\nmodel Sub\ny = nan");
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].starts_with("Sub.y Unwritten"), "{told:?}");
}

fn unwritten(what: &str) -> String {
    format!(
        "Unwritten: it has no equation{what} yet, only a NaN where that belongs, as Vensim's 'A FUNCTION OF(...)' is read: so it is not a number, and what is worked out from it is not to be relied on"
    )
}

/// The variables of a model as those of another, `head` being the line that
/// begins it.
fn with_dimensions_first(head: &str, text: &str) -> String {
    let (dims, rest): (Vec<&str>, Vec<&str>) = text.lines().partition(|l| l.starts_with("dim "));
    format!("{}\n{head}{}", dims.join("\n"), rest.join("\n"))
}

/// An equation for an element there is none of is left out, and told with the
/// name it has.
#[test]
fn an_equation_for_no_element_is_told() {
    let mut project = text::read("dim D = a b\nx[D] = 1\nx[a] = 2").0;
    for (at, want) in [
        ("a", vec![]),
        ("Ab c", vec![(NoElement, Some("ab_c"), "'Ab c'")]),
        ("a,b", vec![(NoElement, Some("a,b"), "'a,b'")]),
    ] {
        let clauses = &mut project.models[0].variables[0].clauses;
        clauses[1].at = At::Element(at.into());
        let found = check(&project).findings;
        let told = |(f, w): (&Finding, &(FindingKind, Option<&str>, &str))| {
            f.kind == w.0 && f.element.as_deref() == w.1 && f.message.contains(w.2)
        };
        assert_eq!(found.len(), want.len(), "{at}: {found:?}");
        assert!(found.iter().zip(&want).all(told), "{at}: {found:?}");
    }
}
