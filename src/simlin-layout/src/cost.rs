// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! What a drawn diagram costs its reader.
//!
//! The cost is a sum of charges, each one thing a modeler would point at: a
//! name under a line, two links crossing, a loop that does not read as a loop,
//! a pipe with a bend in it. Crossing two links costs 1; every other charge is
//! set against that. The same code computes the total over a scene, the part
//! of it a change can affect (what the optimizer's inner loop asks), and the
//! located charges behind it (what the eval harness draws), so the three can
//! never disagree.

use std::collections::BTreeMap;

use simlin_base::datamodel::StockFlow;
use simlin_base::datamodel::view_element::LabelSide;
use simlin_diagram::common::{Point, Rect};

use super::scene::{Kind, Scene, dist, grown, length_inside, union, valve_segment, within};

/// The concerns the cost is made of.
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Term {
    /// Two shapes, or a shape and a pipe, on or against each other.
    Shapes,
    /// A name on or against another name, a shape or a pipe.
    Names,
    /// A link under a shape it does not join.
    LinkUnderShape,
    /// A link through a name.
    LinkThroughName,
    /// Two links crossing.
    Crossings,
    /// A link crossing a pipe or running along it, or two pipes meeting.
    Pipes,
    /// Links leaving or reaching a node too close in direction to tell apart.
    Angles,
    /// Links too short to show their arrow, or long to follow.
    LinkLength,
    /// Links bowed more than their job asks for.
    LinkBow,
    /// Feedback loops that do not read as loops.
    Loops,
    /// Pipes that bend, run backwards, or are cramped or stretched.
    Flows,
    /// Names on an unusual side, or wrapped more than they need.
    NamePlacement,
    /// Related nodes that share neither a row nor a column.
    Alignment,
    /// The page the diagram takes, and its proportions.
    Extent,
    /// Variables drawn again as ghosts.
    Ghosts,
}

pub const TERMS: [Term; 15] = [
    Term::Shapes,
    Term::Names,
    Term::LinkUnderShape,
    Term::LinkThroughName,
    Term::Crossings,
    Term::Pipes,
    Term::Angles,
    Term::LinkLength,
    Term::LinkBow,
    Term::Loops,
    Term::Flows,
    Term::NamePlacement,
    Term::Alignment,
    Term::Extent,
    Term::Ghosts,
];

/// Where charges go: summed (the optimizer), or recorded with their places.
pub(crate) trait Sink {
    fn charge(&mut self, term: Term, amount: f64, at: impl FnOnce() -> Rect);
}

impl Sink for f64 {
    #[inline]
    fn charge(&mut self, _: Term, amount: f64, _: impl FnOnce() -> Rect) {
        *self += amount;
    }
}

/// One charge: how much for what, and where on the diagram
/// (`[left, top, right, bottom]`; a point is a region of no size).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Charge {
    pub term: Term,
    pub amount: f64,
    pub region: [f64; 4],
}

/// What a diagram costs its reader, by concern: each term's charges summed over
/// the diagram and divided by the variables it draws, so that diagrams of
/// different sizes compare. A term with no charges has no entry.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cost {
    pub terms: BTreeMap<Term, f64>,
}

impl Cost {
    pub fn total(&self) -> f64 {
        self.terms.values().sum()
    }

    pub fn term(&self, term: Term) -> f64 {
        self.terms.get(&term).copied().unwrap_or(0.0)
    }
}

/// Every charge made.
#[derive(Default)]
struct Ledger {
    charges: Vec<Charge>,
}

impl Sink for Ledger {
    fn charge(&mut self, term: Term, amount: f64, at: impl FnOnce() -> Rect) {
        if amount != 0.0 {
            let r = at();
            self.charges.push(Charge {
                term,
                amount,
                region: [r.left, r.top, r.right, r.bottom],
            });
        }
    }
}

/// A clearance rule: nothing at `clear` or more apart, `touch` when touching,
/// and up to `cover` more as one covers the other by `depth`.
struct Clearance {
    clear: f64,
    touch: f64,
    cover: f64,
    depth: f64,
}

const SHAPE_SHAPE: Clearance = Clearance {
    clear: 22.0,
    touch: 0.6,
    cover: 4.0,
    depth: 16.0,
};
const SHAPE_PIPE: Clearance = Clearance {
    clear: 12.0,
    touch: 0.5,
    cover: 3.0,
    depth: 8.0,
};
const NAME_SHAPE: Clearance = Clearance {
    clear: 6.0,
    touch: 0.3,
    cover: 2.2,
    depth: 10.0,
};
const NAME_NAME: Clearance = Clearance {
    clear: 7.0,
    touch: 0.3,
    cover: 2.2,
    depth: 10.0,
};
const NAME_PIPE: Clearance = Clearance {
    clear: 4.0,
    touch: 0.25,
    cover: 1.6,
    depth: 6.0,
};
const PIPE_PIPE: Clearance = Clearance {
    clear: 16.0,
    touch: 1.2,
    cover: 2.0,
    depth: 4.0,
};

