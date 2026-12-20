// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! The search: simulated annealing over everything a modeler decides about a
//! diagram -- where each node sits, which side its name is on and how it wraps,
//! how each link bows, which faces each pipe uses, how a chain is shaped --
//! minimizing the cost (`cost`) of the diagram as it will be drawn.
//!
//! Every proposal is charged exactly: the parts of the cost it can change are
//! computed before and after it, over the same scene the final score is. The
//! search is deterministic for a given scene and seed.

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use simlin_base::datamodel::view_element::LabelSide;
use simlin_diagram::common::{Point, Rect};

use super::backbone::{self, Anchor, FACES, Face, Flow, Route, place_flow};
use super::cost::{REACH, loops_touched};
use super::near::Near;
use super::scene::{Kind, Link, NodeState, Scene, union, within, wrap_degrees};

/// Bows a link may take, in degrees.
const BOWS: [f64; 15] = [
    0.0, 0.0, 15.0, -15.0, 25.0, -25.0, 35.0, -35.0, 45.0, -45.0, 55.0, -55.0, 68.0, -68.0, 0.0,
];

const SIDES: [LabelSide; 4] = [
    LabelSide::Bottom,
    LabelSide::Top,
    LabelSide::Right,
    LabelSide::Left,
];

/// How hard to search.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Effort {
    /// Proposals per node, for a diagram of any size.
    pub(crate) per_node: usize,
    /// More proposals, the same number whatever the size: they are cheap in a
    /// small diagram, and lost in a large one.
    pub(crate) more: usize,
    /// Most proposals whatever the size.
    pub(crate) most: usize,
    /// Cost of an accepted worsening at the start, and at the end.
    pub(crate) hot: f64,
    pub(crate) cold: f64,
}

/// One change to a scene.
#[derive(Clone, Debug)]
enum Plan {
    /// A free node to a new center.
    Node(usize, Point),
    /// A free node to a new center, with its name on a new side and one of its
    /// links bowed anew: where a node goes decides both.
    Place(usize, Point, LabelSide, Option<(usize, f64)>),
    /// Nodes (free nodes and stocks) moved together.
    Shift(Vec<usize>, f64, f64),
    /// Nodes mirrored about a vertical (`true`) or horizontal line.
    Mirror(Vec<usize>, bool, f64),
    Name(usize, LabelSide, usize),
    Bow(usize, f64),
    Pipe(usize, Route),
}

/// What a search may change: which nodes it may move, whose names it may side
/// and wrap, and which links it may bow.
pub(crate) struct Freedom {
    pub(crate) node: Vec<bool>,
    pub(crate) name: Vec<bool>,
    pub(crate) link: Vec<bool>,
}

impl Freedom {
    /// Everything.
    pub(crate) fn full(scene: &Scene) -> Freedom {
        Freedom {
            node: vec![true; scene.info.len()],
            name: vec![true; scene.info.len()],
            link: vec![true; scene.links.len()],
        }
    }
}

pub(crate) struct Search<'a> {
    pub(crate) scene: &'a mut Scene,
    pub(crate) flows: &'a mut Vec<Flow>,
    /// The flow each valve belongs to, for flows this search may redraw.
    flow_of: Vec<Option<usize>>,
    /// Free nodes: auxiliaries, modules, ghosts, and the valves of flows
    /// between two clouds.
    free: Vec<usize>,
    stocks: Vec<usize>,
    /// Nodes whose name may move.
    named: Vec<usize>,
    /// Links whose bow may change, and whether each link's may.
    bowed: Vec<usize>,
    may_bow: Vec<bool>,
    /// Groups worth moving as one.
    groups: Vec<Vec<usize>>,
    rng: StdRng,

    // The part of the scene the change at hand can affect.
    stamp: u32,
    node_mark: Vec<u32>,
    link_mark: Vec<u32>,
    angle_mark: Vec<u32>,
    dirty: Vec<usize>,
    dirty_links: Vec<usize>,
    angled: Vec<usize>,
    looped: Vec<usize>,
    /// Where the scene's boxes are.
    nodes_near: Near,
    links_near: Near,
    /// The page the scene takes.
    page: Rect,
    // What undoing it takes.
    saved_nodes: Vec<NodeState>,
    saved_node_boxes: Vec<Rect>,
    saved_links: Vec<Link>,
    saved_link_boxes: Vec<Rect>,
    saved_flows: Vec<(usize, Flow)>,
}

