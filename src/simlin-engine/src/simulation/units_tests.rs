// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a host is told of a project's units. The rules of units have their tests
//! in simlin-compiler, and what the other engine says of the corpus is held to
//! it by simlin-tests' `units_side_by_side`.

use simlin_base::datamodel::{self, UnitMap};

use super::Compilation;
use super::units::{UnitReader, check, is_of_units};
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};
use crate::test_common::TestProject;

/// All that is said of a project's units, as `variable[element]: what`; the same
/// whichever way a host asks.
fn told(project: &datamodel::Project) -> Vec<String> {
    let found = check(project);
    let compilation = Compilation::new(project, "main");
    let is_unit = |d: &&Diagnostic| is_of_units(d.category());
    let all = compilation.diagnostics(project).iter();
    let units: Vec<&Diagnostic> = all.filter(is_unit).collect();
    assert_eq!(units, found.iter().collect::<Vec<_>>());
    let one = |d: &Diagnostic| {
        let element = d.element().map(|e| format!("[{e}]")).unwrap_or_default();
        let variable = d.variable.as_deref().unwrap_or_default();
        format!("{variable}{element}: {}", d.reason().unwrap_or_default())
    };
    found.iter().map(one).collect()
}

/// A belt of students with an exit, a leak and a flow into it, its parts' units
/// those of the variables given.
fn belt(units: Option<&str>, is_rate: bool, parts: [&str; 4]) -> datamodel::Project {
    let mut project = TestProject::new("belt").with_time_units("month");
    for (name, units) in ["len", "cap", "limit", "leaks"].iter().zip(parts) {
        project = project.aux_with_units(name, "3", Some(units));
    }
    let flow = |p: TestProject, name| p.flow_with_units(name, "0", Some("person/month"));
    let project = project.stock_with_units(
        "Students",
        "100",
        &["enrolling"],
        &["graduating", "leaving"],
        units,
    );
    let project = ["enrolling", "graduating", "leaving"]
        .into_iter()
        .fold(project, flow);
    let mut project = project.build_datamodel();
    project.models[0].variables.rewrite(|all| {
        for v in all {
            match v {
                datamodel::Variable::Stock(s) => {
                    s.compat.conveyor = Some(datamodel::Conveyor {
                        transit_time: "len".to_string(),
                        capacity: Some("cap * 2".to_string()),
                        inflow_limit: Some("limit".to_string()),
                        // Conditions have no units to have.
                        sample: Some("TIME > 10".to_string()),
                        arrest: Some("cap".to_string()),
                        discrete: false,
                        batch_integrity: false,
                        one_at_a_time: true,
                        exponential_leak: is_rate,
                        ignore_earlier_zone_losses: false,
                        other_options: Vec::new(),
                    });
                }
                datamodel::Variable::Flow(f) if f.ident == "leaving" => {
                    f.compat.leakage = Some(datamodel::Leakage {
                        fraction: Some("leaks".to_string()),
                        integers: false,
                        zone_start: None,
                        zone_end: None,
                    });
                }
                _ => {}
            }
        }
    });
    project
}

