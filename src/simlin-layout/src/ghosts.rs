// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! Which variables a diagram draws again, as ghosts beside the far consumers
//! of a variable, in place of links that run across the diagram to them.
//!
//! A ghost costs its reader a lookup (`cost::GHOST`), so one is drawn only
//! where the links it replaces cost more than that: for their length and
//! for what they cross and run through on the way.

use std::collections::HashMap;

use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::{self, LabelSide};

use super::cost::GHOST;
use super::scene::{Kind, Scene};

/// Consumers this close to each other share a ghost.
const CLUSTER: f64 = 190.0;
/// What a ghost's own short link, and the room the ghost takes, come to.
const PER_LINK: f64 = 0.18;
const ROOM: f64 = 0.35;
/// The share of a diagram's variables that may be ghosts: hand-drawn views of
/// large models run from a seventh to a quarter (the multi-view models of the
/// layout eval's corpus).
const MOST: f64 = 0.35;
/// A loop this short is drawn whole: a ghost in it would hide that it closes.
const SHORT_LOOP: usize = 6;
/// How much more a link of a longer loop must cost before a ghost breaks it.
const LOOP_FACTOR: f64 = 2.5;

/// What the diagram would save without link `k`.
fn link_cost(scene: &Scene, k: usize) -> f64 {
    let mut sum = 0.0;
    scene.charge_link(k, &mut sum);
    for i in 0..scene.nodes.len() {
        scene.charge_link_node(k, i, &mut sum);
    }
    for m in 0..scene.links.len() {
        if m != k {
            scene.charge_links(k, m, &mut sum);
        }
    }
    sum
}

/// The steps of the shortest loop link `k` is on.
fn shortest_loop(scene: &Scene, k: usize) -> Option<usize> {
    scene.link_loops[k]
        .iter()
        .map(|&l| scene.loops[l].len())
        .min()
}

/// Draw each link `may` accepts (by uid) from whichever drawing of its source --
/// the variable itself or one of its ghosts -- it costs least from, where that
/// is worth a change and the link is on no short loop; returns whether any
/// changed. `reaches(origin, reader)` (by uid) says which drawings a link into
/// a reader may start at.
pub(crate) fn choose_origins(
    scene: &mut Scene,
    elements: &mut [ViewElement],
    may: impl Fn(i32) -> bool,
    reaches: impl Fn(i32, i32) -> bool,
) -> bool {
    /// How much less a link must cost from another drawing of its source.
    const WORTH: f64 = 0.25;
    let mut moved: HashMap<i32, i32> = HashMap::new();
    for k in 0..scene.links.len() {
        let link = scene.links[k];
        if !may(link.uid) || shortest_loop(scene, k).is_some_and(|n| n <= SHORT_LOOP) {
            continue;
        }
        let source = scene.info[link.from].alias_of.unwrap_or(link.from);
        let mut origins = scene.aliases[source].clone();
        origins.push(source);
        let mut best = (link_cost(scene, k) - WORTH, link.from);
        for origin in origins {
            if origin == link.from
                || origin == link.to
                || !reaches(scene.info[origin].uid, scene.info[link.to].uid)
            {
                continue;
            }
            scene.links[k].from = origin;
            scene.links[k].bow = 0.0;
            scene.refresh_link(k);
            let cost = link_cost(scene, k);
            if cost < best.0 {
                best = (cost, origin);
            }
        }
        scene.links[k] = link;
        scene.refresh_link(k);
        if best.1 != link.from {
            moved.insert(link.uid, scene.info[best.1].uid);
        }
    }
    for e in elements.iter_mut() {
        if let ViewElement::Link(l) = e
            && let Some(&from) = moved.get(&l.uid)
        {
            l.from_uid = from;
        }
    }
    !moved.is_empty()
}

