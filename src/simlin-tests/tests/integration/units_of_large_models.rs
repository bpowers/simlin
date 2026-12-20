// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The units of the two large models there are, C-LEARN and World3: nothing is
//! wrong with them, and one that is made wrong is found. Every corpus model has
//! wrong ones too, to see that each kind of equation there is can be told of.
//!
//! Between them they have a time that is spelled two ways and declared to be
//! one, macros whose units are those of what they are given, delays whose time
//! has other units than what is delayed, and numbers that say nothing of theirs.

use simlin_base::canonicalize;
use simlin_base::datamodel::Project;
use simlin_engine::db::Diagnostic;
use simlin_engine::simulation::units::check;

use crate::test_helpers::corpus;
use crate::two_engines::open;

const C_LEARN: &str = "test/xmutil_test_models/C-LEARN v77 for Vensim.mdl";
const WORLD3: &str = "test/metasd/WRLD3-03/wrld3-03.mdl";

/// The project with other units for its `nth` variable that says what they are,
/// and that variable's name; none where there are not so many.
pub fn with_other_units(whole: &Project, nth: usize) -> Option<(Project, String)> {
    let is_some = |units: Option<&String>| units.is_some_and(|u| !u.trim().is_empty());
    let mut variables = whole.models[0].variables.iter();
    let one = variables
        .clone()
        .filter(|v| is_some(v.get_units()))
        .nth(nth)?;
    let (name, units) = (one.get_ident().to_string(), one.get_units()?.clone());
    let at = variables.position(|v| v.get_ident() == name)?;
    let mut project = whole.clone();
    project.models[0]
        .variables
        .rewrite(|all| all[at].set_units(&format!("({units})*zorkmid")));
    Some((project, name))
}

/// The names of the variables that something is said of.
pub fn told_of(project: &Project) -> Vec<String> {
    let rows = check(project).into_iter();
    let name = |v: String| canonicalize(&v).into_owned();
    rows.filter_map(|d| d.variable.map(name)).collect()
}

/// Whether what is said has to do with a variable: it is of it, or of one whose
/// equation or flows have its name.
fn is_near(project: &Project, name: &str, told: &[String]) -> bool {
    let name = canonicalize(name).into_owned();
    let reads = |v: &String| {
        let variable = project.models[0].get_variable(v);
        variable.is_some_and(|v| {
            let text = canonicalize(&format!("{v:?}")).into_owned();
            text.contains(&name)
        })
    };
    let is_flow_of = |v: &String| {
        let stock = project.models[0].get_variable(&name);
        stock.is_some_and(|s| canonicalize(&format!("{s:?}")).contains(&v[..]))
    };
    told.iter().any(|v| *v == name || reads(v) || is_flow_of(v))
}

/// How many of a model's units can each be made wrong, and for how many of those
/// something is said.
fn noticed(path: &str, every: usize) -> (usize, usize) {
    let whole = open(path).expect("the model opens");
    assert_eq!(check(&whole), [], "{path}");
    let (mut tried, mut found) = (0, 0);
    while let Some((project, name)) = with_other_units(&whole, tried * every) {
        let told = told_of(&project);
        assert!(
            told.is_empty() || is_near(&project, &name, &told),
            "{path}: {name} is wrong, and not {told:?}"
        );
        found += usize::from(!told.is_empty());
        tried += 1;
    }
    (tried, found)
}

#[test]
fn the_large_models_have_nothing_wrong_with_their_units() {
    let clearn = noticed(C_LEARN, 300);
    assert!(clearn.0 == 3 && clearn.1 >= 2, "{clearn:?}");
    let world3 = noticed(WORLD3, 60);
    assert!(world3.0 == 6 && world3.1 >= 5, "{world3:?}");
}

/// What is not noticed is what nothing is held to: a number that is read by no
/// equation with units, or as the input of a table alone.
#[test]
#[ignore = "a thousand checks of large models; run under the gates profile"]
fn a_wrong_unit_in_a_large_model_is_noticed() {
    let (clearn, world3) = (noticed(C_LEARN, 1), noticed(WORLD3, 1));
    println!("C-LEARN {clearn:?}, World3 {world3:?}");
    assert!(clearn.1 * 100 >= clearn.0 * 92, "{clearn:?}");
    assert!(world3.1 * 100 >= world3.0 * 94, "{world3:?}");
}

#[test]
#[ignore = "every corpus model with other units; run under the gates profile"]
fn a_wrong_unit_in_any_model_is_put_into_words() {
    let mut told = 0;
    for path in corpus() {
        let Some(whole) = open(&path).filter(|p| !p.models.is_empty()) else {
            continue;
        };
        for nth in 0..50 {
            let Some((project, _)) = with_other_units(&whole, nth) else {
                break;
            };
            let rows = check(&project);
            // A unit that stands in for one that is not known has no name.
            let is_whole = |d: &Diagnostic| d.reason().is_some_and(|r| !r.contains('?'));
            assert!(rows.iter().all(is_whole), "{path}: {rows:?}");
            told += usize::from(!rows.is_empty());
        }
    }
    assert!(told > 1_000, "{told}");
}
