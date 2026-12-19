// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which engine runs a model, and that the two mean one thing by a name. That
//! they agree on what a run gives is held over the corpus (simlin-tests'
//! `two_engines`).

use proptest::prelude::*;
use simlin_base::canonicalize;
use simlin_base::lexer::{Lexer, LexerType, Token};

use super::*;
use crate::test_common::TestProject;

/// Each thing the VM runs a model for, alone, in the model that is run and in
/// another: no other model comes to it.
#[test]
fn the_vm_runs_conveyors_queues_and_loops_and_nothing_else() {
    use datamodel::Variable::{Flow, Stock};
    let ordinary = TestProject::new("p")
        .stock("s", "1", &["f"], &[], None)
        .flow("f", "s * 0.1", None)
        .build_datamodel();
    type Mark = fn(&mut datamodel::Variable);
    let marks: [(&str, Mark); 3] = [
        ("conveyor", |v| {
            if let Stock(s) = v {
                s.compat.conveyor = Some(datamodel::Conveyor {
                    transit_time: "2".to_string(),
                    capacity: None,
                    inflow_limit: None,
                    sample: None,
                    arrest: None,
                    discrete: false,
                    batch_integrity: false,
                    one_at_a_time: true,
                    exponential_leak: false,
                    ignore_earlier_zone_losses: false,
                });
            }
        }),
        ("queue", |v| {
            if let Stock(s) = v {
                s.compat.queue = Some(datamodel::Queue {});
            }
        }),
        ("overflow", |v| {
            if let Flow(f) = v {
                f.compat.overflow = true;
            }
        }),
    ];
    assert!(!runs_on_bytecode(&ordinary, LtmOverlay::Off));
    assert!(runs_on_bytecode(&ordinary, LtmOverlay::On));
    for (what, mark) in marks {
        for model in ["main", "other"] {
            let mut project = ordinary.clone();
            let mut marked = project.models[0].clone();
            marked.name = model.to_string();
            marked
                .variables
                .rewrite(|all| all.iter_mut().for_each(mark));
            if model == "main" {
                project.models[0] = marked;
            } else {
                project.models.push(marked);
            }
            assert!(
                runs_on_bytecode(&project, LtmOverlay::Off),
                "{what} in {model}"
            );
        }
    }
    let alone = Simulation::compile(&ordinary, "main").expect("it compiles");
    assert!(alone.bytecode().is_none());
    let mut db = SimlinDb::default();
    let source = db.sync(&ordinary);
    let with_loops = Simulation::with_loops(&mut db, source, &ordinary, "main");
    assert!(with_loops.expect("it compiles").bytecode().is_some());
}

/// A module with one connection.
fn module(model: &str, name: &str, src: &str, dst: &str) -> datamodel::Variable {
    datamodel::Variable::Module(datamodel::Module {
        ident: name.to_string(),
        model_name: model.to_string(),
        documentation: String::new(),
        units: None,
        references: vec![datamodel::ModuleReference {
            src: src.to_string(),
            dst: dst.to_string(),
        }],
        compat: datamodel::Compat::default(),
        ai_state: None,
        uid: None,
    })
}

/// What every host shows for a project, each as its severity, its code and
/// whose it is, and why there is no run of it if there is none.
fn said(project: &datamodel::Project) -> (Vec<String>, Option<String>) {
    let compilation = Compilation::new(project, "main");
    let all = compilation.diagnostics(project);
    if project.default_model().is_some_and(|m| m.name == "main") {
        assert_eq!(all, diagnostics(project));
    }
    let one = |d: &Diagnostic| {
        let whose = d.variable.as_deref().unwrap_or_default();
        format!("{:?} {} {}.{whose}", d.severity, d.code(), d.model)
    };
    let refused = compilation.simulation().err().map(|e| e.to_string());
    (all.iter().map(one).collect(), refused)
}

/// A model that runs with a value that is no number says so, also where the
/// bytecode compiler refuses the variable and has nothing to say of it.
#[test]
fn a_read_past_the_end_is_told_of_every_variable() {
    let model = |equation: &str| {
        let project = TestProject::new("p")
            .named_dimension("A", &["a1", "a2"])
            .named_dimension("R", &["r1", "r2"])
            .array_aux("m[A]", "1")
            .array_aux("n[A,R]", "1")
            .array_aux("k[R]", "1")
            .array_aux("y[A]", equation);
        said(&project.build_datamodel())
    };
    for equation in [
        "m[A + 1]",
        "m[A + 1] + DELAY(TIME, 1)",
        "SUM(n[A - 1, *] + 0 * k[*])",
    ] {
        let told = vec!["Warning subscript_out_of_range main.y".to_string()];
        assert_eq!(model(equation), (told, None), "{equation}");
    }
}