/// The widest of the clearances above: boxes further apart than this never
/// charge each other.
pub(crate) const REACH: f64 = 22.0;

impl Clearance {
    #[inline]
    fn cost(&self, a: &Rect, b: &Rect) -> f64 {
        let dx = (a.left - b.right).max(b.left - a.right);
        if dx >= self.clear {
            return 0.0;
        }
        let dy = (a.top - b.bottom).max(b.top - a.bottom);
        if dy >= self.clear {
            return 0.0;
        }
        let gap = if dx > 0.0 && dy > 0.0 {
            dist(dx, dy)
        } else {
            dx.max(dy)
        };
        if gap >= self.clear {
            0.0
        } else if gap >= 0.0 {
            let d = 1.0 - gap / self.clear;
            self.touch * d * d
        } else {
            self.touch + self.cover * (-gap / self.depth).min(1.0)
        }
    }
}

// Links under things.
const UNDER_SHAPE: f64 = 2.4;
const UNDER_SHAPE_LEN: f64 = 16.0;
const THROUGH_NAME: f64 = 1.1;
const THROUGH_NAME_LEN: f64 = 12.0;
/// A link out of a node through its own name, and one into it (whose
/// arrowhead the name hides).
const OWN_NAME_OUT: f64 = 0.55;
const OWN_NAME_IN: f64 = 0.85;

/// An arrowhead under a name's halo.
const HIDDEN_ARROW: f64 = 0.9;
/// Half the size of an arrowhead.
const ARROW: f64 = 5.0;

const CROSSING: f64 = 1.0;
/// More for two links crossing at a glancing angle.
const GLANCING: f64 = 0.7;
const PIPE_CROSSING: f64 = 1.1;
const PIPE_ALONG: f64 = 1.4;
const PIPES_CROSSING: f64 = 2.5;
/// Around a node two lines both join, their meeting is not a crossing.
const SHARED_MARGIN: f64 = 7.0;

const ANGLE: f64 = 0.45;
const ANGLE_MIN: f64 = 30.0;

const SHORT_LINK: f64 = 1.2;
const SHORT_LINK_LEN: f64 = 42.0;
const LINK_PER_PX: f64 = 0.0013;
const LONG_LINK_LEN: f64 = 230.0;
const LONG_LINK: f64 = 0.5;

const LOOP: f64 = 1.0;

const BEND: f64 = 0.8;
/// A pipe running right to left, and one between stocks running up or down.
const BACKWARD: f64 = 0.3;
const UPRIGHT: f64 = 0.45;
/// A stock filled, but from nowhere on its left; drained, but nowhere to its
/// right.
const NO_LEFT_INFLOW: f64 = 1.3;
const NO_RIGHT_OUTFLOW: f64 = 1.3;
/// A pipe meeting a stock off the middle of a face it has to itself.
const OFF_CENTER: f64 = 0.7;
const HALF_PIPE_MIN: f64 = 40.0;
const HALF_PIPE_MAX: f64 = 62.0;

const ALIGN: f64 = 0.25;
/// Names of two stocks joined by a flow on different sides.
const MIXED_SIDES: f64 = 0.06;
/// Two centers this close on an axis share a row or a column.
pub(crate) const ALIGN_TOLERANCE: f64 = 0.5;

/// A variable drawn a second time, which a reader has to look up.
pub(crate) const GHOST: f64 = 0.9;

/// Page area one drawn node comfortably takes.
const NODE_PAGE: f64 = 13_000.0;
const EXTENT: f64 = 0.1;
/// Each unit a diagram reaches past the corner of the page it stands on.
const OFF_PAGE: f64 = 0.003;

impl Scene {
    /// Every charge of the whole scene.
    pub(crate) fn charge_all<S: Sink>(&self, sink: &mut S) {
        let n = self.nodes.len();
        for i in 0..n {
            for j in (i + 1)..n {
                self.charge_nodes(i, j, sink);
            }
            for k in 0..self.links.len() {
                self.charge_link_node(k, i, sink);
            }
            self.charge_node(i, sink);
            self.charge_angles(i, sink);
            self.charge_stock(i, sink);
            for &j in &self.partners[i] {
                if i < j {
                    self.charge_alignment(i, j, sink);
                }
            }
        }
        for k in 0..self.links.len() {
            for m in (k + 1)..self.links.len() {
                self.charge_links(k, m, sink);
            }
            self.charge_link(k, sink);
        }
        for l in 0..self.loops.len() {
            self.charge_loop(l, sink);
        }
        self.charge_extent(sink);
    }

