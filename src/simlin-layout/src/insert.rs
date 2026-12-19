// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! New elements set into a drawn diagram: each is set down where the diagram
//! has room for it near what it joins, and then everything new is searched
//! together, by the same cost a whole diagram is drawn by, around a diagram
//! that does not move.

use std::collections::{HashMap, HashSet};

use simlin_base::datamodel::ViewElement;
use simlin_diagram::common::{Point, Rect};
use simlin_edit::editing::Sheets;

use super::anneal::{Effort, Freedom, Search};
use super::backbone::{Flow, STOCK_PITCH_X, STOCK_PITCH_Y, draw_flows, shape_stocks};
use super::compose::{GHOSTS_FROM, Names, REDRAW, each, resume, scene_with_names, write_back};
use super::ghosts::{add_ghosts, choose_origins};
use super::scene::{Kind, Scene, union};

/// How many searches are run, for the best of them.
const LANES: u64 = 6;

const EFFORT: Effort = Effort {
    per_node: 800,
    more: 10_000,
    most: 60_000,
    hot: 0.4,
    cold: 0.007,
};

/// A diagram's page starts this close to the origin at most: one whose elements
/// all stand further in may be drawn up to here.
const EDGE: f64 = 20.0;

/// Between the diagram and what is set down beside it.
const GAP: f64 = 45.0;
/// And where that is a chain, whose parameters may yet join it.
const CHAIN_GAP: f64 = 85.0;

/// What is new in a diagram.
#[derive(Clone, Copy)]
pub(crate) struct New<'a> {
    /// Nodes -- variables, and the clouds of new flows -- by uid.
    pub(crate) nodes: &'a HashSet<i32>,
    /// Links, by uid.
    pub(crate) links: &'a HashSet<i32>,
    /// Nodes that stay where they are but whose name is placed afresh.
    pub(crate) renamed: &'a HashSet<i32>,
    /// The sheets the diagram is drawn on, which no link runs between.
    pub(crate) sheets: &'a Sheets,
}

impl New<'_> {
    /// Whether any of it is the element of this uid.
    fn holds(&self, uid: i32) -> bool {
        self.nodes.contains(&uid) || self.links.contains(&uid) || self.renamed.contains(&uid)
    }
}

/// Place everything in `new` within `elements`, which holds it already,
/// wherever. Nothing else changes, save that new links may be drawn from ghosts
/// of their sources, which are added; `alloc` names those.
pub(crate) fn insert(
    elements: &mut Vec<ViewElement>,
    new: &New,
    names: &Names,
    alloc: &mut dyn FnMut() -> i32,
    seed: u64,
) {
    let joined: HashSet<i32> = elements
        .iter()
        .flat_map(|e| match e {
            ViewElement::Link(l) => vec![l.from_uid, l.to_uid],
            ViewElement::Flow(f) => f
                .points
                .iter()
                .filter_map(|p| p.attached_to_uid)
                .chain([f.uid])
                .collect(),
            ViewElement::Stock(s) => vec![s.uid],
            ViewElement::Cloud(c) => vec![c.uid],
            _ => Vec::new(),
        })
        .collect();
    // Variables nothing joins stay out of the way until the rest is placed, and
    // then go below it.
    let apart: HashSet<i32> = new
        .nodes
        .iter()
        .copied()
        .filter(|uid| !joined.contains(uid))
        .collect();
    let mut aside: Vec<(usize, ViewElement)> = Vec::new();
    for at in (0..elements.len()).rev() {
        if apart.contains(&elements[at].get_uid()) {
            aside.push((at, elements.remove(at)));
        }
    }

    let (scene, flows) = set_down(elements, new, names, seed);
    let (mut scene, mut flows) = resume(elements, names, &flows, &scene);
    let free = freedom(&scene, new);
    (scene, flows) = search(scene, flows, &free, &EFFORT, seed);

    // Ghosts of sources far from their new readers, and then of those the
    // ghosts leave standing.
    let mut nodes: HashSet<i32> = new.nodes.clone();
    for round in 1..=2 {
        if elements.len() <= GHOSTS_FROM || new.links.is_empty() {
            break;
        }
        let with_ghosts = New {
            nodes: &nodes,
            ..*new
        };
        write_back(&scene, &flows, elements, |uid| with_ghosts.holds(uid));
        let may = |uid: i32| new.links.contains(&uid);
        let from = |origin: i32, reader: i32| new.sheets.together(origin, reader);
        let moved = choose_origins(&mut scene, elements, may, from);
        if moved {
            (scene, flows) = resume(elements, names, &flows, &scene);
        }
        let before = elements.len();
        if !add_ghosts(&scene, elements, may, alloc) && !moved {
            break;
        }
        nodes.extend(elements[before..].iter().map(ViewElement::get_uid));
        let with_ghosts = New {
            nodes: &nodes,
            ..*new
        };
        (scene, flows) = resume(elements, names, &flows, &scene);
        let free = freedom(&scene, &with_ghosts);
        (scene, flows) = search(scene, flows, &free, &REDRAW, seed ^ round);
    }
    let with_ghosts = New {
        nodes: &nodes,
        ..*new
    };
    write_back(&scene, &flows, elements, |uid| with_ghosts.holds(uid));

    if aside.is_empty() {
        return;
    }
    for (at, e) in aside.into_iter().rev() {
        elements.insert(at, e);
    }
    let mut scene = scene_with_names(elements, names);
    line_up(&mut scene, &apart);
    write_back(&scene, &[], elements, |uid| apart.contains(&uid));
}

