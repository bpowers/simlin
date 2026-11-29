// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::HashMap;

use simlin_base::datamodel::ViewElement;

use super::*;
use crate::backbone::draw_chains;
use crate::compose::{Names, scene_with_names};
use crate::test_support::*;

const BRIEF: Effort = Effort {
    per_node: 30,
    more: 400,
    most: 3_000,
    hot: 0.4,
    cold: 0.02,
};

/// The scene a search starts from: every name free to wrap, every pipe the
/// search's own.
fn start(rel: &str) -> (Scene, Vec<Flow>) {
    let project = load(rel);
    let view = shipped(&project);
    let is_arrayed = arrayed(&project);
    let elements: Vec<ViewElement> = view.elements.to_vec();
    let names = Names {
        plain: elements
            .iter()
            .filter_map(|e| Some((e.get_uid(), e.get_name()?.replace("\\n", " "))))
            .collect(),
        settled: HashMap::new(),
        is_arrayed: &is_arrayed,
    };
    let mut scene = scene_with_names(&elements, &names);
    let flows = draw_chains(&mut scene, 7);
    scene.refresh_all();
    (scene, flows)
}

/// Everything about a scene a plan may change.
#[derive(PartialEq)]
struct State {
    nodes: Vec<NodeState>,
    links: Vec<Link>,
    node_boxes: Vec<Rect>,
    link_boxes: Vec<Rect>,
    flows: Vec<Flow>,
}

fn state(search: &Search) -> State {
    State {
        nodes: search.scene.nodes.clone(),
        links: search.scene.links.clone(),
        node_boxes: search.scene.node_box.clone(),
        link_boxes: search.scene.link_box.clone(),
        flows: search.flows.clone(),
    }
}

fn kind_of(plan: &Plan) -> usize {
    match plan {
        Plan::Node(..) => 0,
        Plan::Place(..) => 1,
        Plan::Shift(..) => 2,
        Plan::Mirror(..) => 3,
        Plan::Name(..) => 4,
        Plan::Bow(..) => 5,
        Plan::Pipe(..) => 6,
    }
}

/// The search charges a change by the part of the cost it can touch, before and
/// after. That is the whole scene's change exactly, for every kind of plan,
/// and a plan given up leaves no trace: on diagrams holding every kind of
/// element, with every plan the search itself proposes, at every stage of it.
#[test]
fn a_plan_is_charged_exactly_and_undone_exactly() {
    let mut made = [0; 7];
    let mut undone = [0; 7];
    for rel in DRAWN {
        // Every pipe the search's to draw, and then half of them standing while
        // the stocks they end at move.
        for drawn in [1, 2] {
            let (mut scene, mut flows) = start(rel);
            let mut k = 0;
            flows.retain(|_| {
                k += 1;
                k % drawn == 0
            });
            let freedom = Freedom::full(&scene);
            let mut search = Search::new(&mut scene, &mut flows, &freedom, 3);
            let steps = 600;
            for step in 0..steps {
                let Some(plan) = search.propose(step as f64 / steps as f64) else {
                    continue;
                };
                let before = search.scene.total();
                let was = state(&search);
                let page = search.page;
                // A third of them taken whatever they cost, so the search wanders
                // through diagrams good and bad.
                let allowance = if step % 3 == 0 { f64::INFINITY } else { 0.05 };
                match search.attempt(&plan, allowance) {
                    Some(delta) => {
                        let after = search.scene.total();
                        assert!(
                            (after - before - delta).abs() < 1e-6,
                            "{rel}: {plan:?} is charged {delta} and costs {}",
                            after - before
                        );
                        assert!(
                            delta <= allowance + 1e-9,
                            "{rel}: {plan:?} over its allowance"
                        );
                        made[kind_of(&plan)] += 1;
                    }
                    None => {
                        assert!(state(&search) == was, "{rel}: {plan:?} is undone");
                        assert_eq!(search.page, page, "{rel}: {plan:?}'s page is undone");
                        undone[kind_of(&plan)] += 1;
                    }
                }
                assert_eq!(Some(search.page), search.scene.page(), "{rel}: {plan:?}");
            }
        }
    }
    assert!(made.iter().all(|&n| n > 0), "every kind is made: {made:?}");
    assert!(
        undone.iter().all(|&n| n > 0),
        "every kind is given up: {undone:?}"
    );
}

/// What a scene holds of an element besides where it is -- its boxes, its
/// pipe, its links' curves -- is always what drawing it afresh gives.
#[test]
fn a_searched_scene_is_drawn_up_to_date() {
    for rel in DRAWN {
        let (mut scene, mut flows) = start(rel);
        let freedom = Freedom::full(&scene);
        Search::new(&mut scene, &mut flows, &freedom, 5).run(&BRIEF);
        let mut afresh = scene.clone();
        afresh.refresh_all();
        assert!(scene.nodes == afresh.nodes, "{rel}: the nodes");
        assert!(scene.links == afresh.links, "{rel}: the links");
        assert!(scene.node_box == afresh.node_box, "{rel}: the nodes' boxes");
        assert!(scene.link_box == afresh.link_box, "{rel}: the links' boxes");
        let mut again = flows.clone();
        for flow in &mut again {
            place_flow(&mut afresh, flow);
        }
        assert!(
            flows == again,
            "{rel}: a route its stocks leave no room for"
        );
        assert!(
            scene.nodes == afresh.nodes,
            "{rel}: a pipe that is not its route's"
        );
    }
}

