// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Models no one would draw, laid out and edited: what a layout promises of any
//! model holds of these too.

use std::collections::HashSet;

use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{Rng, SeedableRng};
use simlin_base::common::canonicalize;
use simlin_base::datamodel::{self, StockFlow, Variable, ViewElement};
use simlin_base::project_patch::{ModelOperation, ModelPatch};
use simlin_diagram::flow_geometry::flow_invariant_violations;

use crate::test_support::*;
use crate::{generate_layout, incremental_layout};

/// A model of up to `most` variables, wired at random: flows between any two
/// stocks (a stock and itself, the same two twice) or clouds, auxiliaries that
/// read anything, themselves in a circle included, names of one letter and of
/// many words, and parts that read nothing.
fn random_model(rng: &mut StdRng, most: usize) -> datamodel::Project {
    let words = [
        "a",
        "rate",
        "Bevölkerung",
        "人口",
        "effect of crowding on",
        "\u{e9}migr\u{e9}s",
        "x",
        "averageofaverylongunbrokenword",
    ];
    let mut names: Vec<String> = Vec::new();
    for k in 0..rng.random_range(1..=most) {
        let many = rng.random_range(1..4);
        let name: Vec<&str> = (0..many)
            .map(|_| *words.choose(rng).expect("some word"))
            .collect();
        names.push(format!("{} {k}", name.join(" ")));
    }
    let kinds: Vec<u32> = names.iter().map(|_| rng.random_range(0..10)).collect();
    let idents: Vec<String> = names.iter().map(|n| canonicalize(n).into_owned()).collect();
    let of = |from: u32, to: u32| -> Vec<usize> {
        (0..names.len())
            .filter(|&k| (from..to).contains(&kinds[k]))
            .collect()
    };
    let (stocks, flows) = (of(0, 2), of(2, 5));
    let mut lists: Vec<(Vec<String>, Vec<String>)> = vec![Default::default(); names.len()];
    for &f in &flows {
        // Each end at a stock or, sometimes, at a cloud.
        let end = |rng: &mut StdRng| {
            let at = stocks.choose(rng).copied();
            at.filter(|_| rng.random_range(0..3) > 0)
        };
        if let Some(s) = end(rng) {
            lists[s].1.push(names[f].clone());
        }
        if let Some(s) = end(rng) {
            lists[s].0.push(names[f].clone());
        }
    }
    let variables = (0..names.len())
        .map(|k| {
            let reads: Vec<&str> = (0..rng.random_range(0..4))
                .map(|_| idents.choose(rng).expect("some variable").as_str())
                .collect();
            let eqn = if reads.is_empty() {
                "1".to_string()
            } else {
                reads.join(" + ")
            };
            match kinds[k] {
                0..2 => {
                    let (inflows, outflows) = &lists[k];
                    let refs = |l: &'_ [String]| -> Vec<String> { l.to_vec() };
                    let (i, o) = (refs(inflows), refs(outflows));
                    let i: Vec<&str> = i.iter().map(String::as_str).collect();
                    let o: Vec<&str> = o.iter().map(String::as_str).collect();
                    stock(&names[k], &i, &o)
                }
                2..5 => flow(&names[k], &eqn),
                _ => aux(&names[k], &eqn),
            }
        })
        .collect();
    project(variables)
}

/// What holds of any drawn view: its numbers are numbers, each variable is drawn
/// once, what is referred to is there, and its pipes are sound.
fn assert_sound(view: &StockFlow, project: &datamodel::Project, what: &str) {
    let mut uids = HashSet::new();
    for e in &view.elements {
        assert!(uids.insert(e.get_uid()), "{what}: {} twice", e.get_uid());
    }
    let mut drawn: Vec<String> = Vec::new();
    for e in &view.elements {
        let (x, y) = match e {
            ViewElement::Aux(v) => (v.x, v.y),
            ViewElement::Stock(v) => (v.x, v.y),
            ViewElement::Flow(v) => (v.x, v.y),
            ViewElement::Module(v) => (v.x, v.y),
            ViewElement::Cloud(v) => {
                assert!(uids.contains(&v.flow_uid), "{what}: {v:?}");
                (v.x, v.y)
            }
            ViewElement::Alias(v) => {
                assert!(uids.contains(&v.alias_of_uid), "{what}: {v:?}");
                (v.x, v.y)
            }
            ViewElement::Link(v) => {
                assert!(
                    uids.contains(&v.from_uid) && uids.contains(&v.to_uid),
                    "{what}: {v:?}"
                );
                continue;
            }
            ViewElement::Group(_) => continue,
        };
        assert!(x.is_finite() && y.is_finite(), "{what}: {e:?}");
        if let Some(name) = e.get_name() {
            drawn.push(canonicalize(name).into_owned());
        }
    }
    let mut idents: Vec<String> = project.models[0]
        .variables
        .iter()
        .map(|v| canonicalize(v.get_ident()).into_owned())
        .collect();
    drawn.sort();
    idents.sort();
    assert_eq!(drawn, idents, "{what}");
    assert_eq!(
        flow_invariant_violations(&view.elements.to_vec()),
        Vec::<String>::new(),
        "{what}"
    );
}

/// One more variable read by some that are there, as an edit to `project`.
fn grow(rng: &mut StdRng, project: &mut datamodel::Project, k: usize) -> ModelPatch {
    let model = &mut project.models[0];
    let name = format!("added {k}");
    let mut ops = vec![ModelOperation::UpsertAux(match aux(&name, "1") {
        Variable::Aux(a) => a,
        _ => unreachable!(),
    })];
    model.variables.push(aux(&name, "1"));
    let reader = rng.random_range(0..model.variables.len() - 1);
    model.variables.rewrite(|vars| {
        if let Variable::Aux(a) = &mut vars[reader] {
            a.equation = datamodel::Equation::Scalar(canonicalize(&name).into_owned());
            ops.push(ModelOperation::UpsertAux(a.clone()));
        }
    });
    ModelPatch {
        name: MODEL.to_string(),
        ops,
    }
}

#[test]
fn any_model_is_laid_out_and_edited_soundly() {
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut project = random_model(&mut rng, 30);
        let mut view = generate_layout(&project, MODEL, None).expect("a layout");
        assert_sound(&view, &project, &format!("model {seed}"));
        for k in 0..2 {
            let patch = grow(&mut rng, &mut project, k);
            let next = incremental_layout(&view, &project, MODEL, &patch, None).expect("a sync");
            let what = format!("model {seed}, edit {k}");
            assert_sound(&next, &project, &what);
            // Nothing is taken away but the links of what the edit restates and
            // the ghosts that leaves unread, and nothing that stays changes.
            let restated: HashSet<i32> = patch
                .ops
                .iter()
                .filter_map(|op| match op {
                    ModelOperation::UpsertAux(a) => Some(canonicalize(&a.ident).into_owned()),
                    _ => None,
                })
                .filter_map(|ident| {
                    let named =
                        |e: &&ViewElement| e.get_name().is_some_and(|n| canonicalize(n) == ident);
                    view.elements.iter().find(named).map(ViewElement::get_uid)
                })
                .collect();
            for e in &view.elements {
                let gone = match e {
                    ViewElement::Link(l) => restated.contains(&l.to_uid),
                    ViewElement::Alias(a) => !next
                        .elements
                        .iter()
                        .any(|n| matches!(n, ViewElement::Link(l) if l.from_uid == a.uid)),
                    _ => false,
                };
                let stands = next.elements.iter().any(|n| n == e);
                assert!(stands || gone, "{what}: {e:?} changed");
            }
            view = next;
        }
    }
}
