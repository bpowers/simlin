// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::HashSet;

use simlin_base::common::canonicalize;
use simlin_base::datamodel::view_element::LinkShape;
use simlin_base::datamodel::{self, StockFlow};
use simlin_base::project_patch::{ModelOperation, ModelPatch};

use super::*;
use crate::test_support::*;
use crate::{generate_layout, incremental_layout};

/// `chains` separate chains of three stocks, each reading one shared parameter,
/// which comes of another.
fn chains(chains: usize) -> datamodel::Project {
    let mut variables = vec![aux("base", "0.05"), aux("shared_rate", "base * 2")];
    for c in 0..chains {
        let name = |what: &str| format!("{what}_{c}");
        variables.push(stock(&name("first"), &[], &[&name("move")]));
        variables.push(stock(&name("second"), &[&name("move")], &[&name("pass")]));
        variables.push(stock(&name("third"), &[&name("pass")], &[]));
        variables.push(flow(
            &name("move"),
            &format!("{} * shared_rate", name("first")),
        ));
        variables.push(flow(
            &name("pass"),
            &format!("{} * {}", name("second"), name("time")),
        ));
        variables.push(aux(&name("time"), "4"));
    }
    project(variables)
}

fn aliases(view: &StockFlow) -> Vec<(i32, i32)> {
    view.elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Alias(a) => Some((a.uid, a.alias_of_uid)),
            _ => None,
        })
        .collect()
}

fn links(view: &StockFlow) -> Vec<(i32, i32)> {
    view.elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Link(l) => Some((l.from_uid, l.to_uid)),
            _ => None,
        })
        .collect()
}

fn uid_of(view: &StockFlow, ident: &str) -> i32 {
    view.elements
        .iter()
        .find(|e| e.get_name().is_some_and(|n| canonicalize(n) == ident))
        .unwrap_or_else(|| panic!("{ident} is drawn"))
        .get_uid()
}

/// A variable read all over a large diagram is drawn again where it is read:
/// whatever it reads itself. Each ghost stands for something drawn and is read
/// by something, nothing points at one, and together the variable and its
/// ghosts are read by exactly its readers.
#[test]
fn a_variable_read_all_over_is_drawn_again() {
    let project = chains(14);
    let view = generate_layout(&project, MODEL, None).expect("a layout");
    let aliases = aliases(&view);
    let shared = uid_of(&view, "shared_rate");
    assert!(!aliases.is_empty(), "fourteen chains read one parameter");
    let ghosts: HashSet<i32> = aliases.iter().map(|a| a.0).collect();
    for (uid, of) in &aliases {
        assert_eq!(*of, shared);
        assert!(links(&view).iter().any(|(from, _)| from == uid));
    }
    assert!(links(&view).iter().all(|(_, to)| !ghosts.contains(to)));
    let mut readers: Vec<i32> = links(&view)
        .iter()
        .filter(|(from, _)| *from == shared || ghosts.contains(from))
        .map(|l| l.1)
        .collect();
    readers.sort_unstable();
    let mut flows: Vec<i32> = (0..14)
        .map(|c| uid_of(&view, &format!("move_{c}")))
        .collect();
    flows.sort_unstable();
    assert_eq!(readers, flows);
    let most = project.models[0].variables.len() as f64 * MOST;
    assert!(aliases.len() as f64 <= most);
}

/// A small diagram is drawn without ghosts, however its variables are read.
#[test]
fn a_small_diagram_has_no_ghosts() {
    let view = generate_layout(&chains(1), MODEL, None).expect("a layout");
    assert_eq!(aliases(&view), []);
}

/// A parameter is never drawn only as ghosts, and one read in two places keeps
/// one of them.
#[test]
fn a_parameter_keeps_the_readers_it_costs_least_to_reach() {
    // Two readers so far apart that each would rather read a ghost.
    let elements = vec![
        aux_at(1, "parameter", 1_500.0, 100.0),
        aux_at(2, "here", 100.0, 100.0),
        aux_at(3, "there", 3_000.0, 100.0),
        link(4, 1, 2, LinkShape::Straight),
        link(5, 1, 3, LinkShape::Straight),
        aux_at(6, "k", 100.0, 900.0),
    ];
    let scene = Scene::from_elements(&elements, &|_| false);
    let mut out = elements;
    let mut next = 100;
    let mut alloc = || {
        next += 1;
        next
    };
    // Room in the budget for both.
    let mut ghosts = |may: &dyn Fn(i32) -> bool| {
        let mut out = out.clone();
        let added = add_ghosts(&scene, &mut out, may, &mut alloc);
        (added, out)
    };
    let (added, drawn) = ghosts(&|_| true);
    assert!(added);
    let from = |elements: &[ViewElement], uid: i32| {
        elements
            .iter()
            .find_map(|e| match e {
                ViewElement::Link(l) if l.uid == uid => Some(l.from_uid),
                _ => None,
            })
            .expect("a link")
    };
    let own = [4, 5].map(|uid| from(&drawn, uid) == 1);
    assert_eq!(
        own.iter().filter(|&&o| o).count(),
        1,
        "one is kept: {own:?}"
    );
    // Links that may not change do not.
    let (added, same) = ghosts(&|_| false);
    assert!(!added);
    out = same;
    assert_eq!([4, 5].map(|uid| from(&out, uid)), [1, 1]);
}