/// Each part of a conveyor is held to the units it has to have, and told of the
/// variable that has it; and what is wrong inside a part is told as well.
#[test]
fn the_parts_of_a_conveyor_have_units() {
    let person = Some("person");
    let right = ["month", "person", "person/month", "dmnl"];
    assert_eq!(told(&belt(person, false, right)), [""; 0]);
    let rate = ["month", "person", "person/month", "1/month"];
    assert_eq!(told(&belt(person, true, rate)), [""; 0]);

    let wrong = ["person", "month", "person", "person"];
    let of = |leak: &str| {
        [
            "students: its transit time computes to units 'person', but it should have 'month'",
            "students: its capacity computes to units 'month', but it should have 'person'",
            "students: its inflow limit computes to units 'person', but it should have 'person/month'",
            leak,
        ]
        .map(String::from)
        .to_vec()
    };
    let share = "leaving: its leak fraction computes to units 'person', but it should have 'dmnl'";
    assert_eq!(told(&belt(person, false, wrong)), of(share));
    let rate = "leaving: its leak rate computes to units 'person', but it should have '1/month'";
    assert_eq!(told(&belt(person, true, wrong)), of(rate));

    // Nor does a clock without units take the check away.
    for time in [None, Some(" ".to_string())] {
        let mut project = belt(person, false, wrong);
        project.sim_specs.time_units = time;
        let found = told(&project);
        let transit =
            "students: its transit time computes to units 'person', but it should have 'time'";
        assert!(found.iter().any(|f| f == transit), "{found:?}");
    }

    // One that does not say its units has none to hold a capacity to. How long
    // something rides is a time all the same, and a fraction is none.
    let of_share = of(share);
    assert_eq!(
        told(&belt(None, false, wrong)),
        [&of_share[..1], &of_share[3..]].concat()
    );

    let mut inside = belt(person, false, right);
    inside.models[0].variables.rewrite(|all| {
        for v in all {
            if let datamodel::Variable::Stock(s) = v {
                let conveyor = s.compat.conveyor.as_mut().expect("it is a belt");
                conveyor.capacity = Some("cap + len".to_string());
            }
        }
    });
    assert_eq!(
        told(&inside),
        [
            "students: in its capacity, the terms of a sum should have the same units, but have 'person' and 'month'"
        ]
    );
    // It is in none of the texts that a host shows as the stock's.
    assert_eq!(
        check(&inside)[0].location().map(|l| (l.start, l.end)),
        Some((0, 0))
    );
}

/// A leak whose fraction is its own equation, as Stella writes it: that is no
/// equation of the flow's, which has the units of any other flow.
#[test]
fn a_leaks_equation_is_its_fraction() {
    let leak = |is_rate: bool, equation: &str, units: Option<&str>| {
        let mut project = belt(
            Some("person"),
            is_rate,
            ["month", "person", "person/month", "dmnl"],
        );
        project.models[0].variables.rewrite(|all| {
            for v in all {
                if let datamodel::Variable::Flow(f) = v
                    && f.ident == "leaving"
                {
                    f.compat.leakage.as_mut().expect("it leaks").fraction = None;
                    f.equation = datamodel::Equation::Scalar(equation.to_string());
                    f.units = units.map(String::from);
                }
            }
        });
        let of_leak = |d: &Diagnostic| d.location().map(|l| (l.start, l.end));
        let places: Vec<_> = check(&project).iter().map(of_leak).collect();
        (told(&project), places)
    };
    let flow = Some("person/month");
    for units in [flow, None] {
        assert_eq!(leak(false, "leaks", units).0, [""; 0], "{units:?}");
        assert_eq!(leak(true, "leaks / len", units).0, [""; 0], "{units:?}");
        assert_eq!(
            leak(true, "leaks", units).0,
            ["leaving: its leak rate computes to units 'dmnl', but it should have '1/month'"]
        );
        // A host shows that text, so the place in it is told.
        let inside = leak(false, "leaks * (cap + len)", units);
        assert_eq!(inside.1, [Some((9, 18))]);
        assert_eq!(
            inside.0,
            [
                "leaving: in its leak fraction, the terms of a sum should have the same units, but have 'person' and 'month'"
            ]
        );
    }
    // Its own units are still those of a flow of the stock.
    assert_eq!(
        leak(false, "leaks", Some("month")).0,
        [
            "leaving: this flow has units 'month', but the stock 'students' it fills or drains needs 'person/month'"
        ]
    );
}

