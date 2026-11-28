// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! The drawn scene of a stock-and-flow diagram, in the form the quality cost
//! (`cost`) is computed over and the optimizer (`anneal`) moves things in.
//!
//! A scene holds what the renderer draws and nothing else: shapes at their drawn
//! size, names at the width the diagram font gives them, pipes as their
//! polylines, and links as the arcs `diagram::connector` draws. It is built
//! from any view -- hand-drawn, imported or generated -- so a diagram's score
//! is a property of the picture, whoever made it.

use std::collections::{BTreeSet, HashMap, VecDeque};

use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::{LabelSide, LinkShape};
use simlin_diagram::common::{Point, Rect, display_name};
use simlin_diagram::constants::{
    ARRAYED_OFFSET, AUX_RADIUS, CLOUD_RADIUS, MODULE_HEIGHT, MODULE_WIDTH, STOCK_HEIGHT,
    STOCK_WIDTH, STRAIGHT_LINE_MAX,
};

use super::text::estimate_text_width;

/// Height of one label line.
const LABEL_LINE: f64 = 14.0;
/// Gap the renderer leaves between a shape and its label.
const LABEL_GAP: f64 = 4.0;

/// Straight segments an arc is sampled with.
pub(crate) const ARC_SEGMENTS: usize = 10;
pub(crate) const MAX_LINK_POINTS: usize = ARC_SEGMENTS + 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Stock,
    /// A flow: its valve is the node, its pipe hangs off it.
    Valve,
    Cloud,
    Aux,
    Module,
    Alias,
}

impl Kind {
    /// Half the drawn width and height.
    pub(crate) fn half_size(self) -> (f64, f64) {
        match self {
            Kind::Stock => (STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0),
            Kind::Module => (MODULE_WIDTH / 2.0, MODULE_HEIGHT / 2.0),
            Kind::Cloud => (CLOUD_RADIUS, CLOUD_RADIUS),
            Kind::Valve | Kind::Aux | Kind::Alias => (AUX_RADIUS, AUX_RADIUS),
        }
    }
}

/// One way of breaking a name into lines, and its drawn size.
#[derive(Clone, Debug)]
pub(crate) struct LabelVariant {
    /// The name as a view element stores it.
    pub(crate) name: String,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) lines: usize,
}

impl LabelVariant {
    pub(crate) fn new(name: &str) -> Self {
        let shown = display_name(name);
        let lines: Vec<&str> = shown.split('\n').collect();
        let w = lines
            .iter()
            .map(|l| estimate_text_width(l))
            .fold(0.0, f64::max)
            + 2.0;
        LabelVariant {
            name: name.to_string(),
            w,
            h: LABEL_LINE * lines.len() as f64,
            lines: lines.len(),
        }
    }
}

/// What never changes about a node while a scene is optimized.
#[derive(Clone, Debug)]
pub(crate) struct NodeInfo {
    pub(crate) uid: i32,
    pub(crate) kind: Kind,
    /// The wrappings the node's name may take; empty for a cloud, and for an
    /// alias whose source is not in the view.
    pub(crate) labels: Vec<LabelVariant>,
    /// The node an alias repeats, whose name -- as wrapped there -- it draws.
    pub(crate) alias_of: Option<usize>,
    /// A flow's source and sink nodes, in pipe order.
    pub(crate) ends: [Option<usize>; 2],
    /// Drawn as a stack of copies: an arrayed variable.
    pub(crate) arrayed: bool,
}

impl NodeInfo {
    /// Half the width and height of everything the node's shape draws.
    pub(crate) fn half_size(&self) -> (f64, f64) {
        let (hw, hh) = self.kind.half_size();
        let stack = if self.arrayed { ARRAYED_OFFSET } else { 0.0 };
        (hw + stack, hh + stack)
    }
}

/// Where a node is and what it currently covers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NodeState {
    pub(crate) c: Point,
    pub(crate) shape: Rect,
    pub(crate) label: Option<Rect>,
    pub(crate) side: LabelSide,
    /// Index into `NodeInfo::labels`.
    pub(crate) wrap: usize,
    /// A flow's pipe, source to sink; empty otherwise.
    pub(crate) pipe: Vec<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Link {
    pub(crate) uid: i32,
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// The takeoff direction relative to the chord, in degrees; the arc bulges
    /// to the right of travel (y grows downward) when positive, and the link is
    /// straight when it is within the renderer's straight-line tolerance.
    pub(crate) bow: f64,
    pub(crate) pts: [Point; MAX_LINK_POINTS],
    pub(crate) n: usize,
    /// Length outside the two endpoint shapes.
    pub(crate) visible: f64,
    /// The direction from one end to the other, in degrees.
    pub(crate) chord: f64,
}

