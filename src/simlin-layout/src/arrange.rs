// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! A first arrangement of a connected diagram: drawn chains move as rigid
//! bodies, every other node freely, until the distance between any two nodes is
//! as near as it can be to the length of the path joining them (stress
//! minimization by stochastic gradient descent, Zheng, Pawar and Goodman,
//! "Graph Drawing by Stochastic Gradient Descent", IEEE TVCG 2019).
//!
//! It gives the optimizer a diagram whose large-scale shape already follows the
//! model's structure, which local moves cannot recover from a tangle.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{RngExt, SeedableRng};
use simlin_diagram::common::Point;

use super::scene::{Kind, Scene};

/// The length of a link between two nodes with short names.
const LINK_LENGTH: f64 = 92.0;
/// What each unit of the two names' widths adds to that.
const NAME_SHARE: f64 = 0.16;
/// Passes over every pair of nodes.
const PASSES: usize = 45;
/// Diagrams read better wide than tall: vertical distances settle this much
/// shorter than horizontal ones.
const FLATTEN: f64 = 0.82;
/// The page a node and its name are left to start with. A large model's paths
/// are short for how much there is on them, and a search that has to make room
/// before anything else runs out of time.
const ROOM: f64 = 13_000.0;

struct Visit {
    distance: f64,
    node: usize,
}

impl PartialEq for Visit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Visit {}
impl PartialOrd for Visit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Visit {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .distance
            .total_cmp(&self.distance)
            .then(other.node.cmp(&self.node))
    }
}

/// Every node's neighbors, with how far apart each pair is meant to be.
fn lengths(scene: &Scene) -> Vec<Vec<(usize, f64)>> {
    let n = scene.info.len();
    let mut out = vec![Vec::new(); n];
    let width = |i: usize| scene.info[i].labels.first().map_or(0.0, |l| l.w);
    for l in &scene.links {
        // A stock's link to its own flow follows the pipe.
        if scene.info[l.to].ends.contains(&Some(l.from)) {
            continue;
        }
        let d = LINK_LENGTH + NAME_SHARE * (width(l.from) + width(l.to));
        out[l.from].push((l.to, d));
        out[l.to].push((l.from, d));
    }
    for v in 0..n {
        for end in scene.info[v].ends.iter().flatten() {
            let (a, b) = (scene.nodes[v].c, scene.nodes[*end].c);
            let d = (a.x - b.x).hypot(a.y - b.y);
            out[v].push((*end, d));
            out[*end].push((v, d));
        }
    }
    out
}

fn distances(adjacent: &[Vec<(usize, f64)>], from: usize) -> Vec<f64> {
    let mut best = vec![f64::INFINITY; adjacent.len()];
    let mut heap = BinaryHeap::from([Visit {
        distance: 0.0,
        node: from,
    }]);
    best[from] = 0.0;
    while let Some(Visit { distance, node }) = heap.pop() {
        if distance > best[node] {
            continue;
        }
        for &(j, d) in &adjacent[node] {
            let next = distance + d;
            if next < best[j] {
                best[j] = next;
                heap.push(Visit {
                    distance: next,
                    node: j,
                });
            }
        }
    }
    best
}