/// The best of several searches from one diagram.
fn search(
    scene: Scene,
    flows: Vec<Flow>,
    freedom: &Freedom,
    effort: &Effort,
    seed: u64,
) -> (Scene, Vec<Flow>) {
    let free = |may: &[bool]| may.iter().any(|&f| f);
    if !free(&freedom.node) && !free(&freedom.name) && !free(&freedom.link) {
        return (scene, flows);
    }
    let lanes = each((0..LANES).collect(), |lane| {
        let (mut scene, mut flows) = (scene.clone(), flows.clone());
        let seed = seed ^ (lane << 40);
        let cost = Search::new(&mut scene, &mut flows, freedom, seed).run(effort);
        (cost, scene, flows)
    });
    lanes
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or((scene, flows), |(_, scene, flows)| (scene, flows))
}

/// What of a scene may change: what is new, and the names of what is renamed.
fn freedom(scene: &Scene, new: &New) -> Freedom {
    let movable = |uid: i32| new.nodes.contains(&uid);
    Freedom {
        node: scene.info.iter().map(|i| movable(i.uid)).collect(),
        name: scene
            .info
            .iter()
            .map(|i| movable(i.uid) || new.renamed.contains(&i.uid))
            .collect(),
        link: scene
            .links
            .iter()
            .map(|l| new.links.contains(&l.uid))
            .collect(),
    }
}