impl Link {
    pub(crate) fn points(&self) -> &[Point] {
        &self.pts[..self.n]
    }

    pub(crate) fn is_straight(&self) -> bool {
        self.bow.abs() < STRAIGHT_LINE_MAX
    }
}

/// One step of a feedback loop as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum LoopStep {
    /// Along a link.
    Link(usize),
    /// From a flow's valve along its pipe to the stock at end `1` (its sink) or
    /// end `0` (its source, which the flow drains).
    Pipe(usize, u8),
}

#[derive(Clone)]
pub(crate) struct Scene {
    pub(crate) info: Vec<NodeInfo>,
    pub(crate) nodes: Vec<NodeState>,
    pub(crate) links: Vec<Link>,
    /// What each node and each link covers, kept apart from them so that
    /// looking for what is near something reads nothing else.
    pub(crate) node_box: Vec<Rect>,
    pub(crate) link_box: Vec<Rect>,
    /// Links incident to each node.
    pub(crate) node_links: Vec<Vec<usize>>,
    /// Flows (valve indices) attached to each stock or cloud.
    pub(crate) node_flows: Vec<Vec<usize>>,
    /// The aliases of each node.
    pub(crate) aliases: Vec<Vec<usize>>,
    /// The loops the diagram shows: for each link on a cycle, the shortest cycle
    /// through it, each once.
    pub(crate) loops: Vec<Vec<LoopStep>>,
    pub(crate) node_loops: Vec<Vec<usize>>,
    pub(crate) link_loops: Vec<Vec<usize>>,
    /// Pairs whose sharing a row or a column reads as order.
    pub(crate) partners: Vec<Vec<usize>>,
    pub(crate) by_uid: HashMap<i32, usize>,
    /// The corner of the page a diagram already stands on: what goes above or
    /// left of it is out of sight in a window that shows the page.
    pub(crate) corner: Option<Point>,
}

/// Longest feedback loop worth drawing as a visible shape.
const MAX_LOOP_STEPS: usize = 14;

/// The length of `(dx, dy)`. (`f64::hypot` guards against overflow that
/// diagram coordinates never reach, at several times the cost.)
#[inline]
pub(crate) fn dist(dx: f64, dy: f64) -> f64 {
    (dx * dx + dy * dy).sqrt()
}

pub(crate) fn rect_around(c: Point, hw: f64, hh: f64) -> Rect {
    Rect {
        left: c.x - hw,
        right: c.x + hw,
        top: c.y - hh,
        bottom: c.y + hh,
    }
}

pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        right: a.right.max(b.right),
        top: a.top.min(b.top),
        bottom: a.bottom.max(b.bottom),
    }
}

pub(crate) fn grown(r: &Rect, d: f64) -> Rect {
    Rect {
        left: r.left - d,
        right: r.right + d,
        top: r.top - d,
        bottom: r.bottom + d,
    }
}

/// Whether two boxes come within `d` of each other on both axes.
#[inline]
pub(crate) fn within(a: &Rect, b: &Rect, d: f64) -> bool {
    a.left - b.right < d && b.left - a.right < d && a.top - b.bottom < d && b.top - a.bottom < d
}

/// Where a label of size `w` x `h` is drawn around a shape.
pub(crate) fn label_rect(c: Point, hw: f64, hh: f64, side: LabelSide, w: f64, h: f64) -> Rect {
    match side {
        LabelSide::Bottom => Rect {
            left: c.x - w / 2.0,
            right: c.x + w / 2.0,
            top: c.y + hh + LABEL_GAP,
            bottom: c.y + hh + LABEL_GAP + h,
        },
        LabelSide::Top => Rect {
            left: c.x - w / 2.0,
            right: c.x + w / 2.0,
            top: c.y - hh - LABEL_GAP - h,
            bottom: c.y - hh - LABEL_GAP,
        },
        LabelSide::Left => Rect {
            left: c.x - hw - LABEL_GAP - w,
            right: c.x - hw - LABEL_GAP,
            top: c.y - h / 2.0,
            bottom: c.y + h / 2.0,
        },
        LabelSide::Right => Rect {
            left: c.x + hw + LABEL_GAP,
            right: c.x + hw + LABEL_GAP + w,
            top: c.y - h / 2.0,
            bottom: c.y + h / 2.0,
        },
        // The renderer hangs a centered name from the center of its shape.
        LabelSide::Center => Rect {
            left: c.x - w / 2.0,
            right: c.x + w / 2.0,
            top: c.y,
            bottom: c.y + h,
        },
    }
}