/// A connection to no port of a module's model is a warning, and the model runs
/// without it (GH #1053); so is a table that is not one an error that stops
/// only a model that uses it.
#[test]
fn what_nothing_uses_stops_no_model() {
    let connected = |dst: &str| {
        let mut project = TestProject::new("p").aux("k", "5", None).build_datamodel();
        let mut sub = TestProject::new("sub")
            .aux("p", "2", None)
            .build_datamodel();
        sub.models[0].name = "sub".to_string();
        project.models.push(sub.models.remove(0));
        project.models[0]
            .variables
            .push(module("sub", "m", "k", dst));
        project
    };
    let value = |project: &datamodel::Project| {
        let results = crate::test_common::run_as_a_host_does(project, "main").expect("it runs");
        crate::test_common::collect_results(&results)["m\u{b7}p"][0]
    };
    assert_eq!(said(&connected("m\u{b7}p")), (vec![], None));
    assert_eq!(value(&connected("m\u{b7}p")), 5.0);
    for dst in ["m\u{b7}nosuch", "p", "other\u{b7}p"] {
        let told = vec!["Warning bad_module_input_dst main.m".to_string()];
        assert_eq!(said(&connected(dst)), (told, None), "{dst}");
        assert_eq!(value(&connected(dst)), 2.0, "{dst}");
    }

    // Nor does an input's own equation where something is connected to it.
    let mut own = connected("m\u{b7}p");
    let slip = |all: &mut Vec<datamodel::Variable>| all[0].set_scalar_equation("2 +");
    own.models[1].variables.rewrite(slip);
    let told = vec!["Error unrecognized_eof sub.p".to_string()];
    assert_eq!(said(&own), (told, None));

    let table = |equation: &str| {
        let falling = datamodel::GraphicalFunction {
            kind: datamodel::GraphicalFunctionKind::Continuous,
            x_points: Some(vec![2.0, 1.0]),
            y_points: vec![0.0, 1.0],
            x_scale: datamodel::GraphicalFunctionScale { min: 1.0, max: 2.0 },
            y_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
        };
        let project = TestProject::new("p")
            .aux_with_gf("t", "0 + 0", falling)
            .aux("x", equation, None);
        said(&project.build_datamodel())
    };
    let told = vec!["Error bad_table main.t".to_string()];
    assert_eq!(table("1"), (told.clone(), None));
    let (found, refused) = table("LOOKUP(t, 1)");
    assert_eq!(found, told);
    assert!(refused.is_some());
}

/// Where in a text a fault is, is said of the equation that a host shows: what
/// is wrong with an initial one says so in words, and which text of an array it
/// is in, by the element.
#[test]
fn a_fault_has_its_place_in_the_text_that_is_shown() {
    let mut project = TestProject::new("p")
        .named_dimension("D", &["d1", "d2"])
        .aux("x", "1 + nosuch", None)
        .array_with_ranges("a[D]", vec![("d1", "1"), ("d2", "2 * nosuch")])
        .build_datamodel();
    let place = |project: &datamodel::Project, name: &str| {
        let all = diagnostics(project);
        let mut own = all.iter().filter(|d| d.variable.as_deref() == Some(name));
        let d = own.next().unwrap_or_else(|| panic!("{name}: {all:?}"));
        assert!(own.next().is_none(), "{all:?}");
        let at = d
            .location()
            .map(|l| (l.start, l.end))
            .filter(|l| *l != (0, 0));
        let element = d.element().map(str::to_string);
        (at, element, d.reason().unwrap_or_default().to_string())
    };
    let why = "there is no variable named 'nosuch'";
    assert_eq!(place(&project, "x"), (Some((4, 10)), None, why.into()));
    let of_d2 = (Some((4, 10)), Some("d2".to_string()), why.into());
    assert_eq!(place(&project, "a"), of_d2);

    let Some(datamodel::Variable::Aux(x)) = project.models[0].get_variable_mut("x") else {
        unreachable!("x is an auxiliary");
    };
    x.equation = datamodel::Equation::Scalar("1".to_string());
    x.compat.active_initial = Some("nosuch".to_string());
    let said = format!("in its initial equation, {why}");
    assert_eq!(place(&project, "x"), (None, None, said));
}