/// Set every new node down near what it joins, one thing at a time: each is
/// placed among what has a place already and nothing else, so nothing waiting
/// its turn pulls at it or stands in its way. Returns the diagram with all of
/// it in place, and the new flows.
fn set_down(
    elements: &mut [ViewElement],
    new: &New,
    names: &Names,
    seed: u64,
) -> (Scene, Vec<Flow>) {
    let full = scene_with_names(elements, names);
    let uid = |i: usize| full.info[i].uid;
    let is_new = |i: usize| new.nodes.contains(&uid(i));
    let n = full.info.len();

    // New stocks, by the new flows joining them; the flows that end at each
    // group of them, or at drawn stocks alone; then the free nodes.
    let mut group_of: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for s in 0..n {
        if full.info[s].kind != Kind::Stock || !is_new(s) || group_of.contains_key(&s) {
            continue;
        }
        let id = groups.len();
        let mut members = Vec::new();
        let mut stack = vec![s];
        group_of.insert(s, id);
        while let Some(s) = stack.pop() {
            members.push(s);
            for &f in &full.node_flows[s] {
                for end in full.info[f].ends.into_iter().flatten() {
                    if full.info[end].kind == Kind::Stock
                        && is_new(end)
                        && !group_of.contains_key(&end)
                    {
                        group_of.insert(end, id);
                        stack.push(end);
                    }
                }
            }
        }
        members.sort_unstable();
        groups.push(members);
    }
    let stock_ends = |v: usize| -> Vec<usize> {
        full.info[v]
            .ends
            .into_iter()
            .flatten()
            .filter(|&e| full.info[e].kind == Kind::Stock)
            .collect()
    };
    let valves: Vec<usize> = (0..n)
        .filter(|&v| full.info[v].kind == Kind::Valve && is_new(v))
        .collect();
    let with_clouds = |v: usize| -> Vec<usize> {
        std::iter::once(v)
            .chain(
                full.info[v]
                    .ends
                    .into_iter()
                    .flatten()
                    .filter(|&e| full.info[e].kind == Kind::Cloud),
            )
            .collect()
    };

    let mut shown: HashSet<i32> = elements
        .iter()
        .map(ViewElement::get_uid)
        .filter(|uid| !new.nodes.contains(uid))
        .collect();
    let mut scene = scene_with_names(&visible(elements, &shown), names);
    scene.corner = scene.page().map(|page| Point {
        x: page.left.min(EDGE),
        y: page.top.min(EDGE),
    });
    let mut flows: Vec<Flow> = Vec::new();

    // Flows that end at drawn stocks alone are drawn straight off.
    let first: Vec<usize> = valves
        .iter()
        .copied()
        .filter(|&v| {
            let ends = stock_ends(v);
            !ends.is_empty() && ends.iter().all(|&s| !is_new(s))
        })
        .collect();
    if !first.is_empty() {
        shown.extend(first.iter().flat_map(|&v| with_clouds(v)).map(uid));
        (scene, flows) = show(elements, &shown, names, &scene, &flows, new, None, seed);
    }

    // Each group of new stocks, those joined to the diagram first.
    let mut waiting: Vec<Vec<usize>> = groups;
    while !waiting.is_empty() {
        let anchored = |g: &Vec<usize>| {
            g.iter().any(|&s| {
                full.node_flows[s]
                    .iter()
                    .flat_map(|&f| stock_ends(f))
                    .any(|e| shown.contains(&uid(e)))
            })
        };
        let at = waiting.iter().position(anchored).unwrap_or(0);
        let group = waiting.remove(at);
        shown.extend(group.iter().map(|&s| uid(s)));
        let own: Vec<usize> = valves
            .iter()
            .copied()
            .filter(|&v| {
                let ends = stock_ends(v);
                ends.iter().any(|e| group.contains(e))
                    && ends.iter().all(|&e| shown.contains(&uid(e)))
            })
            .collect();
        shown.extend(own.iter().flat_map(|&v| with_clouds(v)).map(uid));
        let uids: Vec<i32> = group.iter().map(|&s| uid(s)).collect();
        (scene, flows) = show(
            elements,
            &shown,
            names,
            &scene,
            &flows,
            new,
            Some(&uids),
            seed,
        );
    }

    // Free nodes: whichever joins most of what is placed, next.
    let mut waiting: Vec<usize> = (0..n)
        .filter(|&i| {
            is_new(i)
                && match full.info[i].kind {
                    Kind::Aux | Kind::Module | Kind::Alias => true,
                    Kind::Valve => stock_ends(i).is_empty(),
                    Kind::Stock | Kind::Cloud => false,
                }
        })
        .collect();
    while !waiting.is_empty() {
        let joins = |i: usize| {
            full.neighbors(i)
                .into_iter()
                .filter(|&j| shown.contains(&uid(j)))
                .count()
        };
        let at = (0..waiting.len())
            .max_by_key(|&k| (joins(waiting[k]), std::cmp::Reverse(k)))
            .expect("something is waiting");
        let i = waiting.remove(at);
        shown.extend(with_clouds(i).into_iter().map(uid));
        (scene, flows) = show(
            elements,
            &shown,
            names,
            &scene,
            &flows,
            new,
            Some(&[uid(i)]),
            seed,
        );
    }
    (scene, flows)
}

/// The elements drawn while only the nodes in `shown` have a place.
fn visible(elements: &[ViewElement], shown: &HashSet<i32>) -> Vec<ViewElement> {
    elements
        .iter()
        .filter(|e| match e {
            ViewElement::Link(l) => shown.contains(&l.from_uid) && shown.contains(&l.to_uid),
            ViewElement::Alias(a) => shown.contains(&a.uid),
            e => shown.contains(&e.get_uid()),
        })
        .cloned()
        .collect()
}

