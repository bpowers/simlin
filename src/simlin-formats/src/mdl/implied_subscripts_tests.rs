// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Each way a name that writes no subscripts meets the dimensions of the
//! equation reading it, saved: what the save writes, that it reads back to
//! the same stocks and flows and the same numbers, and that saving it again
//! writes the same bytes.

use crate::mdl::subscript_rule::{
    arrayed_names_without_subscripts, is_said, ranges_not_on_the_left,
};
use crate::mdl::{parse_mdl, project_to_mdl, project_to_mdl_with_warnings};
use simlin_base::datamodel::{Project, Variable};
use simlin_engine::test_common::TestProject;

/// `a` and `t` are two dimensions of the same elements; `m` is mapped onto
/// `a`, and `n` has `a` mapped onto it.
fn project() -> TestProject {
    TestProject::new("implied")
        .with_sim_time(0.0, 2.0, 1.0)
        .named_dimension_with_mapping("a", &["a1", "a2"], "n")
        .named_dimension("b", &["b1", "b2", "b3"])
        .named_dimension("n", &["n1", "n2"])
        .named_dimension("t", &["a1", "a2"])
        .named_dimension_with_mapping("m", &["m1", "m2"], "a")
        .array_flow("fa[a]", "a * 1 + TIME", None)
        .array_flow("fb[b]", "b * 100", None)
        .array_flow("fba[b, a]", "b * 10 + a", None)
        .array_flow("fm[m]", "m * 3", None)
        .array_flow("fn1[n]", "n * 5", None)
        .array_flow("ft[t]", "t * 7", None)
        .flow("one", "1", None)
}

fn saved(project: &Project) -> String {
    project_to_mdl(project)
        .expect("the model writes")
        .replace("\r\n", "\n")
}

/// The right-hand side of each equation of `save` that defines `name`, with
/// its left-hand side.
fn equations_of(save: &str, name: &str) -> Vec<String> {
    save.split('|')
        .flat_map(|entry| entry.split("~~"))
        .map(|entry| entry.trim().split("\n\t~").next().unwrap().trim())
        .filter(|equation| {
            equation
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(['=', '[', ' ']))
        })
        .map(|equation| equation.replace("=\n\t", " = "))
        .collect()
}

fn run(project: &Project, name: &str) -> Vec<(String, Vec<f64>)> {
    let mut series: Vec<(String, Vec<f64>)> = TestProject::from_datamodel(project.clone())
        .simulate()
        .unwrap_or_else(|why| panic!("{why}, for\n{}", saved(project)))
        .into_iter()
        .filter(|(key, _)| key == name || key.starts_with(&format!("{name}[")))
        .collect();
    series.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!series.is_empty(), "{name} is in the run");
    series
}

/// The series of `name`, one for each element, in the elements' order. A
/// numbered element is a named one in a save, so the names are not compared.
fn values(project: &Project, name: &str) -> Vec<Vec<f64>> {
    let series = run(project, name);
    series.into_iter().map(|(_, values)| values).collect()
}

/// What every row holds: an array is without its subscripts only where the save
/// says so, every range on the right is one the left holds or is mapped onto, the
/// save computes what the model did, and a second save is the first.
fn check(project: &Project, name: &str) -> (String, Project) {
    let (save, warnings) = project_to_mdl_with_warnings(project).expect("the model writes");
    let save = save.replace("\r\n", "\n");
    for bare in arrayed_names_without_subscripts(&save) {
        assert!(is_said(&bare, &warnings), "{bare}: {warnings:?}\n{save}");
    }
    let back = parse_mdl(&save).expect("the save reads");
    assert_eq!(ranges_not_on_the_left(&save, &back), [""; 0], "{save}");
    assert_eq!(values(project, name), values(&back, name), "{save}");
    assert_eq!(saved(&back), save, "a second save writes the same");
    (save, back)
}

fn flows_of(project: &Project, name: &str) -> (Vec<String>, Vec<String>) {
    match project.models[0].get_variable(name) {
        Some(Variable::Stock(stock)) => (stock.inflows.clone(), stock.outflows.clone()),
        other => panic!("{name} is a stock: {other:?}"),
    }
}