impl<'a> Search<'a> {
    /// A search moving only what `freedom` allows, over the flows in `flows`
    /// and no others.
    pub(crate) fn new(
        scene: &'a mut Scene,
        flows: &'a mut Vec<Flow>,
        freedom: &Freedom,
        seed: u64,
    ) -> Self {
        let n = scene.info.len();
        let mut flow_of = vec![None; n];
        for (f, flow) in flows.iter().enumerate() {
            flow_of[flow.valve] = Some(f);
        }
        let free: Vec<usize> = (0..n)
            .filter(|&i| {
                freedom.node[i]
                    && match scene.info[i].kind {
                        Kind::Aux | Kind::Module | Kind::Alias => true,
                        Kind::Valve => {
                            flow_of[i].is_some_and(|f| matches!(flows[f].route, Route::Free))
                        }
                        Kind::Stock | Kind::Cloud => false,
                    }
            })
            .collect();
        let stocks: Vec<usize> = (0..n)
            .filter(|&i| freedom.node[i] && scene.info[i].kind == Kind::Stock)
            .collect();
        let named: Vec<usize> = (0..n)
            .filter(|&i| freedom.name[i] && !scene.info[i].labels.is_empty())
            .collect();
        let bowed: Vec<usize> = (0..scene.links.len())
            .filter(|&k| freedom.link[k])
            .collect();
        let groups = groups(scene, &free, &stocks);
        Search {
            flow_of,
            free,
            stocks,
            named,
            bowed,
            may_bow: freedom.link.clone(),
            groups,
            rng: StdRng::seed_from_u64(seed),
            stamp: 0,
            node_mark: vec![0; n],
            link_mark: vec![0; scene.links.len()],
            angle_mark: vec![0; n],
            dirty: Vec::new(),
            dirty_links: Vec::new(),
            angled: Vec::new(),
            looped: Vec::new(),
            nodes_near: Near::new(&scene.node_box),
            links_near: Near::new(&scene.link_box),
            page: scene.page().unwrap_or(Rect {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            }),
            saved_nodes: Vec::new(),
            saved_node_boxes: Vec::new(),
            saved_links: Vec::new(),
            saved_link_boxes: Vec::new(),
            saved_flows: Vec::new(),
            scene,
            flows,
        }
    }

    /// Mark everything `plan` can change the cost of.
    fn mark(&mut self, plan: &Plan) {
        self.stamp += 1;
        self.dirty.clear();
        self.dirty_links.clear();
        self.angled.clear();
        match plan {
            Plan::Node(i, _) => self.mark_node(*i),
            Plan::Place(i, ..) => self.mark_node(*i),
            Plan::Shift(group, ..) | Plan::Mirror(group, ..) => {
                for &i in group {
                    self.mark_node(i);
                }
            }
            Plan::Name(i, ..) => {
                self.mark_only(*i);
                for at in 0..self.scene.aliases[*i].len() {
                    let alias = self.scene.aliases[*i][at];
                    self.mark_only(alias);
                }
            }
            Plan::Bow(k, _) => self.mark_link(*k),
            Plan::Pipe(f, _) => {
                let flow = self.flows[*f];
                self.mark_node(flow.valve);
            }
        }
        for at in 0..self.dirty.len() {
            let i = self.dirty[at];
            self.mark_angle(i);
            for end in self.scene.info[i].ends.into_iter().flatten() {
                self.mark_angle(end);
            }
        }
        for at in 0..self.dirty_links.len() {
            let k = self.dirty_links[at];
            let (from, to) = (self.scene.links[k].from, self.scene.links[k].to);
            self.mark_angle(from);
            self.mark_angle(to);
        }
        loops_touched(self.scene, &self.dirty, &self.dirty_links, &mut self.looped);
    }

    fn mark_angle(&mut self, i: usize) {
        if self.angle_mark[i] != self.stamp {
            self.angle_mark[i] = self.stamp;
            self.angled.push(i);
        }
    }

    fn mark_only(&mut self, i: usize) {
        if self.node_mark[i] != self.stamp {
            self.node_mark[i] = self.stamp;
            self.dirty.push(i);
        }
    }

    fn mark_link(&mut self, k: usize) {
        if self.link_mark[k] != self.stamp {
            self.link_mark[k] = self.stamp;
            self.dirty_links.push(k);
        }
    }

    /// A node that moves: it, what its pipes drag along, and every link at any
    /// of them.
    fn mark_node(&mut self, i: usize) {
        if self.node_mark[i] == self.stamp {
            return;
        }
        self.mark_only(i);
        for at in 0..self.scene.node_links[i].len() {
            let k = self.scene.node_links[i][at];
            self.mark_link(k);
        }
        match self.scene.info[i].kind {
            Kind::Stock => {
                for at in 0..self.scene.node_flows[i].len() {
                    let f = self.scene.node_flows[i][at];
                    if self.flow_of[f].is_some() {
                        self.mark_node(f);
                    } else {
                        // Its pipe stays, against a stock that does not.
                        self.mark_only(f);
                    }
                }
            }
            Kind::Valve => {
                if let Some(f) = self.flow_of[i] {
                    for cloud in self.flows[f].clouds.into_iter().flatten() {
                        self.mark_node(cloud);
                    }
                }
            }
            _ => {}
        }
    }

    /// The part of the cost the marked elements take part in, page aside.
    /// Gives up, with a sum over `limit`, once it passes that: every charge
    /// adds.
    fn local(&self, limit: f64) -> f64 {
        let scene = &*self.scene;
        let mut sum = 0.0;
        for &i in &self.dirty {
            if sum > limit {
                return sum;
            }
            let own = scene.node_box[i];
            self.nodes_near.each(&own, REACH, |j| {
                if within(&own, &scene.node_box[j], REACH)
                    && j != i
                    && (self.node_mark[j] != self.stamp || j > i)
                {
                    scene.charge_nodes(i, j, &mut sum);
                }
            });
            self.links_near.each(&own, REACH, |k| {
                if within(&own, &scene.link_box[k], REACH) {
                    scene.charge_link_node(k, i, &mut sum);
                }
            });
            scene.charge_node(i, &mut sum);
            for &j in &scene.partners[i] {
                if self.node_mark[j] == self.stamp && j < i {
                    continue;
                }
                scene.charge_alignment(i, j, &mut sum);
            }
        }
        for &k in &self.dirty_links {
            if sum > limit {
                return sum;
            }
            let own = scene.link_box[k];
            self.nodes_near.each(&own, REACH, |i| {
                if within(&own, &scene.node_box[i], REACH) && self.node_mark[i] != self.stamp {
                    scene.charge_link_node(k, i, &mut sum);
                }
            });
            self.links_near.each(&own, 0.0, |m| {
                if within(&own, &scene.link_box[m], 0.0)
                    && m != k
                    && (self.link_mark[m] != self.stamp || m > k)
                {
                    scene.charge_links(k, m, &mut sum);
                }
            });
            scene.charge_link(k, &mut sum);
        }
        for &i in &self.angled {
            scene.charge_angles(i, &mut sum);
            scene.charge_stock(i, &mut sum);
        }
        for &l in &self.looped {
            scene.charge_loop(l, &mut sum);
        }
        sum
    }