/// One more step of a diagram's being set down: the scene of what is `shown`,
/// its new flows routed, and `group` -- new to it -- put where it costs least.
/// `elements` take the positions chosen.
#[allow(clippy::too_many_arguments)]
fn show(
    elements: &mut [ViewElement],
    shown: &HashSet<i32>,
    names: &Names,
    before: &Scene,
    flows: &[Flow],
    new: &New,
    group: Option<&[i32]>,
    seed: u64,
) -> (Scene, Vec<Flow>) {
    let (mut scene, mut flows) = resume(&visible(elements, shown), names, flows, before);
    let n = scene.info.len();
    let group: Vec<usize> = group
        .unwrap_or_default()
        .iter()
        .map(|u| scene.by_uid[u])
        .collect();
    let mut placed = vec![true; n];
    for &i in &group {
        placed[i] = false;
    }
    let routed: HashSet<usize> = flows.iter().map(|f| f.valve).collect();
    let fresh: Vec<usize> = (0..n)
        .filter(|&v| {
            scene.info[v].kind == Kind::Valve
                && new.nodes.contains(&scene.info[v].uid)
                && !routed.contains(&v)
        })
        .collect();
    for &v in &fresh {
        placed[v] = false;
        for end in scene.info[v].ends.into_iter().flatten() {
            if scene.info[end].kind == Kind::Cloud {
                placed[end] = false;
            }
        }
    }
    for k in 0..scene.links.len() {
        if new.links.contains(&scene.links[k].uid) {
            let l = &scene.links[k];
            let own_flow = scene.info[l.to].ends.contains(&Some(l.from));
            if scene.links[k].bow == 0.0 && own_flow {
                scene.links[k].bow = 46.0;
                scene.refresh_link(k);
            }
        }
    }
    let page = page_of(&scene, &placed);
    let stocks: Vec<usize> = (0..n)
        .filter(|&i| scene.info[i].kind == Kind::Stock)
        .collect();
    let body: Vec<usize> = group
        .iter()
        .copied()
        .filter(|&i| scene.info[i].kind == Kind::Stock)
        .collect();
    if !body.is_empty() {
        shape_stocks(&mut scene, &body, seed);
        for &s in &body {
            let c = &mut scene.nodes[s].c;
            (c.x, c.y) = (c.x + page.right + 400.0, c.y + page.bottom + 400.0);
            scene.refresh_node(s);
        }
    }
    let standing: Vec<Vec<Point>> = (0..n)
        .filter(|&i| placed[i] && scene.nodes[i].pipe.len() >= 2)
        .map(|i| scene.nodes[i].pipe.clone())
        .collect();
    flows.extend(draw_flows(&mut scene, &fresh, &stocks, standing));
    scene.refresh_all();
    if !group.is_empty() {
        let shifts = if body.is_empty() {
            node_shifts(&scene, group[0], &placed, &page)
        } else {
            body_shifts(&scene, &body, &placed, &page)
        };
        let freedom = freedom(&scene, new);
        Search::new(&mut scene, &mut flows, &freedom, seed).set_down(&group, &shifts);
    }
    write_back(&scene, &flows, elements, |uid| {
        new.nodes.contains(&uid) || new.links.contains(&uid)
    });
    (scene, flows)
}

fn page_of(scene: &Scene, placed: &[bool]) -> Rect {
    (0..scene.info.len())
        .filter(|&i| placed[i])
        .map(|i| scene.node_box[i])
        .reduce(union)
        .unwrap_or(Rect {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        })
}