    pub(crate) fn total(&self) -> f64 {
        let mut sum = 0.0;
        self.charge_all(&mut sum);
        sum
    }

    /// Variables drawn: the size a cost is read against.
    pub(crate) fn variables(&self) -> usize {
        self.info
            .iter()
            .filter(|i| !matches!(i.kind, Kind::Cloud | Kind::Alias))
            .count()
    }

    /// Whether `a` and `b` are a flow and what its pipe attaches to.
    #[inline]
    fn joined(&self, a: usize, b: usize) -> bool {
        self.info[a].ends.contains(&Some(b)) || self.info[b].ends.contains(&Some(a))
    }

    /// Two nodes against each other: their shapes, names and pipes.
    pub(crate) fn charge_nodes<S: Sink>(&self, a: usize, b: usize, sink: &mut S) {
        if !within(&self.node_box[a], &self.node_box[b], REACH) {
            return;
        }
        // Whichever is asked after first: rounding may tell the two apart where
        // two lines meet exactly at a point of one.
        let (a, b) = (a.min(b), a.max(b));
        let (na, nb) = (&self.nodes[a], &self.nodes[b]);
        let joined = self.joined(a, b);
        if !joined {
            let c = SHAPE_SHAPE.cost(&na.shape, &nb.shape);
            if c > 0.0 {
                sink.charge(Term::Shapes, c, || union(na.shape, nb.shape));
            }
        }
        for (x, y) in [(na, nb), (nb, na)] {
            if let Some(label) = &x.label {
                let c = NAME_SHAPE.cost(label, &y.shape);
                if c > 0.0 {
                    sink.charge(Term::Names, c, || *label);
                }
                for w in y.pipe.windows(2) {
                    let seg = segment_box(w);
                    let c = NAME_PIPE.cost(label, &seg);
                    if c > 0.0 {
                        sink.charge(Term::Names, c, || *label);
                    }
                }
            }
            if !joined {
                for w in y.pipe.windows(2) {
                    let c = SHAPE_PIPE.cost(&x.shape, &segment_box(w));
                    if c > 0.0 {
                        sink.charge(Term::Shapes, c, || x.shape);
                    }
                }
            }
        }
        if let (Some(la), Some(lb)) = (&na.label, &nb.label) {
            let c = NAME_NAME.cost(la, lb);
            if c > 0.0 {
                sink.charge(Term::Names, c, || union(*la, *lb));
            }
        }
        if !na.pipe.is_empty() && !nb.pipe.is_empty() {
            for u in na.pipe.windows(2) {
                for v in nb.pipe.windows(2) {
                    if let Some(p) = crossing(&u[0], &u[1], &v[0], &v[1]) {
                        sink.charge(Term::Pipes, PIPES_CROSSING, || at_point(p));
                    } else {
                        let c = PIPE_PIPE.cost(&segment_box(u), &segment_box(v));
                        if c > 0.0 {
                            sink.charge(Term::Pipes, c, || union(segment_box(u), segment_box(v)));
                        }
                    }
                }
            }
        }
    }

    /// A link against a node: its shape, its name and its pipe.
    pub(crate) fn charge_link_node<S: Sink>(&self, k: usize, i: usize, sink: &mut S) {
        let bounds = &self.link_box[k];
        if !within(bounds, &self.node_box[i], 6.0) {
            return;
        }
        let link = &self.links[k];
        let node = &self.nodes[i];
        let pts = link.points();
        let own = if link.from == i {
            Some(OWN_NAME_OUT)
        } else if link.to == i {
            Some(OWN_NAME_IN)
        } else {
            None
        };
        if own.is_none() {
            let r = grown(&node.shape, 3.0);
            if within(bounds, &r, 0.0) {
                let inside = length_inside(pts, &r);
                if inside > 0.0 {
                    let c = UNDER_SHAPE * (inside / UNDER_SHAPE_LEN).min(1.0);
                    sink.charge(Term::LinkUnderShape, c, || node.shape);
                }
            }
        }
        if let Some(label) = &node.label {
            // The halo behind a name fades what it covers; an arrowhead faded
            // is a direction lost.
            let halo = grown(label, 2.0);
            if within(&halo, &self.nodes[link.to].shape, 2.0 * ARROW)
                && let Some(r) = intersection(&halo, &self.arrow_box(link))
            {
                let hidden = ((r.right - r.left) * (r.bottom - r.top)) / (ARROW * ARROW * 4.0);
                sink.charge(Term::LinkThroughName, HIDDEN_ARROW * hidden, || *label);
            }
            let text = grown(label, 1.0);
            if within(bounds, &text, 0.0) {
                let inside = length_inside(pts, &text);
                if inside > 0.0 {
                    let c =
                        own.unwrap_or(THROUGH_NAME) * (inside / THROUGH_NAME_LEN).clamp(0.0, 1.3);
                    sink.charge(Term::LinkThroughName, c, || *label);
                }
            }
        }
        if !node.pipe.is_empty() {
            self.charge_link_pipe(k, i, sink);
        }
    }