    /// The page once the marked elements are redrawn, given what it was.
    fn page_after(&self) -> Rect {
        let scene = &*self.scene;
        let now = self.page;
        let on_edge = |r: &Rect| {
            r.left <= now.left || r.top <= now.top || r.right >= now.right || r.bottom >= now.bottom
        };
        // Something that held an edge of the page may have let go of it.
        if self.saved_node_boxes.iter().any(on_edge) || self.saved_link_boxes.iter().any(on_edge) {
            return scene.page().unwrap_or(now);
        }
        let nodes = self.dirty.iter().map(|&i| scene.node_box[i]);
        let links = self.dirty_links.iter().map(|&k| scene.link_box[k]);
        nodes.chain(links).fold(now, union)
    }

    /// Make `plan` if the cost falls, or rises by less than `allowance`; how
    /// much it changed by.
    fn attempt(&mut self, plan: &Plan, allowance: f64) -> Option<f64> {
        self.mark(plan);
        let before = self.local(f64::INFINITY);
        self.save();
        self.apply(plan);
        let page = self.page_after();
        let before = before + self.scene.page_cost(&self.page);
        let after_page = self.scene.page_cost(&page);
        let after = self.local(before + allowance - after_page) + after_page;
        if after <= before + allowance {
            self.page = page;
            Some(after - before)
        } else {
            self.undo();
            None
        }
    }

    fn save(&mut self) {
        self.saved_nodes.clear();
        self.saved_node_boxes.clear();
        self.saved_links.clear();
        self.saved_link_boxes.clear();
        self.saved_flows.clear();
        for &i in &self.dirty {
            self.saved_nodes.push(self.scene.nodes[i].clone());
            self.saved_node_boxes.push(self.scene.node_box[i]);
            if let Some(f) = self.flow_of[i] {
                self.saved_flows.push((f, self.flows[f]));
            }
        }
        for &k in &self.dirty_links {
            self.saved_links.push(self.scene.links[k]);
            self.saved_link_boxes.push(self.scene.link_box[k]);
        }
    }

    fn undo(&mut self) {
        for (at, &i) in self.dirty.iter().enumerate() {
            std::mem::swap(&mut self.scene.nodes[i], &mut self.saved_nodes[at]);
            self.scene.node_box[i] = self.saved_node_boxes[at];
            self.nodes_near.set(i, &self.scene.node_box[i]);
        }
        for (at, &k) in self.dirty_links.iter().enumerate() {
            self.scene.links[k] = self.saved_links[at];
            self.scene.link_box[k] = self.saved_link_boxes[at];
            self.links_near.set(k, &self.scene.link_box[k]);
        }
        for &(f, flow) in &self.saved_flows {
            self.flows[f] = flow;
        }
    }

    fn apply(&mut self, plan: &Plan) {
        match plan {
            Plan::Node(i, to) => self.scene.nodes[*i].c = *to,
            Plan::Place(i, to, side, bow) => {
                self.scene.nodes[*i].c = *to;
                self.scene.nodes[*i].side = *side;
                if let Some((k, bow)) = bow {
                    self.scene.links[*k].bow = *bow;
                }
            }
            Plan::Shift(group, dx, dy) => {
                for &i in group {
                    let c = &mut self.scene.nodes[i].c;
                    c.x += dx;
                    c.y += dy;
                }
            }
            Plan::Mirror(group, across, at) => self.mirror(group, *across, *at),
            Plan::Name(i, side, wrap) => {
                self.scene.nodes[*i].side = *side;
                self.scene.nodes[*i].wrap = *wrap;
            }
            Plan::Bow(k, bow) => self.scene.links[*k].bow = *bow,
            Plan::Pipe(f, route) => self.flows[*f].route = *route,
        }
        self.refresh();
    }

    /// Redraw everything marked.
    fn refresh(&mut self) {
        for at in 0..self.dirty.len() {
            let i = self.dirty[at];
            if self.scene.info[i].kind == Kind::Stock {
                self.scene.refresh_node(i);
            }
        }
        for at in 0..self.dirty.len() {
            let i = self.dirty[at];
            if let Some(f) = self.flow_of[i] {
                let mut flow = self.flows[f];
                place_flow(self.scene, &mut flow);
                self.flows[f] = flow;
            }
        }
        for at in 0..self.dirty.len() {
            let i = self.dirty[at];
            self.scene.refresh_node(i);
            self.nodes_near.set(i, &self.scene.node_box[i]);
        }
        for at in 0..self.dirty_links.len() {
            let k = self.dirty_links[at];
            self.scene.refresh_link(k);
            self.links_near.set(k, &self.scene.link_box[k]);
        }
    }