#[test]
fn a_stock_is_saved_with_the_subscripts_of_its_flows() {
    // The stock's dimensions, its flows in and out, and the rate written.
    type Row = (
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
        &'static str,
    );
    let rows: &[Row] = &[
        ("a", &["fa"], &[], "s[a] = INTEG(fa[a], 0)"),
        (
            "a",
            &["fa", "one"],
            &["fm"],
            "s[a] = INTEG(fa[a]+one-fm[m], 0)",
        ),
        // Part of the stock's dimensions, and the same in another order.
        ("a, b", &["fa"], &["fb"], "s[a,b] = INTEG(fa[a]-fb[b], 0)"),
        ("a, b", &["fba"], &[], "s[a,b] = INTEG(fba[b, a], 0)"),
        // Mapped onto the stock's dimension, whose name the flow's own takes.
        ("a", &["fm"], &[], "s[a] = INTEG(fm[m], 0)"),
        ("n", &["fa"], &[], "s[n] = INTEG(fa[a], 0)"),
    ];
    for (dims, inflows, outflows, written) in rows {
        let project = project()
            .array_stock(&format!("s[{dims}]"), "0", inflows, outflows, None)
            .build_datamodel();
        let (save, back) = check(&project, "s");
        assert_eq!(equations_of(&save, "s"), [*written], "{save}");
        assert_eq!(flows_of(&back, "s"), flows_of(&project, "s"), "{save}");
    }
}

#[test]
fn a_stock_saved_by_element_names_each_elements_flow() {
    // Each element has its own initial value, so each has an equation; one
    // over two dimensions keeps the name of the one its elements agree on.
    let mut project = project()
        .array_stock("s[a]", "0", &["fa", "fm"], &[], None)
        .array_stock("s2[a, b]", "0", &["fba"], &["fb"], None)
        .build_datamodel();
    let slot = |key: &str, text: &str| (key.to_string(), text.to_string(), None, None);
    for variable in ["s", "s2"] {
        let mut edited = project.models[0].get_variable(variable).unwrap().clone();
        let Variable::Stock(stock) = &mut edited else {
            panic!("{variable} is a stock");
        };
        stock.equation = if variable == "s" {
            simlin_base::datamodel::Equation::Arrayed(
                vec!["a".into()],
                vec![slot("a1", "5"), slot("a2", "6")],
                None,
                false,
            )
        } else {
            let slots = ["a1", "a2"].iter().enumerate().flat_map(|(at, a)| {
                ["b1", "b2", "b3"]
                    .iter()
                    .map(move |b| (format!("{a},{b}"), at.to_string(), None, None))
            });
            simlin_base::datamodel::Equation::Arrayed(
                vec!["a".into(), "b".into()],
                slots.collect(),
                None,
                false,
            )
        };
        let at = project.models[0]
            .variables
            .iter()
            .position(|v| v.get_ident() == variable)
            .unwrap();
        project.models[0].variables.replace(at, edited);
    }
    let (save, back) = check(&project, "s");
    assert_eq!(
        equations_of(&save, "s"),
        [
            "s[a1] = INTEG(fa[a1]+fm[m1], 5)",
            "s[a2] = INTEG(fa[a2]+fm[m2], 6)"
        ]
    );
    assert_eq!(
        equations_of(&save, "s2"),
        [
            "s2[a1,b] = INTEG(fba[b, a1]-fb[b], 0)",
            "s2[a2,b] = INTEG(fba[b, a2]-fb[b], 1)"
        ]
    );
    for stock in ["s", "s2"] {
        assert_eq!(run(&project, stock), run(&back, stock));
        assert_eq!(flows_of(&back, stock), flows_of(&project, stock), "{save}");
    }
}

/// A stock over another dimension of the same elements than its flow, which
/// the engine refuses and Vensim runs (`subscript_switching`), is saved as
/// Vensim writes it.
#[test]
fn a_flow_over_a_twin_of_the_stocks_dimension_is_saved_as_vensim_writes_it() {
    let project = project()
        .array_stock("s[a]", "0", &["ft"], &[], None)
        .build_datamodel();
    let save = saved(&project);
    assert_eq!(equations_of(&save, "s"), ["s[a] = INTEG(ft[a], 0)"]);
}