/// Arrange the scene's nodes; chains keep the shape they were drawn with.
pub(crate) fn arrange(scene: &mut Scene, chains: &[Vec<usize>], seed: u64) {
    let n = scene.info.len();
    if n < 2 {
        return;
    }
    // What each node moves with.
    let mut body = vec![usize::MAX; n];
    let mut bodies: Vec<Vec<usize>> = Vec::new();
    let mut claim = |members: Vec<usize>, body: &mut Vec<usize>| {
        let id = bodies.len();
        for &m in &members {
            body[m] = id;
        }
        bodies.push(members);
    };
    for stocks in chains {
        let mut members = stocks.clone();
        for &s in stocks {
            for &f in &scene.node_flows[s] {
                members.push(f);
                for end in scene.info[f].ends.iter().flatten() {
                    members.push(*end);
                }
            }
        }
        members.sort_unstable();
        members.dedup();
        claim(members, &mut body);
    }
    for v in 0..n {
        if scene.info[v].kind == Kind::Valve && body[v] == usize::MAX {
            let mut members = vec![v];
            members.extend(scene.info[v].ends.iter().flatten());
            claim(members, &mut body);
        }
    }
    for i in 0..n {
        if body[i] == usize::MAX {
            claim(vec![i], &mut body);
        }
    }
    if bodies.len() < 2 {
        return;
    }

    let mut rng = StdRng::seed_from_u64(seed);
    let adjacent = lengths(scene);
    let mut pairs: Vec<(u32, u32, f64)> = Vec::new();
    for i in 0..n {
        if scene.info[i].kind == Kind::Cloud {
            continue;
        }
        let d = distances(&adjacent, i);
        for (j, &d) in d.iter().enumerate().skip(i + 1) {
            if scene.info[j].kind != Kind::Cloud && body[i] != body[j] && d.is_finite() {
                pairs.push((i as u32, j as u32, d.max(40.0)));
            }
        }
    }

    // Positions are kept in a space stretched vertically by `1 / FLATTEN`, so
    // that settling in it settles flatter in the drawn one.
    let mut shift: Vec<Point> = Vec::with_capacity(bodies.len());
    let spread = 70.0 * (n as f64).sqrt();
    for members in &bodies {
        let (mut cx, mut cy) = (0.0, 0.0);
        for &m in members {
            cx += scene.nodes[m].c.x;
            cy += scene.nodes[m].c.y;
        }
        let k = members.len() as f64;
        shift.push(Point {
            x: rng.random_range(-spread..=spread) - cx / k,
            y: rng.random_range(-spread..=spread) * FLATTEN - cy / k,
        });
    }
    let home: Vec<Point> = scene.nodes.iter().map(|node| node.c).collect();
    let mass: Vec<f64> = bodies.iter().map(|b| b.len() as f64).collect();

    let longest = pairs.iter().map(|p| p.2).fold(1.0, f64::max);
    let shortest = pairs.iter().map(|p| p.2).fold(longest, f64::min);
    let (eta_max, eta_min) = (longest * longest, 0.1 * shortest * shortest);
    let decay = (eta_max / eta_min).ln() / (PASSES as f64 - 1.0);
    for pass in 0..PASSES {
        let eta = eta_max * (-decay * pass as f64).exp();
        pairs.shuffle(&mut rng);
        for &(i, j, d) in &pairs {
            let (i, j) = (i as usize, j as usize);
            let (bi, bj) = (body[i], body[j]);
            let dx = (home[i].x + shift[bi].x) - (home[j].x + shift[bj].x);
            let dy = ((home[i].y + shift[bi].y) - (home[j].y + shift[bj].y)) / FLATTEN;
            let length = dx.hypot(dy).max(1e-6);
            let step = (eta / (d * d)).min(1.0) * (length - d) / length;
            let (mi, mj) = (mass[bi], mass[bj]);
            // A body answers for all its nodes, so each pull moves it by that
            // node's share.
            let (wi, wj) = (mj / (mi + mj) / mi, mi / (mi + mj) / mj);
            shift[bi].x -= step * dx * wi;
            shift[bi].y -= step * dy * wi * FLATTEN;
            shift[bj].x += step * dx * wj;
            shift[bj].y += step * dy * wj * FLATTEN;
        }
    }
    let centers: Vec<Point> = (0..n)
        .map(|i| Point {
            x: home[i].x + shift[body[i]].x,
            y: home[i].y + shift[body[i]].y,
        })
        .collect();
    let grow = crowding(&centers).max(1.0);
    let middle = Point {
        x: centers.iter().map(|c| c.x).sum::<f64>() / n as f64,
        y: centers.iter().map(|c| c.y).sum::<f64>() / n as f64,
    };
    for (members, by) in bodies.iter().zip(&mut shift) {
        let k = members.len() as f64;
        let cx = members.iter().map(|&m| home[m].x + by.x).sum::<f64>() / k;
        let cy = members.iter().map(|&m| home[m].y + by.y).sum::<f64>() / k;
        by.x += (cx - middle.x) * (grow - 1.0);
        by.y += (cy - middle.y) * (grow - 1.0);
    }
    for (members, by) in bodies.iter().zip(&shift) {
        let by = Point {
            x: by.x.round(),
            y: by.y.round(),
        };
        for &m in members {
            let node = &mut scene.nodes[m];
            node.c.x = (node.c.x + by.x).round();
            node.c.y = (node.c.y + by.y).round();
            for p in &mut node.pipe {
                p.x += by.x;
                p.y += by.y;
            }
        }
    }
}

/// How much wider and higher nodes at `centers` would have to be spread to have
/// `ROOM` each, going by the middle half of them each way.
fn crowding(centers: &[Point]) -> f64 {
    let spread = |of: fn(&Point) -> f64| {
        let mut at: Vec<f64> = centers.iter().map(of).collect();
        at.sort_by(f64::total_cmp);
        at[at.len() * 3 / 4] - at[at.len() / 4]
    };
    let taken = spread(|c| c.x) * spread(|c| c.y);
    (ROOM * centers.len() as f64 / 4.0 / taken.max(1.0))
        .sqrt()
        .min(6.0)
}