    fn mirror(&mut self, group: &[usize], across: bool, at: f64) {
        let flip = |side: LabelSide| match (across, side) {
            (true, LabelSide::Left) => LabelSide::Right,
            (true, LabelSide::Right) => LabelSide::Left,
            (false, LabelSide::Top) => LabelSide::Bottom,
            (false, LabelSide::Bottom) => LabelSide::Top,
            (_, side) => side,
        };
        let face = |f: Face| match (across, f) {
            (true, Face::Left | Face::Right) | (false, Face::Top | Face::Bottom) => f.opposite(),
            _ => f,
        };
        let anchor = |a: Anchor| {
            let horizontal = matches!(a.face, Face::Left | Face::Right);
            Anchor {
                face: face(a.face),
                // Offsets run along the face: across a vertical mirror line
                // they flip on the top and bottom faces, and the other way
                // about.
                off: if horizontal != across { -a.off } else { a.off },
                ..a
            }
        };
        for &i in group {
            let c = &mut self.scene.nodes[i].c;
            if across {
                c.x = (2.0 * at - c.x).round();
            } else {
                c.y = (2.0 * at - c.y).round();
            }
        }
        for at in 0..self.dirty.len() {
            let i = self.dirty[at];
            let side = self.scene.nodes[i].side;
            self.scene.nodes[i].side = flip(side);
            if let Some(f) = self.flow_of[i] {
                let flow = &mut self.flows[f];
                flow.route = match flow.route {
                    Route::Between {
                        from,
                        to,
                        mid,
                        valve,
                    } => Route::Between {
                        from: anchor(from),
                        to: anchor(to),
                        mid,
                        valve,
                    },
                    Route::Cloud {
                        stock,
                        reach,
                        valve,
                        outflow,
                    } => Route::Cloud {
                        stock: anchor(stock),
                        reach,
                        valve,
                        outflow,
                    },
                    Route::Free => Route::Free,
                };
            }
        }
        for at in 0..self.dirty_links.len() {
            let k = self.dirty_links[at];
            if self.may_bow[k] {
                let bow = &mut self.scene.links[k].bow;
                *bow = -*bow;
            }
        }
    }

    /// Search for `effort`; returns the cost it ends at. The scene ends at the
    /// best diagram seen.
    pub(crate) fn run(&mut self, effort: &Effort) -> f64 {
        let size = self.free.len() + self.stocks.len() + self.bowed.len() / 4;
        let steps = (effort.per_node * size + effort.more).min(effort.most);
        let mut cost = self.scene.total();
        if self.free.is_empty()
            && self.stocks.is_empty()
            && self.named.is_empty()
            && self.bowed.is_empty()
        {
            return cost;
        }
        let mut best = cost;
        let mut best_state = (
            self.scene.nodes.clone(),
            self.scene.links.clone(),
            self.flows.clone(),
        );
        let cooling = (effort.cold / effort.hot).ln();
        for step in 0..steps {
            let progress = step as f64 / steps as f64;
            let temperature = effort.hot * (cooling * progress).exp();
            let Some(plan) = self.propose(progress) else {
                continue;
            };

            let allowance = -temperature * self.rng.random::<f64>().max(1e-12).ln();
            if let Some(delta) = self.attempt(&plan, allowance) {
                cost += delta;
                // Recording the best costs a copy of the scene, so it is kept
                // only where the search has settled enough to keep improving.
                if cost < best - 0.02 && progress > 0.6 {
                    best = cost;
                    best_state.0.clone_from(&self.scene.nodes);
                    best_state.1.clone_from(&self.scene.links);
                    best_state.2.clone_from(self.flows);
                }
            }
        }
        if cost > best {
            self.scene.nodes = best_state.0;
            self.scene.links = best_state.1;
            *self.flows = best_state.2;
            self.scene.refresh_all();
            self.nodes_near = Near::new(&self.scene.node_box);
            self.links_near = Near::new(&self.scene.link_box);
            self.page = self.scene.page().unwrap_or(self.page);
        }
        self.settle();
        self.scene.total()
    }