/// A search never ends worse than it began, and reports where it ended.
#[test]
fn a_search_ends_no_worse_than_it_began() {
    for rel in DRAWN {
        let (mut scene, mut flows) = start(rel);
        let freedom = Freedom::full(&scene);
        let before = scene.total();
        let after = Search::new(&mut scene, &mut flows, &freedom, 11).run(&BRIEF);
        assert!(after <= before, "{rel}: {after} over {before}");
        assert_eq!(after, scene.total(), "{rel}");
    }
}

/// One seed, one diagram; and the seed matters.
#[test]
fn a_search_is_decided_by_its_seed() {
    let (scene, flows) = start(DRAWN[0]);
    let run = |seed: u64| {
        let (mut scene, mut flows) = (scene.clone(), flows.clone());
        let freedom = Freedom::full(&scene);
        Search::new(&mut scene, &mut flows, &freedom, seed).run(&BRIEF);
        (scene.nodes, scene.links, flows)
    };
    assert!(run(1) == run(1), "one seed, one diagram");
    assert!(run(1).0 != run(2).0, "the seed matters");
}

/// Nothing a search is not free to change changes, whichever one thing it is
/// free to.
#[test]
fn a_search_changes_only_what_it_may() {
    let rel = DRAWN[0];
    let (scene, _) = start(rel);
    let n = scene.info.len();
    let m = scene.links.len();
    let free = |i: usize| scene.info[i].kind == Kind::Aux;
    let the_one = (0..n).find(|&i| free(i)).expect("an auxiliary");
    let only = |len: usize, at: usize| (0..len).map(|i| i == at).collect::<Vec<bool>>();
    let none = |len: usize| vec![false; len];
    for (what, freedom) in [
        (
            "one node",
            Freedom {
                node: only(n, the_one),
                name: none(n),
                link: none(m),
            },
        ),
        (
            "one name",
            Freedom {
                node: none(n),
                name: only(n, the_one),
                link: none(m),
            },
        ),
        (
            "one link",
            Freedom {
                node: none(n),
                name: none(n),
                link: only(m, 0),
            },
        ),
        (
            "nothing",
            Freedom {
                node: none(n),
                name: none(n),
                link: none(m),
            },
        ),
    ] {
        let (mut searched, mut flows) = (scene.clone(), Vec::new());
        Search::new(&mut searched, &mut flows, &freedom, 2).run(&BRIEF);
        for i in 0..n {
            let (was, is) = (&scene.nodes[i], &searched.nodes[i]);
            if !freedom.node[i] {
                assert_eq!((was.c, &was.pipe), (is.c, &is.pipe), "{what}");
            }
            // A node that moves takes its name's side with it.
            if !freedom.name[i] && !freedom.node[i] {
                assert_eq!((was.side, was.wrap), (is.side, is.wrap), "{what}");
            }
        }
        for k in 0..m {
            if !freedom.link[k] {
                // It may move with an end, but not bow otherwise.
                assert_eq!(scene.links[k].bow, searched.links[k].bow, "{what}");
            }
        }
    }
}

/// A search over a diagram with nothing to change is over at once.
#[test]
fn a_search_of_nothing_costs_nothing() {
    let mut scene = Scene::from_elements(&Vec::<ViewElement>::new(), &|_| false);
    let freedom = Freedom::full(&scene);
    let cost = Search::new(&mut scene, &mut Vec::new(), &freedom, 1).run(&BRIEF);
    assert_eq!(cost, 0.0);
}

/// Of the places offered, a group is set down at the one it costs least.
#[test]
fn a_group_is_set_down_where_it_costs_least() {
    let elements = vec![
        aux_at(1, "a", 0.0, 0.0),
        aux_at(2, "b", 0.0, 0.0),
        link(
            3,
            1,
            2,
            simlin_base::datamodel::view_element::LinkShape::Straight,
        ),
    ];
    let shifts = [
        (0.0, 0.0),
        (30.0, 0.0),
        (90.0, 0.0),
        (400.0, 0.0),
        (90.0, 37.0),
    ];
    let total = |by: (f64, f64)| {
        let mut elements = elements.clone();
        let ViewElement::Aux(b) = &mut elements[1] else {
            unreachable!()
        };
        (b.x, b.y) = by;
        Scene::from_elements(&elements, &|_| false).total()
    };
    let mut scene = Scene::from_elements(&elements, &|_| false);
    let freedom = Freedom::full(&scene);
    let mut flows = Vec::new();
    Search::new(&mut scene, &mut flows, &freedom, 1).set_down(&[1], &shifts);
    let at = scene.nodes[1].c;
    let best = shifts
        .into_iter()
        .min_by(|&a, &b| total(a).total_cmp(&total(b)))
        .expect("some shift");
    assert_eq!((at.x, at.y), best);
}