/// An equation that stops too soon is told of at the last thing that is written,
/// which a host can underline, whatever space and comments come after.
#[test]
fn an_equation_that_ends_too_soon_is_underlined() {
    for text in ["1 +", "1 + ", "1 +\n", "1 + {soon}"] {
        let project = TestProject::new("p").aux("x", text, None);
        let all = diagnostics(&project.build_datamodel());
        let at = all[0].location().map(|l| (l.start, l.end));
        assert_eq!(
            (all.len(), all[0].code(), at),
            (1, ErrorCode::UnrecognizedEof, Some((2, 3))),
            "{text:?}"
        );
    }
}

/// An equation that is still to be written is told of, but not that of an input
/// that a module gives its value.
#[test]
fn an_equation_still_to_be_written_is_told_of() {
    let mut project = TestProject::new("p")
        .aux("x", "NaN", None)
        .aux("port", "NaN", None)
        .build_datamodel();
    let Some(datamodel::Variable::Aux(port)) = project.models[0].get_variable_mut("port") else {
        unreachable!("port is an auxiliary");
    };
    port.compat.can_be_module_input = true;
    let told = vec!["Warning unfilled_equation main.x".to_string()];
    assert_eq!(said(&project), (told, None));
}

/// What is wrong with the project itself is said as what is wrong with a
/// variable is, beside what is said of the variables; and the run's error is a
/// summary that names nothing that is right.
#[test]
fn a_refusal_says_what_is_wrong_and_nothing_else() {
    let ordinary = |z: &str| {
        let project = TestProject::new("p").named_dimension("Region", &["north", "south"]);
        let project = project.array_aux("a[Region]", "1").aux("z", z, None);
        project.build_datamodel()
    };
    let twice = |mut project: datamodel::Project| {
        let mut other = project.dimensions[0].clone();
        other.name = "region".to_string();
        project.dimensions.push(other);
        project
    };
    let dimension = "Error duplicate_variable .";
    assert_eq!(
        said(&twice(ordinary("1"))),
        (
            vec![dimension.to_string()],
            Some(
                "two dimensions have one name: 'Region' and 'region' differ only in capitals, \
                 spaces or underscores"
                    .to_string()
            )
        )
    );
    let (found, _) = said(&twice(ordinary("nosuch")));
    assert_eq!(found, [dimension, "Error unknown_dependency main.z"]);

    let mut models = ordinary("1");
    models.models.push(models.models[0].clone());
    models.models[1].name = "Main".to_string();
    let (found, refused) = said(&models);
    assert_eq!(found, ["Error duplicate_variable ."]);
    assert!(
        refused
            .unwrap()
            .contains("two models have one name: 'main' and 'Main'")
    );

    let mut unnamed = ordinary("1");
    unnamed.models[0].name = "other".to_string();
    assert_eq!(
        said(&unnamed),
        (
            vec!["Error bad_model_name .".to_string()],
            Some("there is no model named 'main'".to_string())
        )
    );

    // A part of a dimension that is not there any more.
    let project = TestProject::new("p")
        .named_dimension("Region", &["north", "south"])
        .array_aux("a[Region]", "1")
        .aux("z", "SUM(a[*:Gone])", None);
    let (found, refused) = said(&project.build_datamodel());
    assert_eq!(found, ["Error bad_dimension_name main.z"]);
    assert!(
        refused
            .unwrap()
            .contains("there is no dimension named 'gone'")
    );

    // Every one is named, the first few with what is wrong.
    let mut project = TestProject::new("p").aux("fine", "1", None);
    for name in ["a", "b", "c", "e", "f"] {
        project = project.aux(name, "nosuch", None);
    }
    let (_, refused) = said(&project.build_datamodel());
    let refused = refused.unwrap();
    let of = |name| format!("{name}: there is no variable named 'nosuch'; ");
    let first: String = ["a", "b", "c"].map(of).concat();
    assert_eq!(refused, first + "and also in e, f");

    // Once, however many of its elements are wrong.
    let mut project = TestProject::new("p").named_dimension("D", &["i", "j", "k", "l"]);
    for name in ["a", "b", "c", "e"] {
        let each = ["i", "j", "k", "l"].map(|at| (at, "nosuch"));
        project = project.array_with_ranges(&format!("{name}[D]"), each.to_vec());
    }
    let (_, refused) = said(&project.build_datamodel());
    let first: String = ["a", "b", "c"].map(of).concat();
    assert_eq!(refused.unwrap(), first + "and also in e");

    // One in another model, by which that is.
    let mut project = TestProject::new("p").build_datamodel();
    let mut sub = TestProject::new("s")
        .aux("z", "nosuch", None)
        .build_datamodel();
    sub.models[0].name = "Sub".to_string();
    project.models.push(sub.models.remove(0));
    project.models[0].variables.push(module("Sub", "m", "", ""));
    let (_, refused) = said(&project);
    let why = "z in the model 'Sub': there is no variable named 'nosuch'";
    assert_eq!(refused.as_deref(), Some(why));

    // The bytecode compiler has no `DELAY`, and would name `d`.
    let project = TestProject::new("p")
        .aux("d", "DELAY(TIME, 1)", None)
        .aux("z", "nosuch", None);
    let (found, refused) = said(&project.build_datamodel());
    assert_eq!(found, ["Error unknown_dependency main.z"]);
    let refused = refused.unwrap();
    assert!(
        refused.contains("z: there is no variable named 'nosuch'"),
        "{refused}"
    );
    assert!(
        !refused.contains("d:") && !refused.contains("d,"),
        "{refused}"
    );
}