    /// The box of a link's arrowhead.
    #[inline]
    fn arrow_box(&self, link: &super::scene::Link) -> Rect {
        let c = self.front(link.to);
        let (hw, hh) = self.info[link.to].kind.half_size();
        // The direction the link arrives from.
        let from = link.pts[link.n - 2];
        let (dx, dy) = (from.x - c.x, from.y - c.y);
        let d = dist(dx, dy).max(1e-9);
        let (ux, uy) = (dx / d, dy / d);
        let edge = match self.info[link.to].kind {
            Kind::Stock | Kind::Module => (hw / ux.abs().max(1e-9)).min(hh / uy.abs().max(1e-9)),
            _ => hw,
        };
        let at = edge + ARROW;
        super::scene::rect_around(
            Point {
                x: c.x + ux * at,
                y: c.y + uy * at,
            },
            ARROW,
            ARROW,
        )
    }

    /// A link crossing a pipe, or running along it.
    fn charge_link_pipe<S: Sink>(&self, k: usize, valve: usize, sink: &mut S) {
        let link = &self.links[k];
        let node = &self.nodes[valve];
        let pts = link.points();
        // Around the elements the link and the pipe both join, meeting is how
        // they are drawn.
        let mut shared: [Option<Rect>; 2] = [None, None];
        for (slot, end) in shared.iter_mut().zip([link.from, link.to]) {
            if end == valve || self.info[valve].ends.contains(&Some(end)) {
                *slot = Some(grown(&self.nodes[end].shape, SHARED_MARGIN));
            }
        }
        let in_shared = |p: Point| {
            shared
                .iter()
                .flatten()
                .any(|r| p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom)
        };
        let mut along = 0.0;
        for w in node.pipe.windows(2) {
            let near = grown(&segment_box(w), 5.0);
            if !within(&self.link_box[k], &near, 0.0) {
                continue;
            }
            let mut crossed = 0.0;
            for s in pts.windows(2) {
                if let Some(p) = crossing(&s[0], &s[1], &w[0], &w[1])
                    && !in_shared(p)
                {
                    crossed += 1.0;
                    sink.charge(Term::Pipes, PIPE_CROSSING, || at_point(p));
                }
            }
            let mut inside = length_inside(pts, &near);
            if inside > 0.0 {
                for r in shared.iter().flatten() {
                    if let Some(both) = intersection(&near, r) {
                        inside -= length_inside(pts, &both);
                    }
                }
                along += (inside - 20.0 * crossed).max(0.0);
            }
        }
        if along > 8.0 {
            let c = PIPE_ALONG * ((along - 8.0) / 26.0).min(1.4);
            sink.charge(Term::Pipes, c, || self.node_box[valve]);
        }
    }

    /// Two links against each other.
    pub(crate) fn charge_links<S: Sink>(&self, k: usize, m: usize, sink: &mut S) {
        if !within(&self.link_box[k], &self.link_box[m], 0.0) {
            return;
        }
        let (k, m) = (k.min(m), k.max(m));
        let (a, b) = (&self.links[k], &self.links[m]);
        let mut shared: [Option<Rect>; 2] = [None, None];
        let mut count = 0;
        for end in [a.from, a.to] {
            if end == b.from || end == b.to {
                shared[count] = Some(grown(&self.nodes[end].shape, 1.0));
                count += 1;
            }
        }
        if count == 2 {
            // Both directions of a mutual dependency: one curve each way.
            if a.from == b.to && (a.bow * b.bow <= 0.0 || (a.bow + b.bow).abs() < 50.0) {
                sink.charge(Term::Angles, 0.6, || self.link_box[k]);
            }
            return;
        }
        for u in a.points().windows(2) {
            let ub = segment_bounds(u);
            if !within(&ub, &self.link_box[m], 0.0) {
                continue;
            }
            for v in b.points().windows(2) {
                let Some(p) = crossing(&u[0], &u[1], &v[0], &v[1]) else {
                    continue;
                };
                if shared
                    .iter()
                    .flatten()
                    .any(|r| p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom)
                {
                    continue;
                }
                let (ux, uy) = (u[1].x - u[0].x, u[1].y - u[0].y);
                let (vx, vy) = (v[1].x - v[0].x, v[1].y - v[0].y);
                let sin = (ux * vy - uy * vx).abs() / (dist(ux, uy) * dist(vx, vy)).max(1e-9);
                let c = CROSSING + GLANCING * (1.0 - sin) * (1.0 - sin);
                sink.charge(Term::Crossings, c, || at_point(p));
            }
        }
    }