/// Where to try a body of new stocks: beside each drawn stock it joins; failing
/// that, below and to the right of the diagram and around what it is linked
/// to.
fn body_shifts(scene: &Scene, body: &[usize], placed: &[bool], page: &Rect) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &s in body {
        let at = scene.nodes[s].c;
        for &f in &scene.node_flows[s] {
            for end in scene.info[f].ends.into_iter().flatten() {
                if end == s || !placed[end] || scene.info[end].kind != Kind::Stock {
                    continue;
                }
                let c = scene.nodes[end].c;
                for far in [1.0, 1.35, 1.8, 2.5] {
                    for (dx, dy) in [
                        (1.0, 0.0),
                        (-1.0, 0.0),
                        (0.0, 1.0),
                        (0.0, -1.0),
                        (1.0, 1.0),
                        (1.0, -1.0),
                        (-1.0, 1.0),
                        (-1.0, -1.0),
                    ] {
                        out.push((
                            c.x + dx * far * STOCK_PITCH_X - at.x,
                            c.y + dy * far * STOCK_PITCH_Y - at.y,
                        ));
                    }
                }
            }
        }
    }
    let own = body
        .iter()
        .flat_map(|&s| {
            std::iter::once(s).chain(scene.node_flows[s].iter().flat_map(|&f| {
                std::iter::once(f).chain(
                    scene.info[f]
                        .ends
                        .into_iter()
                        .flatten()
                        .filter(|&e| scene.info[e].kind == Kind::Cloud),
                )
            }))
        })
        .filter(|&i| !placed[i])
        .map(|i| scene.node_box[i])
        .reduce(union)
        .expect("a body has stocks");
    let (w, h) = (own.right - own.left, own.bottom - own.top);
    let corner = |x: f64, y: f64| ((x - own.left).round(), (y - own.top).round());
    out.push(corner(page.left, page.bottom + CHAIN_GAP));
    out.push(corner(page.right + CHAIN_GAP, page.top));
    let steps = 14;
    let span = |from: f64, to: f64, own: f64, k: i32| {
        from - own - CHAIN_GAP + (to - from + own + 2.0 * CHAIN_GAP) * k as f64 / steps as f64
    };
    for a in 0..=steps {
        for b in 0..=steps {
            out.push(corner(
                span(page.left, page.right, w, a),
                span(page.top, page.bottom, h, b),
            ));
        }
    }
    out
}

/// Where to try a single new node: around each thing it joins, and about their
/// middle.
fn node_shifts(scene: &Scene, i: usize, placed: &[bool], page: &Rect) -> Vec<(f64, f64)> {
    let at = scene.nodes[i].c;
    let mut centers: Vec<Point> = scene
        .neighbors(i)
        .into_iter()
        .filter(|&j| placed[j])
        .map(|j| scene.nodes[j].c)
        .collect();
    if centers.len() > 1 {
        let k = centers.len() as f64;
        centers.push(Point {
            x: centers.iter().map(|p| p.x).sum::<f64>() / k,
            y: centers.iter().map(|p| p.y).sum::<f64>() / k,
        });
    }
    if centers.is_empty() {
        centers.push(Point {
            x: page.left + 60.0,
            y: page.bottom + 60.0,
        });
    }
    let mut out = Vec::new();
    for c in centers {
        for radius in [0.0, 60.0, 85.0, 115.0, 150.0, 200.0, 270.0] {
            for a in 0..16 {
                let angle = std::f64::consts::TAU * a as f64 / 16.0;
                out.push((
                    (c.x + radius * angle.cos() - at.x).round(),
                    (c.y + radius * angle.sin() - at.y).round(),
                ));
                if radius == 0.0 {
                    break;
                }
            }
        }
    }
    out
}

/// Set `apart` out in rows below the rest of the diagram.
fn line_up(scene: &mut Scene, apart: &HashSet<i32>) {
    let nodes: Vec<usize> = (0..scene.info.len())
        .filter(|&i| apart.contains(&scene.info[i].uid))
        .collect();
    if nodes.is_empty() {
        return;
    }
    let placed: Vec<bool> = (0..scene.info.len()).map(|i| !nodes.contains(&i)).collect();
    let page = page_of(scene, &placed);
    let width = (page.right - page.left).max(420.0);
    let (mut x, mut y, mut row) = (page.left, page.bottom + GAP, 0.0f64);
    for i in nodes {
        scene.nodes[i].c = Point { x: 0.0, y: 0.0 };
        scene.refresh_node(i);
        let b = scene.node_box[i];
        let (w, h) = (b.right - b.left, b.bottom - b.top);
        if x > page.left && x + w > page.left + width {
            (x, y) = (page.left, y + row + GAP / 2.0);
            row = 0.0;
        }
        scene.nodes[i].c = Point {
            x: (x - b.left).round(),
            y: (y - b.top).round(),
        };
        scene.refresh_node(i);
        x += w + GAP;
        row = row.max(h);
    }
}