#[test]
fn an_equation_is_saved_with_the_subscripts_its_names_leave_out() {
    let rows = [
        ("c[a]", "fa * 2", "c[a] = fa[a] * 2"),
        (
            "c[a, b]",
            "fa + fba + fb",
            "c[a,b] = fa[a] + fba[b, a] + fb[b]",
        ),
        ("c[a]", "fm + one", "c[a] = fm[m] + one"),
        ("c[a]", "ft", "c[a] = ft[a]"),
        // An array read whole, along each axis the left does not hold.
        ("c", "SUM(fa) + MEAN(fb)", "c = SUM(fa[a!]) + MEAN(fb[b!])"),
        ("c[a]", "SUM(fba)", "c[a] = SUM(fba[b!, a])"),
        ("c[a]", "ft + SUM(ft)", "c[a] = ft[a] + SUM(ft[t!])"),
        (
            "c[a]",
            "MAX(fb) + MAX(fa, 1)",
            "c[a] = VMAX(fb[b!]) + MAX(fa[a], 1)",
        ),
        ("c[a]", "SUM(ABS(fb) * 2)", "c[a] = SUM(ABS(fb[b!]) * 2)"),
        (
            "c[a]",
            "VECTOR_SORT_ORDER(fa, 1)",
            // As every such call of the corpus is written.
            "c[a] = VECTOR SORT ORDER(fa[a], 1)",
        ),
        // A subscript the equation does write is left as written.
        ("c[a]", "fba[b2, a] + fa[a1]", "c[a] = fba[b2, a] + fa[a1]"),
    ];
    for (target, equation, written) in rows {
        let project = if target == "c" {
            project().aux("c", equation, None)
        } else {
            project().array_aux(target, equation)
        }
        .build_datamodel();
        let (save, _) = check(&project, "c");
        assert_eq!(equations_of(&save, "c"), [written], "{save}");
    }
}

/// Where no subscript says what the engine reads, the name is left as the model
/// writes it, the save says so, and the model reads back as it was. Each row:
/// `c`'s dimensions and equation, an equation of its own for its last element,
/// and the arrays left bare.
#[test]
fn a_name_no_subscript_says_is_left_as_it_is_with_a_warning() {
    type Row = (
        &'static str,
        &'static str,
        Option<&'static str>,
        &'static [&'static str],
    );
    let rows: &[Row] = &[
        // Mapped onto a dimension the left's is a part of, and the left's own
        // mapped onto the array's.
        ("last", "xm", None, &["xm"]),
        ("a", "fn1", None, &["fn1"]),
        // The same as an :EXCEPT: default, and between two parts of a dimension
        // that share an element, which a name would read otherwise.
        ("a", "fn1", Some("1"), &["fn1"]),
        ("younger", "xo", Some("1"), &["xo"]),
        // A call that reads all of an array, where the variable has several
        // equations and so each is of its element.
        ("a", "RANK(fa, 1)", Some("RANK(fa, 1) + 1"), &["fa"]),
        ("a", "VECTOR_ELM_MAP(fa, 0 * fa)", Some("1"), &["fa"]),
        // A smooth is a model of its own, which `a!` cannot be handed to.
        ("m", "MEAN(DELAY1(xam, 2))", None, &["xam"]),
    ];
    for (dims, equation, own, left) in rows {
        let target = format!("c[{dims}]");
        let project = project()
            .named_dimension("whole", &["w1", "w2", "w3"])
            .named_dimension("last", &["w2", "w3"])
            .named_dimension("older", &["adult", "old"])
            .named_dimension_with_mapping("younger", &["young", "adult"], "older")
            .named_dimension_with_mapping("w", &["u1", "u2", "u3"], "whole")
            .array_aux("xm[w]", "w * 11")
            .array_aux("xo[older]", "older * 7")
            .array_aux("xam[a, m]", "a * 10 + m");
        let project = match own {
            None => project.array_aux(&target, equation),
            Some(own) => {
                let last = match *dims {
                    "younger" => "young",
                    _ => "a2",
                };
                project.array_with_default_and_overrides(&target, equation, vec![(last, own)])
            }
        }
        .build_datamodel();
        let (save, _) = check(&project, "c");
        let mut bare = arrayed_names_without_subscripts(&save);
        bare.sort();
        bare.dedup();
        let expected: Vec<String> = left.iter().map(|name| format!("c: {name}")).collect();
        assert_eq!(bare, expected, "{save}");
    }
}