/// Add ghosts to `elements`, the view `scene` was drawn from, where they pay;
/// returns whether any did. Only links `may` accepts (by uid) are drawn from
/// them; `alloc` names each.
pub(crate) fn add_ghosts(
    scene: &Scene,
    elements: &mut Vec<ViewElement>,
    may: impl Fn(i32) -> bool,
    alloc: &mut dyn FnMut() -> i32,
) -> bool {
    let costs: Vec<f64> = (0..scene.links.len())
        .map(|k| {
            if !may(scene.links[k].uid) {
                return 0.0;
            }
            let cost = link_cost(scene, k);
            match shortest_loop(scene, k) {
                Some(n) if n <= SHORT_LOOP => 0.0,
                Some(_) => cost / LOOP_FACTOR,
                None => cost,
            }
        })
        .collect();
    let drawn = scene.info.iter().filter(|i| i.kind == Kind::Alias).count();
    let mut budget = ((scene.variables() as f64 * MOST) as usize).saturating_sub(drawn);

    // Every worthwhile (variable, consumers) pair, best first; a link joins one.
    struct Candidate {
        saves: f64,
        source: usize,
        links: Vec<usize>,
    }
    let mut candidates = Vec::new();
    for source in 0..scene.info.len() {
        if matches!(scene.info[source].kind, Kind::Cloud | Kind::Alias) {
            continue;
        }
        let out: Vec<usize> = scene.node_links[source]
            .iter()
            .copied()
            .filter(|&k| scene.links[k].from == source)
            .collect();
        // Something else must hold the variable where it is: an input, or a
        // consumer that keeps it.
        let held =
            scene.info[source].kind != Kind::Aux || out.len() < scene.node_links[source].len();
        let mut left: Vec<usize> = out
            .iter()
            .copied()
            .filter(|&k| may(scene.links[k].uid))
            .collect();
        left.sort_by(|&a, &b| costs[b].total_cmp(&costs[a]).then(a.cmp(&b)));
        while let Some(&first) = left.first() {
            let at = scene.nodes[scene.links[first].to].c;
            let cluster: Vec<usize> = left
                .iter()
                .copied()
                .filter(|&k| {
                    let c = scene.nodes[scene.links[k].to].c;
                    (c.x - at.x).hypot(c.y - at.y) <= CLUSTER
                })
                .collect();
            left.retain(|k| !cluster.contains(k));
            let saves = cluster.iter().map(|&k| costs[k]).sum::<f64>()
                - GHOST
                - ROOM
                - PER_LINK * cluster.len() as f64;
            if saves <= 0.0 {
                break;
            }
            if !held && left.is_empty() && cluster.len() == out.len() {
                break;
            }
            candidates.push(Candidate {
                saves,
                source,
                links: cluster,
            });
        }
        // A parameter keeps the consumers it costs least to reach.
        if !held {
            let mine: Vec<usize> = (0..candidates.len())
                .filter(|&c| candidates[c].source == source)
                .collect();
            let taken: usize = mine.iter().map(|&c| candidates[c].links.len()).sum();
            if taken == out.len()
                && let Some(&least) = mine
                    .iter()
                    .min_by(|&&a, &&b| candidates[a].saves.total_cmp(&candidates[b].saves))
            {
                candidates.remove(least);
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.saves
            .total_cmp(&a.saves)
            .then(a.source.cmp(&b.source))
            .then(a.links.cmp(&b.links))
    });

    let mut added = false;
    for candidate in candidates {
        if budget == 0 {
            break;
        }
        budget -= 1;
        added = true;
        let n = candidate.links.len() as f64;
        let (mut x, mut y) = (0.0, 0.0);
        for &k in &candidate.links {
            let c = scene.nodes[scene.links[k].to].c;
            x += c.x / n;
            y += c.y / n;
        }
        let from = scene.nodes[candidate.source].c;
        let d = (from.x - x).hypot(from.y - y).max(1.0);
        let uid = alloc();
        elements.push(ViewElement::Alias(view_element::Alias {
            uid,
            alias_of_uid: scene.info[candidate.source].uid,
            x: (x + (from.x - x) / d * 80.0).round(),
            y: (y + (from.y - y) / d * 80.0).round(),
            label_side: LabelSide::Bottom,
            compat: None,
        }));
        for e in elements.iter_mut() {
            if let ViewElement::Link(l) = e
                && candidate.links.iter().any(|&k| scene.links[k].uid == l.uid)
            {
                l.from_uid = uid;
            }
        }
    }
    added
}

#[cfg(test)]
#[path = "ghosts_tests.rs"]
mod tests;