    /// What a node costs by itself: its name's place, and a flow's pipe.
    pub(crate) fn charge_node<S: Sink>(&self, i: usize, sink: &mut S) {
        let node = &self.nodes[i];
        let info = &self.info[i];
        if info.kind == Kind::Alias {
            sink.charge(Term::Ghosts, GHOST, || node.shape);
        }
        if let (Some(variant), Some(label)) = (self.label_variant(i), node.label) {
            let mut c = match (info.kind, node.side) {
                (Kind::Stock, LabelSide::Top | LabelSide::Bottom) => 0.0,
                (Kind::Stock, LabelSide::Center) => 0.0,
                (Kind::Stock, _) => 0.14,
                (_, LabelSide::Bottom) => 0.0,
                (_, LabelSide::Top) => 0.02,
                (_, LabelSide::Right) => 0.03,
                (_, LabelSide::Left) => 0.04,
                (_, LabelSide::Center) => 0.3,
            };
            c += match variant.lines {
                1 => ((variant.w - 90.0) / 100.0).max(0.0) * 0.25,
                lines => 0.02 + 0.04 * (lines as f64 - 1.0),
            };
            if c > 0.0 {
                sink.charge(Term::NamePlacement, c, || label);
            }
        }
        if node.pipe.len() < 2 {
            return;
        }
        // A name written over its own pipe.
        if let Some(label) = node.label {
            let inside = length_inside(&node.pipe, &grown(&label, -1.0));
            if inside > 0.0 {
                let c = THROUGH_NAME * (inside / THROUGH_NAME_LEN).min(1.3);
                sink.charge(Term::LinkThroughName, c, || label);
            }
        }
        let mut c = 0.0;
        for w in node.pipe.windows(3) {
            let (ax, ay) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let (bx, by) = (w[2].x - w[1].x, w[2].y - w[1].y);
            if (ax * by - ay * bx).abs() > 1e-6 {
                c += BEND;
            }
        }
        let (first, last) = (node.pipe[0], node.pipe[node.pipe.len() - 1]);
        let (dx, dy) = (last.x - first.x, last.y - first.y);
        let between_stocks = info
            .ends
            .iter()
            .all(|e| e.is_some_and(|j| self.info[j].kind == Kind::Stock));
        if dx.abs() >= dy.abs() {
            if dx < 0.0 {
                c += BACKWARD;
            }
        } else if between_stocks {
            c += UPRIGHT;
        }
        // Room on both sides of the valve for its circle and the arrowhead, and
        // no more pipe than that asks for.
        let at = valve_segment(&node.pipe, node.c);
        let mut upstream = dist(node.c.x - node.pipe[at].x, node.c.y - node.pipe[at].y);
        for w in node.pipe[..=at].windows(2) {
            upstream += dist(w[1].x - w[0].x, w[1].y - w[0].y);
        }
        let total: f64 = node
            .pipe
            .windows(2)
            .map(|w| dist(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum();
        for (half, end) in [(upstream, 0), (total - upstream, 1)] {
            // A cloud's end of the pipe is hidden under the cloud.
            let hidden = match info.ends[end] {
                Some(j) if self.info[j].kind == Kind::Cloud => Kind::Cloud.half_size().0,
                _ => 0.0,
            };
            let visible = half - hidden;
            if visible < HALF_PIPE_MIN {
                let d = 1.0 - visible / HALF_PIPE_MIN;
                c += 1.2 * d * d;
            } else if visible > HALF_PIPE_MAX {
                let d = (visible - HALF_PIPE_MAX) / HALF_PIPE_MAX;
                c += 0.1 * d.min(1.0) * d.min(1.0) + 0.08 * d;
            }
        }
        // The valve on a corner.
        for p in &node.pipe[1..node.pipe.len() - 1] {
            let d = dist(p.x - node.c.x, p.y - node.c.y);
            if d < 18.0 {
                c += 0.8 * (1.0 - d / 18.0);
            }
        }
        // A segment through the body of a stock the pipe joins.
        for end in info.ends.iter().flatten() {
            if self.info[*end].kind == Kind::Stock {
                let body = grown(&self.nodes[*end].shape, -1.0);
                let inside = length_inside(&node.pipe, &body);
                if inside > 0.0 {
                    c += 3.0 * (inside / 10.0).min(1.0);
                }
            }
        }
        if c > 0.0 {
            sink.charge(Term::Flows, c, || self.node_box[i]);
        }
    }

    /// How a stock's flows enter and leave it: a chain reads left to right, in
    /// and out through the middles of its stocks' sides.
    pub(crate) fn charge_stock<S: Sink>(&self, i: usize, sink: &mut S) {
        if self.info[i].kind != Kind::Stock || self.node_flows[i].is_empty() {
            return;
        }
        let c = self.nodes[i].c;
        let (hw, hh) = Kind::Stock.half_size();
        let (mut inflows, mut left, mut outflows, mut right) = (0, 0, 0, 0);
        // Pipes on each face, and how far off its middle the last one is.
        let mut faces = [(0u32, 0.0f64); 4];
        let mut cost = 0.0;
        for &f in &self.node_flows[i] {
            let pipe = &self.nodes[f].pipe;
            for (end, p) in [(0, pipe.first()), (1, pipe.last())] {
                let Some(p) = p.filter(|_| self.info[f].ends[end] == Some(i)) else {
                    continue;
                };
                let (dx, dy) = (p.x - c.x, p.y - c.y);
                // Which face, by the nearer edge.
                let side = (dx.abs() - hw).abs() <= (dy.abs() - hh).abs();
                let (face, off) = match side {
                    true => (usize::from(dx > 0.0), dy),
                    false => (2 + usize::from(dy > 0.0), dx),
                };
                faces[face].0 += 1;
                faces[face].1 = off;
                if end == 1 {
                    inflows += 1;
                    left += u32::from(face == 0);
                } else {
                    outflows += 1;
                    right += u32::from(face == 1);
                }
            }
        }
        for (count, off) in faces {
            if count == 1 && off.abs() > 1.0 {
                cost += OFF_CENTER * (off.abs() / 8.0).min(1.0);
            }
        }
        if inflows > 0 && left == 0 {
            cost += NO_LEFT_INFLOW;
        }
        if outflows > 0 && right == 0 {
            cost += NO_RIGHT_OUTFLOW;
        }
        if cost > 0.0 {
            sink.charge(Term::Flows, cost, || self.nodes[i].shape);
        }
    }

    /// How well the lines at a node can be told apart by direction.
    pub(crate) fn charge_angles<S: Sink>(&self, i: usize, sink: &mut S) {
        let incident = &self.node_links[i];
        if incident.is_empty() {
            return;
        }
        // Directions out of the node, in degrees: links first, then pipes.
        let mut dirs: [f64; 48] = [0.0; 48];
        let mut count = 0;
        for &k in incident {
            if count == dirs.len() {
                break;
            }
            let l = &self.links[k];
            let bow = if l.is_straight() { 0.0 } else { l.bow };
            dirs[count] = if l.from == i {
                l.chord + bow
            } else {
                l.chord - bow + 180.0
            };
            count += 1;
        }
        let links = count;
        match self.info[i].kind {
            Kind::Valve => {
                let pipe = &self.nodes[i].pipe;
                if pipe.len() >= 2 {
                    let at = valve_segment(pipe, self.nodes[i].c);
                    let d = (pipe[at + 1].y - pipe[at].y)
                        .atan2(pipe[at + 1].x - pipe[at].x)
                        .to_degrees();
                    for d in [d, d + 180.0] {
                        if count < dirs.len() {
                            dirs[count] = d;
                            count += 1;
                        }
                    }
                }
            }
            Kind::Stock => {
                let c = self.nodes[i].c;
                for &f in &self.node_flows[i] {
                    let pipe = &self.nodes[f].pipe;
                    for (end, p) in [(0, pipe.first()), (1, pipe.last())] {
                        if self.info[f].ends[end] == Some(i)
                            && let Some(p) = p
                            && count < dirs.len()
                        {
                            dirs[count] = (p.y - c.y).atan2(p.x - c.x).to_degrees();
                            count += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        // A hub cannot spread many links further apart than the circle allows.
        let floor = ANGLE_MIN.min(0.6 * 360.0 / links.max(1) as f64);
        let mut c = 0.0;
        for a in 0..links {
            for b in (a + 1)..count {
                let mut d = (dirs[a] - dirs[b]).abs() % 360.0;
                if d > 180.0 {
                    d = 360.0 - d;
                }
                if d < floor {
                    let t = 1.0 - d / floor;
                    c += ANGLE * t * t;
                }
            }
        }
        if c > 0.0 {
            sink.charge(Term::Angles, c, || self.nodes[i].shape);
        }
    }

    /// What a link costs by itself: its length and its bow.
    pub(crate) fn charge_link<S: Sink>(&self, k: usize, sink: &mut S) {
        let l = &self.links[k];
        if self.info[l.to].arrayed {
            // The copies behind the front one, below it and to its right, hide
            // an arrowhead that arrives from there.
            let from = l.pts[l.n - 2];
            let c = self.front(l.to);
            let (dx, dy) = (from.x - c.x, from.y - c.y);
            let behind = (dx + dy) / dist(dx, dy).max(1e-9);
            if behind > 0.0 {
                sink.charge(Term::LinkUnderShape, 0.8 * behind.min(1.0), || {
                    self.nodes[l.to].shape
                });
            }
        }
        let mut c = LINK_PER_PX * l.visible;
        if l.visible < SHORT_LINK_LEN {
            let d = 1.0 - l.visible / SHORT_LINK_LEN;
            c += SHORT_LINK * d * d;
        } else if l.visible > LONG_LINK_LEN {
            let d = (l.visible - LONG_LINK_LEN) / LONG_LINK_LEN;
            c += LONG_LINK * if d < 1.0 { d * d } else { 2.0 * d - 1.0 };
        }
        sink.charge(Term::LinkLength, c, || self.link_box[k]);

        let bow = if l.is_straight() { 0.0 } else { l.bow.abs() };
        let beyond = ((bow - 62.0) / 25.0).max(0.0);
        let mut c = 0.12 * beyond * beyond;
        if self.info[l.to].kind == Kind::Valve && self.info[l.to].ends.contains(&Some(l.from)) {
            // A stock's link to its own flow: the arc over the pipe.
            let d = (bow - 46.0) / 30.0;
            c += 0.14 * d * d;
        } else if self.link_loops[k].is_empty() {
            c += 0.05 * (bow / 40.0) * (bow / 40.0);
        } else {
            let d = ((bow - 30.0) / 40.0).abs();
            c += 0.03 * d * d;
        }
        if c > 0.0 {
            sink.charge(Term::LinkBow, c, || self.link_box[k]);
        }
    }

    /// How far a loop, as drawn, is from a circle.
    pub(crate) fn charge_loop<S: Sink>(&self, l: usize, sink: &mut S) {
        let cycle = &self.loops[l];
        // A stock's link to its own flow and back along the pipe is a lens, and
        // two mutual links are another: their bows are charged on their own.
        if cycle.len() < 3 {
            return;
        }
        let mut pts: Vec<Point> = Vec::with_capacity(cycle.len() * 11);
        for step in cycle {
            self.step_points(step, &mut pts);
        }
        let n = pts.len();
        let (mut area, mut perimeter) = (0.0, 0.0);
        for i in 0..n {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            area += p.x * q.y - q.x * p.y;
            perimeter += dist(q.x - p.x, q.y - p.y);
        }
        if perimeter < 1e-9 {
            return;
        }
        let roundness =
            (2.0 * std::f64::consts::PI * area.abs() / (perimeter * perimeter)).clamp(0.0, 1.0);
        let c = LOOP * self.loop_scale() * (1.0 - roundness);
        sink.charge(Term::Loops, c, || super::scene::bounds_of(&pts));
    }

    /// Loops past the number a diagram this size can show as shapes count for
    /// less each.
    fn loop_scale(&self) -> f64 {
        let shown = self.loops.len().max(1) as f64;
        (0.5 * self.nodes.len() as f64 / shown).min(1.0)
    }

    pub(crate) fn charge_alignment<S: Sink>(&self, i: usize, j: usize, sink: &mut S) {
        if self.info[i].kind == Kind::Stock
            && self.info[j].kind == Kind::Stock
            && self.nodes[i].side != self.nodes[j].side
            && self.node_flows[i]
                .iter()
                .any(|&f| self.info[f].ends.contains(&Some(j)))
        {
            sink.charge(Term::NamePlacement, MIXED_SIDES, || self.nodes[i].shape);
        }
        let (a, b) = (self.nodes[i].c, self.nodes[j].c);
        if (a.x - b.x).abs() <= ALIGN_TOLERANCE || (a.y - b.y).abs() <= ALIGN_TOLERANCE {
            return;
        }
        let degree = self.partners[i].len().min(self.partners[j].len());
        let c = ALIGN / (2.0 + degree as f64);
        sink.charge(Term::Alignment, c, || self.nodes[i].shape);
    }

    /// The page the diagram takes.
    pub(crate) fn charge_extent<S: Sink>(&self, sink: &mut S) {
        if let Some(page) = self.page() {
            sink.charge(Term::Extent, self.page_cost(&page), || page);
        }
    }

    pub(crate) fn page_cost(&self, page: &Rect) -> f64 {
        let (w, h) = (page.right - page.left, page.bottom - page.top);
        let n = self.nodes.len() as f64;
        let mut c = EXTENT * w * h / NODE_PAGE;
        if n > 3.0 {
            let tall = (h / w.max(1.0) - 1.0).max(0.0);
            let wide = (w / h.max(1.0) - 2.6).max(0.0);
            c += EXTENT * n * (0.5 * tall.min(2.0) + 0.15 * wide.min(4.0));
        }
        if let Some(corner) = self.corner {
            let past = (corner.x - page.left).max(0.0) + (corner.y - page.top).max(0.0);
            c += OFF_PAGE * past;
        }
        c
    }

    pub(crate) fn page(&self) -> Option<Rect> {
        self.node_box
            .iter()
            .chain(&self.link_box)
            .copied()
            .reduce(union)
    }
}

/// What a view costs its reader, per variable it draws.
pub fn view_cost(view: &StockFlow, is_arrayed: &dyn Fn(&str) -> bool) -> Cost {
    read_view(view, is_arrayed).0
}

/// What a view costs its reader, and every charge behind that, located on the
/// diagram.
pub fn read_view(view: &StockFlow, is_arrayed: &dyn Fn(&str) -> bool) -> (Cost, Vec<Charge>) {
    let scene = Scene::from_elements(&view.elements, is_arrayed);
    let mut ledger = Ledger::default();
    scene.charge_all(&mut ledger);
    let variables = scene.variables().max(1) as f64;
    let mut cost = Cost::default();
    for charge in &ledger.charges {
        *cost.terms.entry(charge.term).or_default() += charge.amount / variables;
    }
    (cost, ledger.charges)
}

/// The steps of a loop that touch node `i`'s pipe, or any link of `i`'s: the
/// loops a move of `i` can change.
pub(crate) fn loops_touched(scene: &Scene, nodes: &[usize], links: &[usize], out: &mut Vec<usize>) {
    out.clear();
    for &i in nodes {
        out.extend_from_slice(&scene.node_loops[i]);
        // A stock's loops run along the pipes attached to it.
        for &f in &scene.node_flows[i] {
            out.extend_from_slice(&scene.node_loops[f]);
        }
    }
    for &k in links {
        out.extend_from_slice(&scene.link_loops[k]);
    }
    out.sort_unstable();
    out.dedup();
}

fn at_point(p: Point) -> Rect {
    Rect {
        left: p.x,
        right: p.x,
        top: p.y,
        bottom: p.y,
    }
}

#[inline]
fn segment_bounds(w: &[Point]) -> Rect {
    Rect {
        left: w[0].x.min(w[1].x),
        right: w[0].x.max(w[1].x),
        top: w[0].y.min(w[1].y),
        bottom: w[0].y.max(w[1].y),
    }
}

/// A pipe segment as drawn, 4 units thick.
#[inline]
fn segment_box(w: &[Point]) -> Rect {
    grown(&segment_bounds(w), 2.0)
}

fn intersection(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = Rect {
        left: a.left.max(b.left),
        right: a.right.min(b.right),
        top: a.top.max(b.top),
        bottom: a.bottom.min(b.bottom),
    };
    (r.left < r.right && r.top < r.bottom).then_some(r)
}

/// Where two segments properly cross.
#[inline]
pub(crate) fn crossing(a: &Point, b: &Point, c: &Point, d: &Point) -> Option<Point> {
    let (ux, uy) = (b.x - a.x, b.y - a.y);
    let (vx, vy) = (d.x - c.x, d.y - c.y);
    let den = ux * vy - uy * vx;
    if den.abs() < 1e-12 {
        return None;
    }
    let (wx, wy) = (c.x - a.x, c.y - a.y);
    let t = (wx * vy - wy * vx) / den;
    let u = (wx * uy - wy * ux) / den;
    // Half-open, so a curve passing exactly through another's sample vertex
    // crosses it once.
    ((0.0..1.0).contains(&t) && (0.0..1.0).contains(&u)).then_some(Point {
        x: a.x + t * ux,
        y: a.y + t * uy,
    })
}

#[cfg(test)]
#[path = "cost_tests.rs"]
mod tests;