/// An angle in degrees brought into `(-180, 180]`.
pub(crate) fn wrap_degrees(a: f64) -> f64 {
    let mut a = a % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    a
}

/// The polyline of a link from `a` to `b` that takes off `bow` degrees off its
/// chord: the circle through both points tangent there, as the renderer draws.
fn link_points(a: Point, b: Point, bow: f64) -> ([Point; MAX_LINK_POINTS], usize) {
    let mut pts = [a; MAX_LINK_POINTS];
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let chord = dist(dx, dy);
    if bow.abs() < STRAIGHT_LINE_MAX || chord < 1e-9 {
        pts[1] = b;
        return (pts, 2);
    }
    let delta = bow.clamp(-175.0, 175.0).to_radians();
    let (sin, cos) = delta.sin_cos();
    let radius = chord / (2.0 * sin);
    let (ux, uy) = (dx / chord, dy / chord);
    let mid = chord / 2.0;
    for (i, p) in pts.iter_mut().enumerate() {
        let phi = -delta + 2.0 * delta * i as f64 / ARC_SEGMENTS as f64;
        let (s, c) = phi.sin_cos();
        let along = mid + radius * s;
        let across = radius * (c - cos);
        *p = Point {
            x: a.x + ux * along - uy * across,
            y: a.y + uy * along + ux * across,
        };
    }
    pts[0] = a;
    pts[MAX_LINK_POINTS - 1] = b;
    (pts, MAX_LINK_POINTS)
}