/// What is refused is refused whatever is asked of it: a run, a run with its
/// loops, or the bytecode that WebAssembly is made of. The bytecode compiler
/// alone would read `x[A]` here by place.
#[test]
fn what_is_refused_is_refused_with_its_loops() {
    let project = TestProject::new("p")
        .named_dimension("A", &["a1", "a2"])
        .named_dimension("B", &["b1", "b2"])
        .array_aux("x[A]", "A * 10")
        .array_aux("y[B]", "x[A]")
        .build_datamodel();
    let mut db = SimlinDb::default();
    let source = db.sync(&project);
    let mut refused = vec![
        Simulation::compile(&project, "main").err(),
        Simulation::with_loops(&mut db, source, &project, "main").err(),
    ];
    for overlay in [LtmOverlay::Off, LtmOverlay::On] {
        refused.push(bytecode(&mut db, source, &project, "main", overlay).err());
    }
    let why = "y: the equation is not over the dimension 'a'";
    for (k, error) in refused.iter().enumerate() {
        let error = error.as_ref().map(|e| (e.code, e.reason()));
        assert_eq!(error, Some((ErrorCode::NotSimulatable, why)), "{k}");
    }
}

/// A graphical function with no points yet leaves a variable its equation, for
/// all of an array or for an element; and to look something up in it is an
/// error.
#[test]
fn a_table_with_no_points_leaves_the_equation() {
    let of = |y: &[f64]| datamodel::GraphicalFunction {
        kind: datamodel::GraphicalFunctionKind::Continuous,
        x_points: None,
        y_points: y.to_vec(),
        x_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
        y_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
    };
    let element = |name: &str, y: &[f64]| (name.to_string(), "2".to_string(), None, Some(of(y)));
    let mut project = TestProject::new("p")
        .named_dimension("D", &["d1", "d2"])
        .aux_with_gf("x", "7", of(&[]))
        .aux_with_gf("t", "", of(&[]))
        .array_aux("a[D]", "0")
        .build_datamodel();
    project.models[0].variables.rewrite(|all| {
        let elements = vec![element("d1", &[]), element("d2", &[5.0, 6.0])];
        let equation = datamodel::Equation::Arrayed(vec!["D".to_string()], elements, None, false);
        let Some(datamodel::Variable::Aux(a)) = all.last_mut() else {
            unreachable!("the array is last")
        };
        a.equation = equation;
    });
    assert_eq!(said(&project), (vec![], None));
    let run = crate::test_common::run_as_a_host_does(&project, "main").expect("it runs");
    let values = crate::test_common::collect_results(&run);
    let first = |name: &str| values[name][0];
    assert_eq!(
        [first("x"), first("a[d1]"), first("a[d2]")],
        [7.0, 2.0, 6.0]
    );

    let used = TestProject::new("p")
        .aux_with_gf("t", "", of(&[]))
        .aux("y", "LOOKUP(t, 1)", None);
    let (found, refused) = said(&used.build_datamodel());
    assert_eq!(found, ["Error bad_table main.y"]);
    assert!(refused.unwrap().contains("'t' has no points to look up in"));
}