    /// Descend: every node's name, every link's bow, and small and aligning
    /// moves, keeping only what lowers the cost, until nothing does.
    fn settle(&mut self) {
        for _ in 0..6 {
            let mut improved = false;
            for at in 0..self.bowed.len() {
                let k = self.bowed[at];
                let now = self.scene.links[k].bow;
                for bow in [
                    0.0,
                    -now,
                    now + 8.0,
                    now - 8.0,
                    now + 20.0,
                    now - 20.0,
                    30.0,
                    -30.0,
                    46.0,
                    -46.0,
                    60.0,
                    -60.0,
                ] {
                    improved |= self.try_plan(&Plan::Bow(k, tidy_bow(bow)));
                }
            }
            for at in 0..self.named.len() {
                let i = self.named[at];
                for side in self.sides(i) {
                    for wrap in 0..self.wraps(i) {
                        improved |= self.try_plan(&Plan::Name(i, side, wrap));
                    }
                }
            }
            for at in 0..self.free.len() {
                let i = self.free[at];
                let c = self.scene.nodes[i].c;
                for (dx, dy) in [
                    (3.0, 0.0),
                    (-3.0, 0.0),
                    (0.0, 3.0),
                    (0.0, -3.0),
                    (10.0, 0.0),
                    (-10.0, 0.0),
                    (0.0, 10.0),
                    (0.0, -10.0),
                ] {
                    improved |= self.try_plan(&Plan::Node(
                        i,
                        Point {
                            x: c.x + dx,
                            y: c.y + dy,
                        },
                    ));
                }
                for at in 0..self.scene.partners[i].len() {
                    let j = self.scene.partners[i][at];
                    let (c, p) = (self.scene.nodes[i].c, self.scene.nodes[j].c);
                    if (c.x - p.x).abs() < 45.0 {
                        improved |= self.try_plan(&Plan::Node(i, Point { x: p.x, y: c.y }));
                    }
                    if (c.y - p.y).abs() < 45.0 {
                        improved |= self.try_plan(&Plan::Node(i, Point { x: c.x, y: p.y }));
                    }
                }
            }
            for at in 0..self.groups.len() {
                let group = self.groups[at].clone();
                for (dx, dy) in [
                    (4.0, 0.0),
                    (-4.0, 0.0),
                    (0.0, 4.0),
                    (0.0, -4.0),
                    (14.0, 0.0),
                    (-14.0, 0.0),
                    (0.0, 14.0),
                    (0.0, -14.0),
                ] {
                    improved |= self.try_plan(&Plan::Shift(group.clone(), dx, dy));
                }
            }
            for at in 0..self.flows.len() {
                for scale in [0.9, 1.1] {
                    if let Some(route) = self.stretched(at, scale) {
                        improved |= self.try_plan(&Plan::Pipe(at, route));
                    }
                }
                for route in self.other_faces(at) {
                    improved |= self.try_plan(&Plan::Pipe(at, route));
                }
            }
            for at in 0..self.stocks.len() {
                let i = self.stocks[at];
                for other in 0..self.stocks.len() {
                    let j = self.stocks[other];
                    let (c, p) = (self.scene.nodes[i].c, self.scene.nodes[j].c);
                    let (dx, dy) = (p.x - c.x, p.y - c.y);
                    if dx != 0.0 && dx.abs() < 70.0 {
                        improved |= self.try_plan(&Plan::Shift(vec![i], dx, 0.0));
                    }
                    if dy != 0.0 && dy.abs() < 70.0 {
                        improved |= self.try_plan(&Plan::Shift(vec![i], 0.0, dy));
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }

    fn try_plan(&mut self, plan: &Plan) -> bool {
        self.attempt(plan, -1e-6).is_some()
    }

    /// How many ways node `i` may wrap its name: an alias draws its source's.
    fn wraps(&self, i: usize) -> usize {
        if self.scene.info[i].alias_of.is_some() {
            1
        } else {
            self.scene.info[i].labels.len()
        }
    }

    /// Set `group` down where it costs least among moving it by each of
    /// `shifts`; its flows are routed afresh at each. Returns the cost there.
    pub(crate) fn set_down(&mut self, group: &[usize], shifts: &[(f64, f64)]) -> f64 {
        let mut best: Option<(f64, (f64, f64))> = None;
        for &(dx, dy) in shifts {
            let plan = Plan::Shift(group.to_vec(), dx, dy);
            self.mark(&plan);
            self.save();
            self.apply(&plan);
            self.reroute_marked();
            let page = self.page_after();
            let limit = best.map_or(f64::INFINITY, |(least, _)| least);
            let page_cost = self.scene.page_cost(&page);
            let cost = self.local(limit - page_cost) + page_cost;
            self.undo();
            if best.is_none_or(|(least, _)| cost < least - 1e-9) {
                best = Some((cost, (dx, dy)));
            }
        }
        let Some((cost, (dx, dy))) = best else {
            return f64::INFINITY;
        };
        let plan = Plan::Shift(group.to_vec(), dx, dy);
        self.mark(&plan);
        self.save();
        self.apply(&plan);
        self.reroute_marked();
        self.page = self.page_after();
        cost
    }

    /// Route every marked flow between two stocks on the faces that suit it.
    fn reroute_marked(&mut self) {
        let mut any = false;
        for at in 0..self.dirty.len() {
            if let Some(f) = self.flow_of[self.dirty[at]] {
                let flow = self.flows[f];
                if matches!(flow.route, Route::Between { .. }) {
                    self.flows[f] = backbone::rerouted(self.scene, &flow);
                    any = true;
                }
            }
        }
        if any {
            self.refresh();
        }
    }

    /// The sides node `i`'s name may take: beside a pipe, never along it.
    fn sides(&self, i: usize) -> Vec<LabelSide> {
        let node = &self.scene.nodes[i];
        if self.scene.info[i].kind == Kind::Valve {
            if backbone::valve_is_flat(&node.pipe, node.c) {
                vec![LabelSide::Bottom, LabelSide::Top]
            } else {
                vec![LabelSide::Right, LabelSide::Left]
            }
        } else {
            SIDES.to_vec()
        }
    }

    /// Flow `f` on every other pair of faces it might use.
    fn other_faces(&self, f: usize) -> Vec<Route> {
        let mut out = Vec::new();
        match self.flows[f].route {
            Route::Cloud {
                stock,
                reach,
                valve,
                outflow,
            } => {
                for face in FACES {
                    for off in face.slots() {
                        out.push(Route::Cloud {
                            stock: Anchor { face, off, ..stock },
                            reach,
                            valve,
                            outflow,
                        });
                    }
                }
            }
            Route::Between {
                from,
                to,
                mid,
                valve,
            } => {
                for fa in FACES {
                    for fb in FACES {
                        let mut offs = vec![(0.0, 0.0)];
                        if fb == fa.opposite() {
                            offs.extend(fa.slots().map(|o| (o, o)));
                        }
                        for (oa, ob) in offs {
                            out.push(Route::Between {
                                from: Anchor {
                                    face: fa,
                                    off: oa,
                                    ..from
                                },
                                to: Anchor {
                                    face: fb,
                                    off: ob,
                                    ..to
                                },
                                mid,
                                valve,
                            });
                        }
                    }
                }
            }
            Route::Free => {}
        }
        out
    }

    fn stretched(&self, f: usize, scale: f64) -> Option<Route> {
        match self.flows[f].route {
            Route::Cloud {
                stock,
                reach,
                valve,
                outflow,
            } => Some(Route::Cloud {
                stock,
                reach: (reach * scale).round().clamp(84.0, 230.0),
                valve,
                outflow,
            }),
            Route::Between {
                from,
                to,
                mid,
                valve,
            } => Some(Route::Between {
                from,
                to,
                mid: (mid * scale).clamp(0.15, 0.95),
                valve,
            }),
            Route::Free => None,
        }
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        (!from.is_empty()).then(|| from[self.rng.random_range(0..from.len())])
    }

    fn gaussian(&mut self) -> f64 {
        let u: f64 = self.rng.random::<f64>().max(1e-12);
        let v: f64 = self.rng.random();
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }

    fn step(&mut self, sigma: f64) -> (f64, f64) {
        (
            (self.gaussian() * sigma).round(),
            (self.gaussian() * sigma).round(),
        )
    }

    /// A change to try. `progress` runs from 0 to 1 over the search: early
    /// moves are long, late ones short.
    fn propose(&mut self, progress: f64) -> Option<Plan> {
        let sigma = 90.0 * (1.0 - progress).powf(1.5) + 5.0;
        let roll = self.rng.random_range(0..100);
        match roll {
            0..22 => {
                let i = self.random_free()?;
                let (dx, dy) = self.step(sigma);
                let c = self.scene.nodes[i].c;
                let to = Point {
                    x: c.x + dx,
                    y: c.y + dy,
                };
                if self.rng.random_range(0..3) == 0 {
                    Some(self.placed(i, to))
                } else {
                    Some(Plan::Node(i, to))
                }
            }
            22..34 => {
                // Late in the search a node is where it belongs or will not get
                // there by jumping.
                if self.rng.random::<f64>() < progress * progress {
                    return self.align_free();
                }
                let Plan::Node(i, to) = self.beside_neighbor()? else {
                    return None;
                };
                Some(self.placed(i, to))
            }
            34..46 => self.align_free(),
            46..57 => {
                let g = self.random_group()?;
                let (dx, dy) = self.step(sigma);
                Some(Plan::Shift(g, dx, dy))
            }
            57..61 => self.align_group(),
            61..64 => self.mirror_group(),
            64..76 => {
                let k = self.random_link()?;
                let bow = if self.rng.random_range(0..3) == 0 {
                    let d = self.gaussian() * 12.0;
                    tidy_bow(self.scene.links[k].bow + d)
                } else {
                    BOWS[self.rng.random_range(0..BOWS.len())]
                };
                Some(Plan::Bow(k, bow))
            }
            76..86 => {
                let named = std::mem::take(&mut self.named);
                let i = self.pick(&named);
                self.named = named;
                let i = i?;
                let sides = self.sides(i);
                let side = self.pick(&sides)?;
                let wrap = self.rng.random_range(0..self.wraps(i));
                Some(Plan::Name(i, side, wrap))
            }
            86..92 => self.move_stock(sigma),
            _ => self.reroute(),
        }
    }

    /// Node `i` at `to`, its name on some side, perhaps with one of its links
    /// bowed anew.
    fn placed(&mut self, i: usize, to: Point) -> Plan {
        let side = SIDES[self.rng.random_range(0..SIDES.len())];
        let links = &self.scene.node_links[i];
        let bow = (!links.is_empty() && self.rng.random::<bool>())
            .then(|| {
                let k = links[self.rng.random_range(0..links.len())];
                (k, BOWS[self.rng.random_range(0..BOWS.len())])
            })
            .filter(|(k, _)| self.may_bow[*k]);
        Plan::Place(i, to, side, bow)
    }

    fn random_free(&mut self) -> Option<usize> {
        (!self.free.is_empty()).then(|| self.free[self.rng.random_range(0..self.free.len())])
    }

    fn random_link(&mut self) -> Option<usize> {
        (!self.bowed.is_empty()).then(|| self.bowed[self.rng.random_range(0..self.bowed.len())])
    }

    /// A group, the small ones more often: what a move costs to try grows with
    /// what it moves.
    fn random_group(&mut self) -> Option<Vec<usize>> {
        if self.groups.is_empty() {
            return None;
        }
        let at = self.rng.random_range(0..self.groups.len());
        let size = self.groups[at].len() as f64;
        (self.rng.random::<f64>() < (6.0 / size).min(1.0)).then(|| self.groups[at].clone())
    }

    /// A free node to a spot around one of its neighbors.
    fn beside_neighbor(&mut self) -> Option<Plan> {
        let i = self.random_free()?;
        let links = &self.scene.node_links[i];
        if links.is_empty() {
            return None;
        }
        let k = links[self.rng.random_range(0..links.len())];
        let l = &self.scene.links[k];
        let j = if l.from == i { l.to } else { l.from };
        let c = self.scene.nodes[j].c;
        let angle = self.rng.random_range(0.0..std::f64::consts::TAU);
        let away = self.rng.random_range(55.0..150.0);
        Some(Plan::Node(
            i,
            Point {
                x: (c.x + away * angle.cos()).round(),
                y: (c.y + away * angle.sin()).round(),
            },
        ))
    }

    /// A free node onto a partner's row or column.
    fn align_free(&mut self) -> Option<Plan> {
        let i = self.random_free()?;
        let partners = &self.scene.partners[i];
        if partners.is_empty() {
            return None;
        }
        let j = partners[self.rng.random_range(0..partners.len())];
        let (c, p) = (self.scene.nodes[i].c, self.scene.nodes[j].c);
        let to = if self.rng.random::<bool>() {
            Point { x: p.x, y: c.y }
        } else {
            Point { x: c.x, y: p.y }
        };
        ((to.x - c.x).abs() < 130.0 && (to.y - c.y).abs() < 130.0).then_some(Plan::Node(i, to))
    }

    /// A group so that one of its nodes lands on a partner's row or column.
    fn align_group(&mut self) -> Option<Plan> {
        let g = self.random_group()?;
        let i = g[self.rng.random_range(0..g.len())];
        let partners = &self.scene.partners[i];
        if partners.is_empty() {
            return None;
        }
        let j = partners[self.rng.random_range(0..partners.len())];
        if g.contains(&j) {
            return None;
        }
        let (c, p) = (self.scene.nodes[i].c, self.scene.nodes[j].c);
        Some(if self.rng.random::<bool>() {
            Plan::Shift(g, p.x - c.x, 0.0)
        } else {
            Plan::Shift(g, 0.0, p.y - c.y)
        })
    }

    /// A group mirrored in place, or about what it hangs off.
    fn mirror_group(&mut self) -> Option<Plan> {
        let g = self.random_group()?;
        let across = self.rng.random::<bool>();
        let inside: std::collections::HashSet<usize> = g.iter().copied().collect();
        let hangs: Vec<Point> = g
            .iter()
            .flat_map(|&i| self.scene.neighbors(i))
            .filter(|j| !inside.contains(j))
            .map(|j| self.scene.nodes[j].c)
            .collect();
        let has_stock = g.iter().any(|&i| self.scene.info[i].kind == Kind::Stock);
        let centers: Vec<Point> = if hangs.is_empty() || has_stock {
            g.iter().map(|&i| self.scene.nodes[i].c).collect()
        } else {
            hangs
        };
        let k = centers.len() as f64;
        let at = if across {
            centers.iter().map(|p| p.x).sum::<f64>() / k
        } else {
            centers.iter().map(|p| p.y).sum::<f64>() / k
        };
        Some(Plan::Mirror(g, across, at.round()))
    }

    /// A stock to another place in its chain: a small step, or onto another
    /// stock's row or column.
    fn move_stock(&mut self, sigma: f64) -> Option<Plan> {
        if self.stocks.is_empty() {
            return None;
        }
        let i = self.stocks[self.rng.random_range(0..self.stocks.len())];
        let c = self.scene.nodes[i].c;
        match self.rng.random_range(0..4) {
            0 => {
                let (dx, _) = self.step(sigma * 0.5);
                Some(Plan::Shift(vec![i], dx, 0.0))
            }
            1 => {
                let (_, dy) = self.step(sigma * 0.5);
                Some(Plan::Shift(vec![i], 0.0, dy))
            }
            2 => {
                let j = self.stocks[self.rng.random_range(0..self.stocks.len())];
                let p = self.scene.nodes[j].c;
                if i == j {
                    return None;
                }
                Some(if self.rng.random::<bool>() {
                    Plan::Shift(vec![i], p.x - c.x, 0.0)
                } else {
                    Plan::Shift(vec![i], 0.0, p.y - c.y)
                })
            }
            _ => {
                // Every stock to one side of it, opening or closing the gap
                // there.
                let (dx, _) = self.step(sigma * 0.4);
                let right = self.rng.random::<bool>();
                let group: Vec<usize> = self
                    .stocks
                    .iter()
                    .copied()
                    .filter(|&j| {
                        let x = self.scene.nodes[j].c.x;
                        if right { x >= c.x } else { x <= c.x }
                    })
                    .collect();
                Some(Plan::Shift(group, dx, 0.0))
            }
        }
    }

    /// A pipe on other faces, or shaped or valved differently.
    fn reroute(&mut self) -> Option<Plan> {
        if self.flows.is_empty() {
            return None;
        }
        let f = self.rng.random_range(0..self.flows.len());
        let roll = self.rng.random_range(0..10);
        let route = match self.flows[f].route {
            Route::Free => return None,
            Route::Cloud {
                stock,
                reach,
                valve,
                outflow,
            } => {
                if roll < 4 {
                    let face = FACES[self.rng.random_range(0..4)];
                    let slots = face.slots();
                    let off = slots[[0, 0, 0, 1, 2][self.rng.random_range(0..5)]];
                    Route::Cloud {
                        stock: Anchor { face, off, ..stock },
                        reach,
                        valve,
                        outflow,
                    }
                } else if roll < 8 {
                    let d = self.gaussian() * 18.0;
                    Route::Cloud {
                        stock,
                        reach: (reach + d).round().clamp(84.0, 230.0),
                        valve,
                        outflow,
                    }
                } else {
                    let d = self.gaussian() * 0.1;
                    Route::Cloud {
                        stock,
                        reach,
                        valve: (valve + d).clamp(0.3, 0.7),
                        outflow,
                    }
                }
            }
            Route::Between {
                from,
                to,
                mid,
                valve,
            } => {
                if roll < 5 {
                    let fa = FACES[self.rng.random_range(0..4)];
                    let fb = if self.rng.random::<bool>() {
                        fa.opposite()
                    } else {
                        FACES[self.rng.random_range(0..4)]
                    };
                    let pick = [0, 0, 0, 1, 2];
                    let oa = fa.slots()[pick[self.rng.random_range(0..5)]];
                    let ob = if fb == fa.opposite() && self.rng.random_range(0..4) != 0 {
                        oa
                    } else {
                        fb.slots()[pick[self.rng.random_range(0..5)]]
                    };
                    Route::Between {
                        from: Anchor {
                            face: fa,
                            off: oa,
                            ..from
                        },
                        to: Anchor {
                            face: fb,
                            off: ob,
                            ..to
                        },
                        mid,
                        valve,
                    }
                } else if roll < 8 {
                    let d = self.gaussian() * 0.15;
                    Route::Between {
                        from,
                        to,
                        mid: (mid + d).clamp(0.15, 0.95),
                        valve,
                    }
                } else {
                    let d = self.gaussian() * 0.12;
                    Route::Between {
                        from,
                        to,
                        mid,
                        valve: (valve + d).clamp(0.2, 0.8),
                    }
                }
            }
        };
        Some(Plan::Pipe(f, route))
    }
}

fn tidy_bow(bow: f64) -> f64 {
    let bow = wrap_degrees(bow).clamp(-80.0, 80.0).round();
    if bow.abs() < 8.0 { 0.0 } else { bow }
}

/// Groups of nodes that a modeler would drag as one: a variable with the
/// parameters only it uses, the variables hanging off one chain, a chain, and a
/// chain with everything hanging off it.
fn groups(scene: &Scene, free: &[usize], stocks: &[usize]) -> Vec<Vec<usize>> {
    let n = scene.info.len();
    let mut is_free = vec![false; n];
    for &i in free {
        is_free[i] = true;
    }
    let mut is_stock = vec![false; n];
    for &i in stocks {
        is_stock[i] = true;
    }
    let mut out: Vec<Vec<usize>> = Vec::new();

    // A variable with the parameters (and parameters of parameters) only it
    // uses.
    let leaves_of = |i: usize, parent: Option<usize>| -> Vec<usize> {
        fn walk(
            scene: &Scene,
            is_free: &[bool],
            i: usize,
            parent: Option<usize>,
            depth: usize,
            out: &mut Vec<usize>,
        ) -> bool {
            // Whether everything past `i`, seen from `parent`, hangs off it.
            let others: Vec<usize> = scene
                .neighbors(i)
                .into_iter()
                .filter(|&j| Some(j) != parent)
                .collect();
            if depth > 3 {
                return false;
            }
            for &j in &others {
                if !is_free[j] || out.contains(&j) {
                    return false;
                }
                out.push(j);
                if !walk(scene, is_free, j, Some(i), depth + 1, out) {
                    return false;
                }
            }
            true
        }
        let mut all = Vec::new();
        for j in scene.neighbors(i) {
            if Some(j) == parent || !is_free[j] {
                continue;
            }
            let mut branch = vec![j];
            if walk(scene, &is_free, j, Some(i), 0, &mut branch) && !branch.contains(&i) {
                all.extend(branch);
            }
        }
        all.sort_unstable();
        all.dedup();
        all
    };
    for &i in free {
        let mut g = leaves_of(i, None);
        if !g.is_empty() {
            g.push(i);
            out.push(g);
        }
    }

    // The free nodes left connected once the backbone is taken away.
    let mut part = vec![usize::MAX; n];
    let mut parts: Vec<Vec<usize>> = Vec::new();
    for &start in free {
        if part[start] != usize::MAX {
            continue;
        }
        let id = parts.len();
        let mut members = Vec::new();
        let mut stack = vec![start];
        part[start] = id;
        while let Some(i) = stack.pop() {
            members.push(i);
            for j in scene.neighbors(i) {
                if is_free[j] && part[j] == usize::MAX {
                    part[j] = id;
                    stack.push(j);
                }
            }
        }
        parts.push(members);
    }
    for members in &parts {
        if members.len() >= 2 {
            out.push(members.clone());
        }
    }

    // Each chain, and each chain with what hangs off it alone.
    let chain_list = backbone::chains(scene);
    let mut chain_of = vec![usize::MAX; n];
    for (c, chain) in chain_list.iter().enumerate() {
        for &s in chain {
            chain_of[s] = c;
            for &f in &scene.node_flows[s] {
                chain_of[f] = c;
            }
        }
    }
    let mut owned: Vec<Vec<usize>> = vec![Vec::new(); chain_list.len()];
    for members in &parts {
        let mut touched: Vec<usize> = members
            .iter()
            .flat_map(|&i| scene.neighbors(i))
            .filter(|&j| chain_of[j] != usize::MAX)
            .map(|j| chain_of[j])
            .collect();
        touched.sort_unstable();
        touched.dedup();
        if let [c] = touched[..] {
            owned[c].extend(members);
        }
    }
    for (chain, own) in chain_list.iter().zip(owned) {
        if !chain.iter().all(|&s| is_stock[s]) {
            continue;
        }
        out.push(chain.clone());
        if !own.is_empty() {
            let mut both = chain.clone();
            both.extend(own);
            out.push(both);
        }
        // Parameters of one of the chain's nodes, about that node.
        for &s in chain {
            for node in std::iter::once(s).chain(scene.node_flows[s].iter().copied()) {
                let g = leaves_of(node, None);
                if g.len() >= 2 {
                    out.push(g);
                }
            }
        }
    }
    for g in &mut out {
        g.sort_unstable();
        g.dedup();
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
#[path = "anneal_tests.rs"]
mod tests;
