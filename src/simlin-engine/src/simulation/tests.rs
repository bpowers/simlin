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
    let on_bytecode = |overlay| {
        let mut db = SimlinDb::default();
        let source = db.sync(&ordinary);
        let simulation = Simulation::compile(&mut db, source, &ordinary, "main", overlay);
        simulation.expect("it compiles").bytecode().is_some()
    };
    assert!(!on_bytecode(LtmOverlay::Off));
    assert!(on_bytecode(LtmOverlay::On));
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