/// An array Vensim has no form of is left as the model writes it, so that the
/// file still opens; and so is a name that is a variable's and its dimension's,
/// which the equation reads as the number of an element.
#[test]
fn a_transposed_array_and_a_dimensions_name_are_left_as_they_are() {
    let of_both = project().array_aux("b[b]", "b * 13");
    for (project, target, equation) in [(project(), "c[a, b]", "fba'"), (of_both, "c[b]", "b * 2")]
    {
        let project = project.array_aux(target, equation).build_datamodel();
        let save = saved(&project);
        let written = format!("{} = {equation}", target.replace(", ", ","));
        assert_eq!(equations_of(&save, "c"), [written]);
        let back = parse_mdl(&save).expect("the save reads");
        if !equation.contains('\'') {
            assert_eq!(values(&project, "c"), values(&back, "c"), "{save}");
        }
    }
}

/// A dimension that is only a size is written as a range of names, and each
/// element is named by its own.
#[test]
fn a_dimension_of_numbers_names_its_elements() {
    let project = TestProject::new("indexed")
        .with_sim_time(0.0, 2.0, 1.0)
        .indexed_dimension("Lane", 2)
        .array_flow("f[Lane]", "Lane * 2", None)
        .array_stock("whole[Lane]", "0", &["f"], &[], None)
        .array_with_ranges("c[Lane]", vec![("1", "f"), ("2", "f + 1")])
        .build_datamodel();
    let save = saved(&project);
    let back = parse_mdl(&save).expect("the save reads");
    assert_eq!(
        equations_of(&save, "whole"),
        ["whole[Lane] = INTEG(f[Lane], 0)"]
    );
    assert_eq!(
        equations_of(&save, "c"),
        ["c[Lane1] = f[Lane1]", "c[Lane2] = f[Lane2] + 1"]
    );
    for name in ["whole", "c"] {
        assert_eq!(values(&project, name), values(&back, name), "{save}");
    }
}

/// A call of a table that is an array is Vensim's call of one element's
/// table, whether the equation names the element or leaves it out.
#[test]
fn a_call_of_an_arrayed_table_is_saved_as_a_call() {
    let source = "A: a1, a2 ~~|\ntbl[a1]((0,0),(2,2)) ~~|\ntbl[a2]((0,0),(2,20)) ~~|\n\
        c[A] = tbl[A](Time) + tbl[a2](1) ~~|\nINITIAL TIME = 0 ~~|\nFINAL TIME = 2 ~~|\n\
        TIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n";
    let mut project = parse_mdl(source).expect("the source reads");
    let written = ["c[A] = tbl[A] ( Time ) + tbl[a2] ( 1 )"];
    let (save, _) = check(&project, "c");
    assert_eq!(equations_of(&save, "c"), written, "{save}");

    let at = project.models[0]
        .variables
        .iter()
        .position(|v| v.get_ident() == "c")
        .unwrap();
    let mut bare = project.models[0].variables[at].clone();
    let Variable::Aux(aux) = &mut bare else {
        panic!("c is an auxiliary");
    };
    aux.equation = simlin_base::datamodel::Equation::ApplyToAll(
        vec!["A".into()],
        "LOOKUP(tbl, TIME) + LOOKUP(tbl[a2], 1)".into(),
    );
    project.models[0].variables.replace(at, bare);
    let (save, _) = check(&project, "c");
    assert_eq!(equations_of(&save, "c"), written, "{save}");
}
