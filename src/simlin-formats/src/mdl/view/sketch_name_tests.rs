// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A sketch names each variable it draws as the equations do, and the diagram
//! it opens as names the variable as the engine knows it, whatever the name.

use std::collections::HashSet;

use simlin_base::canonicalize;
use simlin_base::datamodel::{Project, View, ViewElement};

use crate::mdl::builtins::to_lower_space;
use crate::mdl::convert::variable_ident;
use crate::mdl::lexer::{RawLexer, RawToken};
use crate::mdl::{parse_mdl, project_to_mdl};

/// The names the sketch of `source` draws, as the file spells them, by the
/// equation lexer: a type 10 record is `10,uid,name,x,y,...`.
fn sketched(source: &str) -> Vec<String> {
    let start = source.find("\\\\\\---///").unwrap_or(source.len());
    source[start..]
        .lines()
        .filter_map(|line| {
            line.strip_prefix("10,")?
                .split_once(',')
                .map(|(_, rest)| rest)
        })
        .map(|record| match RawLexer::new(record).next() {
            Some(Ok((_, RawToken::Symbol(name), _))) if name.starts_with('"') => name.into_owned(),
            _ => record.split(',').next().unwrap_or_default().to_string(),
        })
        .collect()
}

/// The names the project's diagram draws, as the engine reads them.
fn drawn(project: &Project) -> HashSet<String> {
    project.models[0]
        .views
        .iter()
        .flat_map(|View::StockFlow(view)| view.elements.iter())
        .filter_map(ViewElement::get_name)
        .map(|name| canonicalize(name).into_owned())
        .collect()
}

/// What is wrong with the names of the diagram `source` opens as: an element
/// that names no variable, or a variable the sketch draws and it does not.
fn misnamed(source: &str, project: &Project) -> Vec<String> {
    let declared: HashSet<String> = project.models[0]
        .variables
        .iter()
        .map(|var| canonicalize(var.get_ident()).into_owned())
        .collect();
    let drawn = drawn(project);
    let mut wrong: Vec<String> = drawn
        .difference(&declared)
        .map(|name| format!("the element {name} names no variable"))
        .collect();
    for name in sketched(source) {
        let ident = canonicalize(&variable_ident(&name)).into_owned();
        if declared.contains(&ident) && !drawn.contains(&ident) {
            wrong.push(format!("{name} is not drawn"));
        }
    }
    wrong.sort();
    wrong.dedup();
    wrong
}

/// Every corpus `.mdl` that opens, and the save of each: the sketch of a save
/// names the variables the file's did.
#[test]
#[ignore = "opens and saves every corpus .mdl; run under the gates profile"]
fn every_corpus_sketch_names_its_variables() {
    let mut wrong = Vec::new();
    let mut names = 0;
    for path in crate::mdl::save_roundtrip_tests::corpus() {
        let bytes = std::fs::read(format!("../../{path}")).expect("a corpus file");
        let source = String::from_utf8_lossy(&bytes);
        let Ok(project) = parse_mdl(&source) else {
            continue;
        };
        names += drawn(&project).len();
        wrong.extend(
            misnamed(&source, &project)
                .into_iter()
                .map(|w| format!("{path}: {w}")),
        );
        let Ok(save) = project_to_mdl(&project) else {
            continue;
        };
        let spelled = |source: &str| -> HashSet<String> {
            sketched(source)
                .iter()
                .map(|name| to_lower_space(name))
                .collect()
        };
        let kept: HashSet<String> = drawn(&project);
        let (was, is) = (spelled(&source), spelled(&save));
        for name in was.difference(&is) {
            if kept.contains(canonicalize(&variable_ident(name)).as_ref()) {
                wrong.push(format!("{path}: the save does not draw {name}"));
            }
        }
        for name in is.difference(&was) {
            wrong.push(format!(
                "{path}: the save draws {name}, which the file does not"
            ));
        }
    }
    assert!(names > 4_000, "only {names} names");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each name as Vensim writes it, in an equation and in a sketch record alike.
const NAMES: &[&str] = &[
    "Plain name",
    "Bob's rate",
    "Café",
    "\"a, b - (c)\"",
    "\"1995€/$\"",
    "\"Two \\n lines\"",
    "\"back \\ slash\"",
    // Without its quotes the engine reads a period as the mark between a
    // module and its variable.
    "\"Goal 1.5 for Temperature\"",
    "\"Café 1.5 (x)\"",
    "\"say \\\"hi, all\\\" 1.5 times\"",
];

#[test]
fn a_sketch_names_its_variables_whatever_their_names() {
    for name in NAMES {
        // A stock and its flow, each of the name, and an auxiliary.
        for (equations, records) in [
            (
                format!("{name} = 1 ~~|\n"),
                format!("10,1,{name},100,100,40,20,8,3,0,0,0,0,0,0\n"),
            ),
            (
                format!("{name} = INTEG(in, 1) ~~|\nin = 1 ~~|\n"),
                format!(
                    "10,1,{name},300,100,40,20,3,3,0,0,0,0,0,0\n12,2,48,100,100,10,8,0,3,0,0,-1,0,0,0\n\
                     1,3,5,1,4,0,0,22,0,0,0,-1--1--1,,1|(250,100)|\n\
                     1,4,5,2,100,0,0,22,0,0,0,-1--1--1,,1|(150,100)|\n\
                     11,5,48,200,100,6,8,34,3,0,0,1,0,0,0\n10,6,in,200,120,40,20,40,3,0,0,-1,0,0,0\n"
                ),
            ),
            (
                format!("Level = INTEG({name}, 1) ~~|\n{name} = 1 ~~|\n"),
                format!(
                    "10,1,Level,300,100,40,20,3,3,0,0,0,0,0,0\n12,2,48,100,100,10,8,0,3,0,0,-1,0,0,0\n\
                     1,3,5,1,4,0,0,22,0,0,0,-1--1--1,,1|(250,100)|\n\
                     1,4,5,2,100,0,0,22,0,0,0,-1--1--1,,1|(150,100)|\n\
                     11,5,48,200,100,6,8,34,3,0,0,1,0,0,0\n10,6,{name},200,120,40,20,40,3,0,0,-1,0,0,0\n"
                ),
            ),
        ] {
            let source = format!(
                "{{UTF-8}}\n{equations}\\\\\\---/// Sketch information - do not modify anything except names\n\
                 V300  Do not put anything below this section - it will be ignored\n*View 1\n\
                 $192-192-192,0,Arial|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|96,96,100,0\n\
                 {records}///---\\\\\\\n"
            );
            let project = parse_mdl(&source).unwrap_or_else(|err| panic!("{source}\n{err}"));
            assert_eq!(
                misnamed(&source, &project),
                Vec::<String>::new(),
                "{source}"
            );

            // The save spells the name as the file did, in both places.
            let save = project_to_mdl(&project).expect("it saves");
            assert!(
                sketched(&save).contains(&name.to_string()),
                "{name}:\n{save}"
            );
            let defined = save.lines().any(|line| {
                line.strip_prefix(name)
                    .is_some_and(|rest| rest.trim_start().starts_with('='))
            });
            assert!(defined, "{name}:\n{save}");
        }
    }
}