/// Every value has one name in both engines, however many elements its variable
/// has: an array of one is named as one value is.
#[test]
fn an_array_of_one_element_is_named_as_a_value() {
    let project = TestProject::new("p")
        .named_dimension("One", &["north"])
        .indexed_dimension("First", 1)
        .named_dimension("Two", &["r1", "r2"])
        .array_aux("a[One]", "1")
        .array_aux("b[One,First]", "2")
        .array_aux("c[One,Two]", "3")
        .aux("d", "a[north] + SUM(a[*])", None);
    let project = project.build_datamodel();
    let host = crate::test_common::run_as_a_host_does(&project, "main").expect("it runs");
    let mut names: Vec<&str> = host.offsets.keys().map(|k| k.as_str()).collect();
    names.retain(|n| n.starts_with(['a', 'b', 'c']));
    names.sort();
    assert_eq!(names, ["a", "b", "c[north,r1]", "c[north,r2]"]);
}

/// The names of the values of a model with a variable of this name.
///
/// What is a name, and which names are one, is decided twice: by simlin-base for
/// the editor and the bytecode, and by simlin-compiler for its runs. The two
/// tests below hold them together.
fn compiled(variable: &str) -> Vec<String> {
    let mut project = TestProject::new("names")
        .aux("x", "1", None)
        .build_datamodel();
    project.models[0]
        .variables
        .rewrite(|all| all[0].set_ident(variable.to_string()));
    let compiled = simlin_compiler::compile(&project::project(&project, "main"));
    let values = compiled.map(|c| c.values()).unwrap_or_default();
    values.into_iter().map(|(name, _)| name).collect()
}

/// The pieces that each rule of a canonical name is about: quotes, periods and
/// the marks for them, backslashes, spaces, and letters whose small form
/// depends on what is beside them or is more than one letter.
const PIECES: &[&str] = &[
    "a", "Z", "_", "0", ".", " ", "\t", "\n", "\r", "\\", "\\n", "\"", "\u{b7}", "\u{2024}",
    "\u{a0}", "\u{2003}", "\u{3a3}", "\u{3c3}", "\u{3c2}", "\u{c9}", "e\u{301}", "\u{1c5}",
    "\u{130}",
];

proptest! {
    #[test]
    fn a_name_has_one_canonical_form(
        pieces in proptest::collection::vec(proptest::sample::select(PIECES), 1..12)
    ) {
        let name: String = pieces.concat();
        let canonical = canonicalize(&name).into_owned();
        // A variable with no name is none.
        prop_assume!(!canonical.is_empty());
        let names = compiled(&name);
        prop_assert!(names.contains(&canonical), "{name:?}: {names:?} without {canonical:?}");
    }
}

/// Every character that can stand in a name without quotes, in a name.
#[test]
fn a_character_is_part_of_a_name_or_is_not() {
    // One of each script and kind, and those that are no letters: a mark that
    // joins two consonants in Hindi, an accent after its letter, a vowel sign
    // in Thai, and the mark between a module and its variable.
    let some = "a_9.\u{b7}\u{e9}\u{301}\u{94d}\u{93f}\u{e31}\u{4e2d}\u{3042}\u{ff3f}\u{203f}\u{2160}$#@!?~\u{2024}\u{205a}\u{20ac}\u{bd}\u{b2}\u{2460}\u{1f600}";
    for c in some.chars() {
        for text in [format!("a{c}b"), c.to_string()] {
            let mut lexer = Lexer::new(&text, LexerType::Equation);
            let whole =
                matches!(lexer.next(), Some(Ok((0, Token::Ident(_), end))) if end == text.len());
            let project = TestProject::new("names")
                .aux("reader", &text, None)
                .build_datamodel();
            // Nothing has the name, and a digit alone is a number.
            let unknown = |f: &simlin_compiler::Finding| {
                f.kind == simlin_compiler::FindingKind::UnknownVariable
            };
            let is_a_name = simlin_compiler::compile(&project::project(&project, "main"))
                .is_err_and(|found| found.iter().all(unknown));
            assert_eq!(is_a_name, whole, "{text:?}");
        }
    }
}