/// A module of a library's model is told of as the function it is.
#[test]
fn a_library_module_is_told_of_where_it_is_used() {
    let project = |time: &str| {
        let project = TestProject::new("p")
            .with_time_units("month")
            .aux_with_units("wage", "3", Some("widget"))
            .aux_with_units("over", "2", Some(time))
            .aux_with_units("paid", "smoothed\u{b7}output", Some("widget"));
        let mut project = project.build_datamodel();
        let connect = |src: &str, dst: &str| datamodel::ModuleReference {
            src: src.to_string(),
            dst: format!("smoothed\u{b7}{dst}"),
        };
        project.models[0]
            .variables
            .push(datamodel::Variable::Module(datamodel::Module {
                ident: "smoothed".to_string(),
                model_name: "stdlib\u{205a}smth1".to_string(),
                documentation: String::new(),
                units: None,
                references: vec![connect("wage", "input"), connect("over", "delay_time")],
                compat: datamodel::Compat::default(),
                ai_state: None,
                uid: None,
            }));
        project
    };
    assert_eq!(told(&project("month")), [""; 0]);
    let wrong = "smoothed: its input 'delay_time' is given units 'widget', but has 'month'";
    assert_eq!(told(&project("widget")), [wrong]);
}

/// A row has the place, the element and the severity that a host shows it by: a
/// text that is no units is an error, and units that disagree are a warning.
#[test]
fn a_row_says_where_it_is_and_how_bad() {
    let project = TestProject::new("p")
        .named_dimension("D", &["North", "South"])
        .aux_with_units("a", "1", Some("widget"))
        .aux_with_units("Bad Text", "1", Some("widget//year"))
        .array_with_ranges_direct(
            "x",
            vec!["D".to_string()],
            vec![("North", "2 * a"), ("South", "1 + 2 * (a + TIME)")],
            Some("widget"),
        );
    let mut project = project.build_datamodel();
    project.units.push(datamodel::Unit {
        name: "km".to_string(),
        equation: Some("1000*m".to_string()),
        disabled: false,
        aliases: vec![],
    });
    assert_eq!(
        told(&project),
        [
            ": the only number units can have is 1, unless it is an exponent (in the declaration of unit 'km': '1000*m')",
            "bad_text: this is not the name of a unit (in units 'widget//year')",
            "x[south]: the terms of a sum should have the same units, but have 'widget' and 'month'",
        ]
    );
    let rows = check(&project);
    let at = |d: &Diagnostic| d.location().map(|l| (l.start, l.end));
    let how: Vec<_> = rows.iter().map(|d| (d.severity, at(d))).collect();
    assert_eq!(
        how,
        [
            (DiagnosticSeverity::Error, Some((0, 0))),
            (DiagnosticSeverity::Error, Some((7, 8))),
            (DiagnosticSeverity::Warning, Some((9, 17))),
        ]
    );

    // The text of an initial equation is not the one that a host shows.
    let mut project = TestProject::new("p")
        .aux_with_units("a", "1", Some("widget"))
        .aux_with_units("x", "a", Some("widget"))
        .build_datamodel();
    project.models[0].variables.rewrite(|all| {
        if let datamodel::Variable::Aux(x) = &mut all[1] {
            x.compat.active_initial = Some("a * a".to_string());
        }
    });
    let wrong = "x: in its initial equation, the equation computes to units 'widget^2', but the variable's specified units are 'widget'";
    assert_eq!(told(&project), [wrong]);
    assert_eq!(
        check(&project)[0].location().map(|l| (l.start, l.end)),
        Some((0, 0))
    );
}

#[test]
fn units_are_read_by_what_a_project_declares() {
    let project = TestProject::new("p")
        .with_time_units("yr")
        .unit("tons", Some("Mg"))
        .build_datamodel();
    let reader = UnitReader::new(&project);
    let unit = |powers: &[(&str, i32)]| -> UnitMap {
        powers.iter().map(|&(n, e)| (n.to_string(), e)).collect()
    };
    let rows = [
        ("tons/Year^2", Some(unit(&[("mg", 1), ("year", -2)]))),
        ("dmnl", Some(unit(&[]))),
        (" ", None),
        ("tons//", None),
    ];
    for (text, wanted) in rows {
        assert_eq!(reader.read(text), wanted, "{text}");
    }
    assert_eq!(reader.time(), unit(&[("year", 1)]));
    assert_eq!(reader.named("tons"), unit(&[("mg", 1)]));
    // A name that a text cannot have without quotes is a name.
    assert_eq!(reader.named("a-b"), unit(&[("a-b", 1)]));
}