/// The interval of `[0, 1]` along `p0 -> p1` inside `r`.
#[inline]
pub(crate) fn clip(p0: &Point, p1: &Point, r: &Rect) -> Option<(f64, f64)> {
    let (dx, dy) = (p1.x - p0.x, p1.y - p0.y);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (d, lo, hi, p) in [(dx, r.left, r.right, p0.x), (dy, r.top, r.bottom, p0.y)] {
        if d.abs() < 1e-12 {
            if p < lo || p > hi {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let (a, b) = ((lo - p) * inv, (hi - p) * inv);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 >= t1 {
                return None;
            }
        }
    }
    Some((t0, t1))
}

/// How much of the polyline runs inside `r`.
#[inline]
pub(crate) fn length_inside(pts: &[Point], r: &Rect) -> f64 {
    let mut total = 0.0;
    for w in pts.windows(2) {
        if (w[0].x < r.left && w[1].x < r.left)
            || (w[0].x > r.right && w[1].x > r.right)
            || (w[0].y < r.top && w[1].y < r.top)
            || (w[0].y > r.bottom && w[1].y > r.bottom)
        {
            continue;
        }
        if let Some((t0, t1)) = clip(&w[0], &w[1], r) {
            total += (t1 - t0) * dist(w[1].x - w[0].x, w[1].y - w[0].y);
        }
    }
    total
}

pub(crate) fn bounds_of(pts: &[Point]) -> Rect {
    let mut r = Rect {
        left: f64::INFINITY,
        right: f64::NEG_INFINITY,
        top: f64::INFINITY,
        bottom: f64::NEG_INFINITY,
    };
    for p in pts {
        r.left = r.left.min(p.x);
        r.right = r.right.max(p.x);
        r.top = r.top.min(p.y);
        r.bottom = r.bottom.max(p.y);
    }
    r
}

impl Scene {
    /// The scene a view draws. Elements that draw nothing here -- groups, links
    /// with a missing endpoint, multi-point links -- are left out. A flow with an
    /// end that is missing is not, though the renderer leaves it undrawn until it
    /// has both: an edit may give it one.
    ///
    /// `is_arrayed` says which variables draw as a stack of copies, by the name
    /// of their element.
    pub(crate) fn from_elements<'a>(
        elements: impl IntoIterator<Item = &'a ViewElement> + Copy,
        is_arrayed: &dyn Fn(&str) -> bool,
    ) -> Scene {
        let names: HashMap<i32, &str> = elements
            .into_iter()
            .filter_map(|e| e.get_name().map(|n| (e.get_uid(), n)))
            .collect();
        let mut info = Vec::new();
        let mut nodes = Vec::new();
        let mut by_uid = HashMap::new();
        for e in elements {
            let (kind, x, y, name, side) = match e {
                ViewElement::Stock(s) => (Kind::Stock, s.x, s.y, Some(&*s.name), s.label_side),
                ViewElement::Flow(f) => (Kind::Valve, f.x, f.y, Some(&*f.name), f.label_side),
                ViewElement::Aux(a) => (Kind::Aux, a.x, a.y, Some(&*a.name), a.label_side),
                ViewElement::Module(m) => (Kind::Module, m.x, m.y, Some(&*m.name), m.label_side),
                ViewElement::Cloud(c) => (Kind::Cloud, c.x, c.y, None, LabelSide::Bottom),
                ViewElement::Alias(a) => (
                    Kind::Alias,
                    a.x,
                    a.y,
                    names.get(&a.alias_of_uid).copied(),
                    a.label_side,
                ),
                ViewElement::Link(_) | ViewElement::Group(_) => continue,
            };
            by_uid.insert(e.get_uid(), info.len());
            info.push(NodeInfo {
                uid: e.get_uid(),
                kind,
                labels: name.map(LabelVariant::new).into_iter().collect(),
                alias_of: None,
                ends: [None, None],
                // An alias draws one circle whatever it repeats.
                arrayed: kind != Kind::Alias && name.is_some_and(is_arrayed),
            });
            let c = Point { x, y };
            nodes.push(NodeState {
                c,
                shape: rect_around(c, 0.0, 0.0),
                label: None,
                side,
                wrap: 0,
                pipe: Vec::new(),
            });
        }

        let mut aliases = vec![Vec::new(); info.len()];
        for e in elements {
            if let ViewElement::Alias(a) = e
                && let Some(&source) = by_uid.get(&a.alias_of_uid)
            {
                let i = by_uid[&a.uid];
                info[i].alias_of = Some(source);
                aliases[source].push(i);
            }
        }

        let mut node_flows = vec![Vec::new(); info.len()];
        for e in elements {
            let ViewElement::Flow(f) = e else { continue };
            let i = by_uid[&f.uid];
            nodes[i].pipe = f.points.iter().map(|p| Point { x: p.x, y: p.y }).collect();
            for (end, p) in [(0, f.points.first()), (1, f.points.last())] {
                let attached = p
                    .and_then(|p| p.attached_to_uid)
                    .and_then(|uid| by_uid.get(&uid).copied());
                info[i].ends[end] = attached;
                if let Some(j) = attached
                    && !node_flows[j].contains(&i)
                {
                    node_flows[j].push(i);
                }
            }
        }

        let front = |i: usize| -> Point {
            let stack = if info[i].arrayed { ARRAYED_OFFSET } else { 0.0 };
            Point {
                x: nodes[i].c.x - stack,
                y: nodes[i].c.y - stack,
            }
        };
        let mut links = Vec::new();
        let mut node_links = vec![Vec::new(); info.len()];
        for e in elements {
            let ViewElement::Link(l) = e else { continue };
            let (Some(&from), Some(&to)) = (by_uid.get(&l.from_uid), by_uid.get(&l.to_uid)) else {
                continue;
            };
            if from == to {
                continue;
            }
            let bow = match l.shape {
                LinkShape::Straight => 0.0,
                LinkShape::Arc(takeoff) => {
                    let (a, b) = (front(from), front(to));
                    wrap_degrees(takeoff - (b.y - a.y).atan2(b.x - a.x).to_degrees())
                }
                LinkShape::MultiPoint(_) => continue,
            };
            let k = links.len();
            node_links[from].push(k);
            node_links[to].push(k);
            let zero = Point { x: 0.0, y: 0.0 };
            links.push(Link {
                uid: l.uid,
                from,
                to,
                bow,
                pts: [zero; MAX_LINK_POINTS],
                n: 2,
                visible: 0.0,
                chord: 0.0,
            });
        }

        let count = info.len();
        let nowhere = rect_around(Point { x: 0.0, y: 0.0 }, 0.0, 0.0);
        let mut scene = Scene {
            node_box: vec![nowhere; count],
            link_box: vec![nowhere; links.len()],
            info,
            nodes,
            links,
            node_links,
            node_flows,
            aliases,
            loops: Vec::new(),
            node_loops: vec![Vec::new(); count],
            link_loops: Vec::new(),
            partners: vec![Vec::new(); count],
            by_uid,
            corner: None,
        };
        scene.refresh_all();
        scene.find_loops();
        scene.find_partners();
        scene
    }

    pub(crate) fn refresh_all(&mut self) {
        for i in 0..self.nodes.len() {
            self.refresh_node(i);
        }
        for k in 0..self.links.len() {
            self.refresh_link(k);
        }
    }

    /// Where links meet node `i`: the center of its front copy.
    #[inline]
    pub(crate) fn front(&self, i: usize) -> Point {
        let c = self.nodes[i].c;
        if self.info[i].arrayed {
            Point {
                x: c.x - ARRAYED_OFFSET,
                y: c.y - ARRAYED_OFFSET,
            }
        } else {
            c
        }
    }

    /// The wrapping node `i`'s name is drawn in.
    pub(crate) fn label_variant(&self, i: usize) -> Option<&LabelVariant> {
        let owner = self.info[i].alias_of.unwrap_or(i);
        self.info[owner].labels.get(self.nodes[owner].wrap)
    }

    /// Recompute what node `i` covers from its center, side, wrapping and pipe.
    pub(crate) fn refresh_node(&mut self, i: usize) {
        let label = self.label_variant(i).map(|v| (v.w, v.h));
        let node = &mut self.nodes[i];
        let (hw, hh) = self.info[i].half_size();
        node.shape = rect_around(node.c, hw, hh);
        node.label = label.map(|(w, h)| label_rect(node.c, hw, hh, node.side, w, h));
        let mut reach = node.shape;
        if let Some(l) = node.label {
            reach = union(reach, l);
        }
        if !node.pipe.is_empty() {
            reach = union(reach, grown(&bounds_of(&node.pipe), 2.0));
        }
        self.node_box[i] = reach;
    }

    /// Recompute link `k` from its endpoints and bow.
    pub(crate) fn refresh_link(&mut self, k: usize) {
        let (a, b) = (self.front(self.links[k].from), self.front(self.links[k].to));
        let link = &mut self.links[k];
        (link.pts, link.n) = link_points(a, b, link.bow);
        self.link_box[k] = bounds_of(&link.pts[..link.n]);
        let total: f64 = link.pts[..link.n]
            .windows(2)
            .map(|w| dist(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum();
        let hidden = length_inside(&link.pts[..link.n], &self.nodes[link.from].shape)
            + length_inside(&link.pts[..link.n], &self.nodes[link.to].shape);
        link.visible = (total - hidden).max(0.0);
        link.chord = (b.y - a.y).atan2(b.x - a.x).to_degrees();
    }

    /// The drawn polyline of one loop step, in travel order.
    pub(crate) fn step_points(&self, step: &LoopStep, out: &mut Vec<Point>) {
        match *step {
            LoopStep::Link(k) => out.extend_from_slice(self.links[k].points()),
            LoopStep::Pipe(valve, end) => {
                let node = &self.nodes[valve];
                out.push(node.c);
                let at = valve_segment(&node.pipe, node.c);
                if end == 1 {
                    out.extend_from_slice(&node.pipe[(at + 1).min(node.pipe.len())..]);
                } else {
                    out.extend(node.pipe[..(at + 1).min(node.pipe.len())].iter().rev());
                }
            }
        }
    }

    fn step_target(&self, step: &LoopStep) -> Option<usize> {
        match *step {
            LoopStep::Link(k) => Some(self.links[k].to),
            LoopStep::Pipe(valve, end) => self.info[valve].ends[end as usize],
        }
    }

    /// Causal steps out of node `i`: its outgoing links, and a flow's effect on
    /// the stocks its pipe joins.
    fn steps_from(&self, i: usize) -> Vec<LoopStep> {
        let mut out: Vec<LoopStep> = self.node_links[i]
            .iter()
            .filter(|&&k| self.links[k].from == i)
            .map(|&k| LoopStep::Link(k))
            .collect();
        if self.info[i].kind == Kind::Valve {
            for end in [1u8, 0] {
                if let Some(j) = self.info[i].ends[end as usize]
                    && self.info[j].kind == Kind::Stock
                {
                    out.push(LoopStep::Pipe(i, end));
                }
            }
        }
        out
    }

    fn find_loops(&mut self) {
        let n = self.nodes.len();
        let steps: Vec<Vec<LoopStep>> = (0..n).map(|i| self.steps_from(i)).collect();
        let mut seen: BTreeSet<Vec<LoopStep>> = BTreeSet::new();
        let mut loops = Vec::new();
        for start in 0..n {
            for first in &steps[start] {
                // Every loop holds a link, so loops are found from links.
                let LoopStep::Link(_) = first else { continue };
                let Some(goal) = self.step_target(first) else {
                    continue;
                };
                let Some(rest) = shortest_path(&steps, goal, start, |s| self.step_target(s)) else {
                    continue;
                };
                let mut cycle = vec![*first];
                cycle.extend(rest);
                if cycle.len() < 2 || cycle.len() > MAX_LOOP_STEPS {
                    continue;
                }
                let least = (0..cycle.len())
                    .min_by_key(|&k| cycle[k])
                    .expect("a cycle has steps");
                cycle.rotate_left(least);
                if seen.insert(cycle.clone()) {
                    loops.push(cycle);
                }
            }
        }
        self.node_loops = vec![Vec::new(); n];
        self.link_loops = vec![Vec::new(); self.links.len()];
        for (l, cycle) in loops.iter().enumerate() {
            for step in cycle {
                match *step {
                    LoopStep::Link(k) => self.link_loops[k].push(l),
                    LoopStep::Pipe(valve, _) => self.node_loops[valve].push(l),
                }
            }
        }
        for list in &mut self.node_loops {
            list.dedup();
        }
        self.loops = loops;
    }

    fn find_partners(&mut self) {
        let n = self.nodes.len();
        let mut sets: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        let mut join = |a: usize, b: usize| {
            if a != b {
                sets[a].insert(b);
                sets[b].insert(a);
            }
        };
        for i in 0..n {
            let neighbors: Vec<usize> = self.neighbors(i);
            // A busy hub's neighbors are not meant to line up with each other.
            let few = neighbors.len() <= 6;
            for (k, &a) in neighbors.iter().enumerate() {
                join(i, a);
                if few {
                    for &b in &neighbors[k + 1..] {
                        join(a, b);
                    }
                }
            }
        }
        let backbone: Vec<usize> = (0..n)
            .filter(|&i| matches!(self.info[i].kind, Kind::Stock))
            .collect();
        for (k, &a) in backbone.iter().enumerate() {
            for &b in &backbone[k + 1..] {
                join(a, b);
            }
        }
        let keep = |i: &usize| self.info[*i].kind != Kind::Cloud;
        self.partners = sets
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                if keep(&i) {
                    s.into_iter().filter(keep).collect()
                } else {
                    Vec::new()
                }
            })
            .collect();
    }

    /// The distinct nodes joined to `i` by a link.
    pub(crate) fn neighbors(&self, i: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self.node_links[i]
            .iter()
            .map(|&k| {
                let l = &self.links[k];
                if l.from == i { l.to } else { l.from }
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The pipe segment a valve sits on: the one nearest it.
pub(crate) fn valve_segment(pipe: &[Point], valve: Point) -> usize {
    let mut best = (f64::INFINITY, 0);
    for (i, w) in pipe.windows(2).enumerate() {
        let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 < 1e-12 {
            0.0
        } else {
            (((valve.x - w[0].x) * dx + (valve.y - w[0].y) * dy) / len2).clamp(0.0, 1.0)
        };
        let d = dist(w[0].x + t * dx - valve.x, w[0].y + t * dy - valve.y);
        if d < best.0 - 1e-9 {
            best = (d, i);
        }
    }
    best.1
}

/// The shortest step path from `from` to `to`, by breadth-first search.
fn shortest_path(
    steps: &[Vec<LoopStep>],
    from: usize,
    to: usize,
    target: impl Fn(&LoopStep) -> Option<usize>,
) -> Option<Vec<LoopStep>> {
    if from == to {
        return Some(Vec::new());
    }
    let mut reached: Vec<Option<LoopStep>> = vec![None; steps.len()];
    let mut parent: Vec<usize> = vec![usize::MAX; steps.len()];
    let mut queue = VecDeque::from([from]);
    parent[from] = from;
    while let Some(i) = queue.pop_front() {
        for step in &steps[i] {
            let Some(j) = target(step) else { continue };
            if parent[j] != usize::MAX {
                continue;
            }
            parent[j] = i;
            reached[j] = Some(*step);
            if j == to {
                let mut path = Vec::new();
                let mut at = to;
                while at != from {
                    path.push(reached[at].expect("a reached node has a step"));
                    at = parent[at];
                }
                path.reverse();
                return Some(path);
            }
            queue.push_back(j);
        }
    }
    None
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