/// A link on a short loop is drawn whole: a ghost in it would hide that the
/// loop closes.
#[test]
fn a_short_loop_is_never_broken() {
    let elements = vec![
        aux_at(1, "a", 100.0, 100.0),
        aux_at(2, "b", 2_500.0, 100.0),
        aux_at(3, "c", 1_200.0, 1_500.0),
        link(4, 1, 2, LinkShape::Straight),
        link(5, 2, 3, LinkShape::Straight),
        link(6, 3, 1, LinkShape::Straight),
    ];
    let scene = Scene::from_elements(&elements, &|_| false);
    let mut out = elements.clone();
    assert!(!add_ghosts(&scene, &mut out, |_| true, &mut || 100));
    assert_eq!(out, elements);
}

/// A link is drawn from the drawing of its source it is cheapest from, when
/// that is worth a change, and otherwise left.
#[test]
fn a_link_is_drawn_from_the_nearest_drawing_of_its_source() {
    let elements = |ghost_x: f64| {
        vec![
            aux_at(1, "parameter", 100.0, 100.0),
            aux_at(2, "reader", 1_500.0, 100.0),
            alias_at(3, 1, ghost_x, 200.0),
            link(4, 1, 2, LinkShape::Straight),
        ]
    };
    for (ghost_x, from) in [(1_400.0, 3), (-900.0, 1)] {
        let mut out = elements(ghost_x);
        let mut scene = Scene::from_elements(&out, &|_| false);
        let before = scene.links.clone();
        let moved = choose_origins(&mut scene, &mut out, |_| true, |_, _| true);
        assert_eq!(moved, from == 3, "a ghost at {ghost_x}");
        let ViewElement::Link(l) = &out[3] else {
            unreachable!()
        };
        assert_eq!(l.from_uid, from, "a ghost at {ghost_x}");
        assert!(scene.links == before, "the scene is as it was");
        let mut out = elements(ghost_x);
        assert!(!choose_origins(
            &mut scene,
            &mut out,
            |_| false,
            |_, _| true
        ));
        assert!(out == elements(ghost_x));
    }
}

/// An edit keeps ghosts as it keeps anything: a new reader far from what it
/// reads is given one, the standing diagram does not move for it, and a ghost
/// goes with its last reader.
#[test]
fn an_edit_adds_ghosts_and_takes_unread_ones_away() {
    let mut project = project(
        (0..24)
            .map(|k| match k {
                0 => aux("far_parameter", "1"),
                1 => aux("step_1", "far_parameter"),
                k => aux(&format!("step_{k}"), &format!("step_{}", k - 1)),
            })
            .collect(),
    );
    // A long line of variables, drawn by hand, the parameter at one end.
    let mut elements = Vec::new();
    for k in 0..24 {
        let name = match k {
            0 => "far_parameter".to_string(),
            k => format!("step_{k}"),
        };
        elements.push(aux_at(k + 1, &name, 100.0 + 120.0 * k as f64, 300.0));
        if k > 0 {
            elements.push(link(100 + k, k, k + 1, LinkShape::Straight));
        }
    }
    let base = StockFlow {
        name: None,
        elements: elements.into(),
        view_box: Default::default(),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    };
    let edit = |project: &mut datamodel::Project, old: &StockFlow, reads: &str| {
        let datamodel::Variable::Aux(last) = aux("step_23", reads) else {
            unreachable!()
        };
        let ops = vec![ModelOperation::UpsertAux(last.clone())];
        project
            .get_model_mut(MODEL)
            .expect("the model")
            .variables
            .rewrite(|vars| {
                for v in vars.iter_mut() {
                    if v.get_ident() == "step_23" {
                        *v = datamodel::Variable::Aux(last.clone());
                    }
                }
            });
        let patch = ModelPatch {
            name: MODEL.to_string(),
            ops,
        };
        incremental_layout(old, project, MODEL, &patch, None).expect("a sync")
    };
    let with = edit(&mut project, &base, "step_22 * far_parameter");
    let [(ghost, of)] = aliases(&with)[..] else {
        panic!("one ghost: {:?}", aliases(&with));
    };
    assert_eq!(of, uid_of(&with, "far_parameter"));
    let reader = uid_of(&with, "step_23");
    assert!(links(&with).contains(&(ghost, reader)));
    for e in &base.elements {
        assert!(with.elements.iter().any(|o| o == e), "{e:?} stands");
    }
    let without = edit(&mut project, &with, "step_22");
    assert_eq!(aliases(&without), []);
    assert!(without.elements == base.elements);
}
