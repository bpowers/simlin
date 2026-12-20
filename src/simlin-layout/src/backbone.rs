// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! The stock-and-flow backbone: where a chain's stocks sit relative to each
//! other, and the pipes between them.
//!
//! A flow is described by what a modeler decides about it -- which face of
//! each stock it uses and where along the face, how far out its cloud sits,
//! where its valve is -- and its drawn geometry is derived from that and the
//! stocks' positions (`place_flow`). Every pipe is therefore axis-aligned and
//! attached by construction, whatever the optimizer moves.

use std::collections::{HashMap, HashSet, VecDeque};

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use simlin_base::datamodel::view_element::LabelSide;
use simlin_diagram::common::{Point, Rect};
use simlin_diagram::constants::{STOCK_HEIGHT, STOCK_WIDTH};

use super::scene::{Kind, Scene, length_inside};

/// Distance between the centers of two stocks joined by one flow.
pub(crate) const STOCK_PITCH_X: f64 = 165.0;
pub(crate) const STOCK_PITCH_Y: f64 = 145.0;
/// How far from a stock's face a cloud's center sits.
pub(crate) const CLOUD_REACH: f64 = 118.0;

/// Half the length of a pipe between two clouds.
const FREE_PIPE_HALF: f64 = 62.0;
/// Shortest stub out of a stock and into one that a bent pipe is drawn with
/// (over the invariants' minima, which `flow_geometry` states).
const MIN_STUB: f64 = 18.0;
/// Shortest crossbar between two stubs that run the same way.
const MIN_RISER: f64 = 12.0;
/// How far out a pipe that leaves and returns on the same side runs.
const LOOP_OUT: f64 = 46.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Face {
    Left,
    Right,
    Top,
    Bottom,
}

pub(crate) const FACES: [Face; 4] = [Face::Right, Face::Left, Face::Top, Face::Bottom];

impl Face {
    pub(crate) fn normal(self) -> (f64, f64) {
        match self {
            Face::Left => (-1.0, 0.0),
            Face::Right => (1.0, 0.0),
            Face::Top => (0.0, -1.0),
            Face::Bottom => (0.0, 1.0),
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Face::Left | Face::Right)
    }

    /// The face across from this one.
    pub(crate) fn opposite(self) -> Face {
        match self {
            Face::Left => Face::Right,
            Face::Right => Face::Left,
            Face::Top => Face::Bottom,
            Face::Bottom => Face::Top,
        }
    }

    /// The offsets a pipe may take along the face: its middle, or one of two
    /// slots a valve's width apart.
    pub(crate) fn slots(self) -> [f64; 3] {
        if self.horizontal() {
            [0.0, -12.0, 12.0]
        } else {
            [0.0, -14.0, 14.0]
        }
    }
}

/// Where a pipe meets a stock.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Anchor {
    pub(crate) stock: usize,
    pub(crate) face: Face,
    pub(crate) off: f64,
}

impl Anchor {
    fn point(&self, scene: &Scene) -> Point {
        let c = scene.nodes[self.stock].c;
        let (nx, ny) = self.face.normal();
        let (hw, hh) = (STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0);
        if self.face.horizontal() {
            Point {
                x: c.x + nx * hw,
                y: c.y + self.off,
            }
        } else {
            Point {
                x: c.x + self.off,
                y: c.y + ny * hh,
            }
        }
    }
}

/// How a flow is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Route {
    /// From one stock to another. `mid` places the crossbar of a pipe with two
    /// bends (a fraction of the way between the stocks, or how far out a pipe
    /// that leaves and returns on one side runs); `valve` is the fraction of
    /// the pipe's longest segment the valve sits at.
    Between {
        from: Anchor,
        to: Anchor,
        mid: f64,
        valve: f64,
    },
    /// Between a stock and a cloud `reach` out from its face.
    Cloud {
        stock: Anchor,
        reach: f64,
        valve: f64,
        outflow: bool,
    },
    /// Between two clouds.
    Free,
}

/// A flow the optimizer may redraw.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Flow {
    pub(crate) valve: usize,
    /// The clouds at its source and sink ends.
    pub(crate) clouds: [Option<usize>; 2],
    pub(crate) route: Route,
}

fn pt(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// The axis-aligned pipe between two anchors, or `None` where the faces leave
/// no sound route (a stub or sink segment would run into a stock).
pub(crate) fn pipe_between(
    scene: &Scene,
    from: &Anchor,
    to: &Anchor,
    mid: f64,
) -> Option<Vec<Point>> {
    let (a, b) = (from.point(scene), to.point(scene));
    let (na, nb) = (from.face.normal(), to.face.normal());
    // Progress from `a` along its normal, and from `b` along its own.
    let ahead = |p: Point| (p.x - a.x) * na.0 + (p.y - a.y) * na.1;
    let before = |p: Point| (p.x - b.x) * nb.0 + (p.y - b.y) * nb.1;
    if from.stock == to.stock {
        // Out of one face, around the corner, and into the next.
        if from.face.horizontal() == to.face.horizontal() {
            return None;
        }
        let out = (LOOP_OUT * (0.5 + mid).max(0.6)).round();
        let p = pt(a.x + na.0 * out, a.y + na.1 * out);
        let q = pt(b.x + nb.0 * out, b.y + nb.1 * out);
        let corner = if from.face.horizontal() {
            pt(p.x, q.y)
        } else {
            pt(q.x, p.y)
        };
        return Some(vec![a, p, corner, q, b]);
    }
    match (from.face.horizontal(), to.face.horizontal()) {
        (true, true) | (false, false) => {
            let flat = from.face.horizontal();
            let (same_line, bend) = if flat {
                ((a.y - b.y).abs() < 1e-6, true)
            } else {
                ((a.x - b.x).abs() < 1e-6, false)
            };
            if from.face != to.face {
                // Facing each other with room for a stub each, or not at all.
                let room = ahead(b);
                if room < 2.0 * MIN_STUB {
                    return None;
                }
                if same_line {
                    return Some(vec![a, b]);
                }
                let riser = if flat { a.y - b.y } else { a.x - b.x };
                if riser.abs() < MIN_RISER {
                    return None;
                }
                let at = (room * mid).clamp(MIN_STUB, room - MIN_STUB);
                Some(if bend {
                    let x = (a.x + na.0 * at).round();
                    vec![a, pt(x, a.y), pt(x, b.y), b]
                } else {
                    let y = (a.y + na.1 * at).round();
                    vec![a, pt(a.x, y), pt(b.x, y), b]
                })
            } else {
                // Out of one side and back into the same side, past neither stock.
                let out = LOOP_OUT * (0.5 + mid).max(0.6);
                let pipe = if bend {
                    let x = if na.0 > 0.0 {
                        a.x.max(b.x) + out
                    } else {
                        a.x.min(b.x) - out
                    };
                    if (a.y - b.y).abs() < 2.0 * MIN_STUB {
                        return None;
                    }
                    vec![a, pt(x, a.y), pt(x, b.y), b]
                } else {
                    let y = if na.1 > 0.0 {
                        a.y.max(b.y) + out
                    } else {
                        a.y.min(b.y) - out
                    };
                    if (a.x - b.x).abs() < 2.0 * MIN_STUB {
                        return None;
                    }
                    vec![a, pt(a.x, y), pt(b.x, y), b]
                };
                let (hw, hh) = (STOCK_WIDTH / 2.0 - 1e-6, STOCK_HEIGHT / 2.0 - 1e-6);
                let clear = [from.stock, to.stock].iter().all(|&s| {
                    let body = super::scene::rect_around(scene.nodes[s].c, hw, hh);
                    length_inside(&pipe, &body) == 0.0
                });
                clear.then_some(pipe)
            }
        }
        (flat, _) => {
            let corner = if flat { pt(b.x, a.y) } else { pt(a.x, b.y) };
            (ahead(corner) >= MIN_STUB && before(corner) >= MIN_STUB).then(|| vec![a, corner, b])
        }
    }
}

/// The point `t` of the way along a pipe's longest segment.
fn valve_point(pipe: &[Point], t: f64) -> Point {
    let (mut best, mut length) = (0, -1.0);
    for (i, w) in pipe.windows(2).enumerate() {
        let l = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
        if l > length + 1e-6 {
            (best, length) = (i, l);
        }
    }
    let (a, b) = (pipe[best], pipe[best + 1]);
    // Off the segment's ends by more than the valve's circle, where there is
    // room for that.
    let margin = (19.0 / length).min(0.5);
    let t = t.clamp(margin, 1.0 - margin);
    // On whole coordinates along the pipe, so that a parameter can sit exactly
    // above or beside it.
    if (b.y - a.y).abs() < (b.x - a.x).abs() {
        pt((a.x + (b.x - a.x) * t).round(), a.y)
    } else {
        pt(a.x, (a.y + (b.y - a.y) * t).round())
    }
}

/// Draw `flow` from its route and its stocks' positions: its pipe, valve and
/// clouds. A route its stocks no longer leave room for is replaced by the best
/// one they do.
pub(crate) fn place_flow(scene: &mut Scene, flow: &mut Flow) {
    match flow.route {
        Route::Between {
            from,
            to,
            mid,
            valve,
        } => {
            let (pipe, route) = match pipe_between(scene, &from, &to, mid) {
                Some(pipe) => (pipe, flow.route),
                None => {
                    let (from, to) = best_faces(scene, from.stock, to.stock, flow.valve);
                    let pipe = pipe_between(scene, &from, &to, 0.5).unwrap_or_else(|| {
                        let (a, b) = (from.point(scene), to.point(scene));
                        vec![a, pt(b.x, a.y), b]
                    });
                    (
                        pipe,
                        Route::Between {
                            from,
                            to,
                            mid: 0.5,
                            valve,
                        },
                    )
                }
            };
            flow.route = route;
            scene.nodes[flow.valve].c = valve_point(&pipe, valve);
            scene.nodes[flow.valve].pipe = pipe;
        }
        Route::Cloud {
            stock,
            reach,
            valve,
            outflow,
        } => {
            let a = stock.point(scene);
            let (nx, ny) = stock.face.normal();
            let end = pt((a.x + nx * reach).round(), (a.y + ny * reach).round());
            let end = if stock.face.horizontal() {
                pt(end.x, a.y)
            } else {
                pt(a.x, end.y)
            };
            let pipe = if outflow { vec![a, end] } else { vec![end, a] };
            // The valve sits between the stock and the cloud's edge.
            let edge = reach - Kind::Cloud.half_size().0;
            let t = valve.clamp(0.2, 0.8) * edge;
            scene.nodes[flow.valve].c = if stock.face.horizontal() {
                pt((a.x + nx * t).round(), a.y)
            } else {
                pt(a.x, (a.y + ny * t).round())
            };
            scene.nodes[flow.valve].pipe = pipe;
            if let Some(cloud) = flow.clouds[usize::from(outflow)] {
                scene.nodes[cloud].c = end;
            }
        }
        Route::Free => {
            let c = scene.nodes[flow.valve].c;
            let (a, b) = (pt(c.x - FREE_PIPE_HALF, c.y), pt(c.x + FREE_PIPE_HALF, c.y));
            scene.nodes[flow.valve].pipe = vec![a, b];
            for (cloud, at) in flow.clouds.iter().zip([a, b]) {
                if let Some(cloud) = cloud {
                    scene.nodes[*cloud].c = at;
                }
            }
        }
    }
    // A name beside the pipe, never along it.
    let node = &mut scene.nodes[flow.valve];
    let flat = valve_is_flat(&node.pipe, node.c);
    node.side = match (flat, node.side) {
        (true, LabelSide::Left | LabelSide::Right | LabelSide::Center) => LabelSide::Bottom,
        (false, LabelSide::Top | LabelSide::Bottom | LabelSide::Center) => LabelSide::Right,
        (_, side) => side,
    };
}

/// Whether the pipe runs horizontally at its valve.
pub(crate) fn valve_is_flat(pipe: &[Point], valve: Point) -> bool {
    if pipe.len() < 2 {
        return true;
    }
    let at = super::scene::valve_segment(pipe, valve);
    (pipe[at + 1].x - pipe[at].x).abs() >= (pipe[at + 1].y - pipe[at].y).abs()
}

/// What a pipe between two stocks costs before anything else is placed: its
/// bends, its direction, its length, the stocks it runs through and the pipes
/// it meets.
fn pipe_cost(scene: &Scene, pipe: &[Point], stocks: &[usize], placed: &[Vec<Point>]) -> f64 {
    let mut c = 0.4 * (pipe.len() as f64 - 2.0);
    let length: f64 = pipe
        .windows(2)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum();
    c += length / 400.0;
    let (first, last) = (pipe[0], pipe[pipe.len() - 1]);
    if last.x < first.x - 1.0 {
        c += 0.3;
    }
    for &s in stocks {
        let body = super::scene::grown(&scene.nodes[s].shape, -1.0);
        c += 4.0 * (length_inside(pipe, &body) / 10.0).min(1.0);
        c += 1.0 * (length_inside(pipe, &super::scene::grown(&body, 9.0)) / 60.0).min(0.6);
    }
    for other in placed {
        for u in pipe.windows(2) {
            for v in other.windows(2) {
                if super::cost::crossing(&u[0], &u[1], &v[0], &v[1]).is_some() {
                    c += 2.5;
                }
                let gap = segment_gap(u, v);
                if gap < 20.0 {
                    c += 1.2 * (1.0 - gap / 20.0);
                }
            }
        }
    }
    c
}

/// How far apart two axis-aligned segments are.
fn segment_gap(u: &[Point], v: &[Point]) -> f64 {
    let b = |w: &[Point]| Rect {
        left: w[0].x.min(w[1].x),
        right: w[0].x.max(w[1].x),
        top: w[0].y.min(w[1].y),
        bottom: w[0].y.max(w[1].y),
    };
    let (a, b) = (b(u), b(v));
    let dx = (a.left - b.right).max(b.left - a.right).max(0.0);
    let dy = (a.top - b.bottom).max(b.top - a.bottom).max(0.0);
    dx.hypot(dy)
}

/// The faces a flow between two stocks is best drawn on where nothing else
/// about its chain is known: used when its current ones stop working.
fn best_faces(scene: &Scene, from: usize, to: usize, valve: usize) -> (Anchor, Anchor) {
    let stocks: Vec<usize> = (0..scene.info.len())
        .filter(|&i| scene.info[i].kind == Kind::Stock)
        .collect();
    let others: Vec<Vec<Point>> = [from, to]
        .iter()
        .flat_map(|&s| scene.node_flows[s].iter())
        .filter(|&&f| f != valve)
        .map(|&f| scene.nodes[f].pipe.clone())
        .filter(|p| p.len() >= 2)
        .collect();
    cheapest_route(scene, from, to, &stocks, &others)
}

/// The cheapest pair of anchors for a pipe from one stock to another.
fn cheapest_route(
    scene: &Scene,
    from: usize,
    to: usize,
    stocks: &[usize],
    placed: &[Vec<Point>],
) -> (Anchor, Anchor) {
    let mut best: Option<(f64, Anchor, Anchor)> = None;
    for fa in FACES {
        for fb in FACES {
            for oa in fa.slots() {
                for ob in fb.slots() {
                    let a = Anchor {
                        stock: from,
                        face: fa,
                        off: oa,
                    };
                    let b = Anchor {
                        stock: to,
                        face: fb,
                        off: ob,
                    };
                    let Some(pipe) = pipe_between(scene, &a, &b, 0.5) else {
                        continue;
                    };
                    let c = pipe_cost(scene, &pipe, stocks, placed)
                        + 0.05 * (f64::from(oa != 0.0) + f64::from(ob != 0.0));
                    if best.is_none_or(|(least, _, _)| c < least - 1e-9) {
                        best = Some((c, a, b));
                    }
                }
            }
        }
    }
    best.map(|(_, a, b)| (a, b)).unwrap_or((
        Anchor {
            stock: from,
            face: Face::Right,
            off: 0.0,
        },
        Anchor {
            stock: to,
            face: Face::Left,
            off: 0.0,
        },
    ))
}

/// The stocks of each chain: stocks joined, directly or through others, by
/// flows.
pub(crate) fn chains(scene: &Scene) -> Vec<Vec<usize>> {
    let n = scene.info.len();
    let mut chain_of = vec![usize::MAX; n];
    let mut out: Vec<Vec<usize>> = Vec::new();
    for start in 0..n {
        if scene.info[start].kind != Kind::Stock || chain_of[start] != usize::MAX {
            continue;
        }
        let id = out.len();
        let mut members = Vec::new();
        let mut queue = VecDeque::from([start]);
        chain_of[start] = id;
        while let Some(s) = queue.pop_front() {
            members.push(s);
            for &f in &scene.node_flows[s] {
                for end in scene.info[f].ends.iter().flatten() {
                    if scene.info[*end].kind == Kind::Stock && chain_of[*end] == usize::MAX {
                        chain_of[*end] = id;
                        queue.push_back(*end);
                    }
                }
            }
        }
        out.push(members);
    }
    out
}

/// Lay each chain's stocks out on a grid, route its flows, and return the
/// flows. Chains are left at the origin, one on top of another; arranging them
/// is `arrange`'s job.
pub(crate) fn draw_chains(scene: &mut Scene, seed: u64) -> Vec<Flow> {
    let mut flows: Vec<Flow> = Vec::new();
    for (c, stocks) in chains(scene).iter().enumerate() {
        shape_stocks(scene, stocks, seed ^ (c as u64));
        let mut valves: Vec<usize> = stocks
            .iter()
            .flat_map(|&s| scene.node_flows[s].iter().copied())
            .collect();
        valves.sort_unstable();
        valves.dedup();
        flows.extend(draw_flows(scene, &valves, stocks, Vec::new()));
    }
    let drawn: HashSet<usize> = flows.iter().map(|f| f.valve).collect();
    let free: Vec<usize> = (0..scene.info.len())
        .filter(|v| scene.info[*v].kind == Kind::Valve && !drawn.contains(v))
        .collect();
    flows.extend(draw_flows(scene, &free, &[], Vec::new()));
    flows
}

/// Both stocks a flow joins, where it joins two.
fn between(scene: &Scene, valve: usize) -> Option<(usize, usize)> {
    match scene.info[valve].ends {
        [Some(a), Some(b)]
            if scene.info[a].kind == Kind::Stock && scene.info[b].kind == Kind::Stock =>
        {
            Some((a, b))
        }
        _ => None,
    }
}

/// Lay `stocks` out on a grid about the origin, by the flows among them.
pub(crate) fn shape_stocks(scene: &mut Scene, stocks: &[usize], seed: u64) {
    let index: HashMap<usize, usize> = stocks.iter().enumerate().map(|(k, &s)| (s, k)).collect();
    let mut valves: Vec<usize> = stocks
        .iter()
        .flat_map(|&s| scene.node_flows[s].iter().copied())
        .collect();
    valves.sort_unstable();
    valves.dedup();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut side_flows = vec![0usize; stocks.len()];
    for &v in &valves {
        let ends = scene.info[v].ends.map(|e| e.and_then(|s| index.get(&s)));
        match ends {
            [Some(&a), Some(&b)] => edges.push((a, b)),
            _ => {
                for k in ends.into_iter().flatten() {
                    side_flows[*k] += 1;
                }
            }
        }
    }
    let cells = embed(stocks.len(), &edges, &side_flows, seed);
    for (&s, (col, row)) in stocks.iter().zip(&cells) {
        scene.nodes[s].c = pt(*col as f64 * STOCK_PITCH_X, *row as f64 * STOCK_PITCH_Y);
        scene.refresh_node(s);
    }
}

/// Route the flows `valves` from scratch, around `stocks` and the pipes in
/// `placed`: first the ones that can run straight, so that a pipe that must go
/// around goes around them, and the ones to clouds after.
pub(crate) fn draw_flows(
    scene: &mut Scene,
    valves: &[usize],
    stocks: &[usize],
    mut placed: Vec<Vec<Point>>,
) -> Vec<Flow> {
    let mut flows = Vec::new();
    let mut order: Vec<(f64, usize, usize, usize)> = valves
        .iter()
        .filter_map(|&v| {
            let (a, b) = between(scene, v)?;
            let (p, q) = (scene.nodes[a].c, scene.nodes[b].c);
            Some(((q.x - p.x).abs() + (q.y - p.y).abs(), v, a, b))
        })
        .collect();
    order.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    for (_, v, a, b) in order {
        let (from, to) = cheapest_route(scene, a, b, stocks, &placed);
        let mut flow = Flow {
            valve: v,
            clouds: [None, None],
            route: Route::Between {
                from,
                to,
                mid: 0.5,
                valve: 0.5,
            },
        };
        place_flow(scene, &mut flow);
        placed.push(scene.nodes[v].pipe.clone());
        flows.push(flow);
    }
    for &v in valves {
        if between(scene, v).is_some() {
            continue;
        }
        let is = |end: usize, kind: Kind| {
            scene.info[v].ends[end].filter(|&j| scene.info[j].kind == kind)
        };
        if is(0, Kind::Stock).is_some() || is(1, Kind::Stock).is_some() {
            flows.push(draw_side_flow(scene, v, stocks, &mut placed));
        } else {
            let mut flow = Flow {
                valve: v,
                clouds: [is(0, Kind::Cloud), is(1, Kind::Cloud)],
                route: Route::Free,
            };
            place_flow(scene, &mut flow);
            flows.push(flow);
        }
    }
    flows
}

/// `flow`, drawn on the faces that suit its stocks best where they now are.
pub(crate) fn rerouted(scene: &Scene, flow: &Flow) -> Flow {
    match flow.route {
        Route::Between {
            from, to, valve, ..
        } => {
            let (from, to) = best_faces(scene, from.stock, to.stock, flow.valve);
            Flow {
                route: Route::Between {
                    from,
                    to,
                    mid: 0.5,
                    valve,
                },
                ..*flow
            }
        }
        Route::Cloud { .. } | Route::Free => *flow,
    }
}

/// Draw a flow between a stock and a cloud on the stock's freest face: an
/// inflow in from the left and an outflow out to the right where those are
/// free, as modelers draw them.
fn draw_side_flow(
    scene: &mut Scene,
    v: usize,
    stocks: &[usize],
    placed: &mut Vec<Vec<Point>>,
) -> Flow {
    let ends = scene.info[v].ends;
    let outflow = ends[0].is_some_and(|j| scene.info[j].kind == Kind::Stock);
    let stock = ends[usize::from(!outflow)].expect("a side flow has a stock");
    let cloud = ends[usize::from(outflow)].filter(|&j| scene.info[j].kind == Kind::Cloud);
    let preference = if outflow {
        [Face::Right, Face::Bottom, Face::Top, Face::Left]
    } else {
        [Face::Left, Face::Top, Face::Bottom, Face::Right]
    };
    let mut best: Option<(f64, Flow, Vec<Point>)> = None;
    for (rank, face) in preference.into_iter().enumerate() {
        for off in face.slots() {
            let mut flow = Flow {
                valve: v,
                clouds: if outflow {
                    [None, cloud]
                } else {
                    [cloud, None]
                },
                route: Route::Cloud {
                    stock: Anchor { stock, face, off },
                    reach: CLOUD_REACH,
                    valve: 0.5,
                    outflow,
                },
            };
            place_flow(scene, &mut flow);
            let pipe = scene.nodes[v].pipe.clone();
            let mut c = 0.25 * rank as f64 + 0.1 * f64::from(off != 0.0);
            for &s in stocks {
                if s != stock {
                    let r = super::scene::grown(&scene.nodes[s].shape, 16.0);
                    c += 4.0 * (length_inside(&pipe, &r) / 20.0).min(1.0);
                }
            }
            for other in placed.iter() {
                for u in pipe.windows(2) {
                    for w in other.windows(2) {
                        let gap = segment_gap(u, w);
                        if gap < 24.0 {
                            c += 2.0 * (1.0 - gap / 24.0);
                        }
                    }
                }
            }
            if best.as_ref().is_none_or(|(least, _, _)| c < least - 1e-9) {
                best = Some((c, flow, pipe));
            }
        }
    }
    let (_, mut flow, pipe) = best.expect("a face is always chosen");
    place_flow(scene, &mut flow);
    placed.push(pipe);
    flow
}

/// Positions on a grid, as (column, row), for `n` stocks joined by the directed
/// `edges`: flows between neighbors on a row read left to right, columns carry
/// what a row cannot, and no pipe has to run through a stock.
fn embed(n: usize, edges: &[(usize, usize)], side_flows: &[usize], seed: u64) -> Vec<(i32, i32)> {
    if n == 1 {
        return vec![(0, 0)];
    }
    let mut cells = layered(n, edges);
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in edges {
        neighbors[a].push(b);
        neighbors[b].push(a);
    }
    let cost = |cells: &[(i32, i32)]| embedding_cost(cells, edges, side_flows);
    let mut current = cost(&cells);
    let mut best = (current, cells.clone());
    let floor = edges.len() as f64 * 1e-9;
    let mut rng = StdRng::seed_from_u64(seed);
    let steps = (1500 * n).min(30_000);
    for step in 0..steps {
        if best.0 <= floor {
            break;
        }
        let t = 1.2 * (1.0 - step as f64 / steps as f64) + 0.02;
        let i = rng.random_range(0..n);
        let target = if !neighbors[i].is_empty() && rng.random_range(0..4) != 0 {
            let j = neighbors[i][rng.random_range(0..neighbors[i].len())];
            let (dc, dr) =
                [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1)][rng.random_range(0..6)];
            (cells[j].0 + dc, cells[j].1 + dr)
        } else {
            let j = rng.random_range(0..n);
            (
                cells[j].0 + rng.random_range(-1..=1),
                cells[j].1 + rng.random_range(-1..=1),
            )
        };
        let from = cells[i];
        if from == target {
            continue;
        }
        let swapped = cells.iter().position(|&c| c == target);
        cells[i] = target;
        if let Some(j) = swapped {
            cells[j] = from;
        }
        let next = cost(&cells);
        if next <= current || rng.random::<f64>() < ((current - next) / t).exp() {
            current = next;
            if next < best.0 - 1e-9 {
                best = (next, cells.clone());
            }
        } else {
            cells[i] = from;
            if let Some(j) = swapped {
                cells[j] = target;
            }
        }
    }
    best.1
}

fn embedding_cost(cells: &[(i32, i32)], edges: &[(usize, usize)], side_flows: &[usize]) -> f64 {
    let mut total = 0.0;
    let taken: HashSet<(i32, i32)> = cells.iter().copied().collect();
    let between = |a: (i32, i32), b: (i32, i32)| -> usize {
        let mut count = 0;
        if a.1 == b.1 {
            for c in (a.0.min(b.0) + 1)..a.0.max(b.0) {
                count += usize::from(taken.contains(&(c, a.1)));
            }
        } else if a.0 == b.0 {
            for r in (a.1.min(b.1) + 1)..a.1.max(b.1) {
                count += usize::from(taken.contains(&(a.0, r)));
            }
        }
        count
    };
    let mut faces = vec![[false; 4]; cells.len()];
    for &(i, j) in edges {
        if i == j {
            continue;
        }
        let (a, b) = (cells[i], cells[j]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let far = (dx.abs() + dy.abs() - 1) as f64;
        total += match (dx, dy) {
            (dx, 0) if dx > 0 => 0.6 * far,
            (_, 0) => 0.8 + 0.6 * far,
            (0, _) => 0.5 + 0.6 * far,
            (dx, _) => 1.1 + 0.5 * (far - 1.0) + if dx < 0 { 0.5 } else { 0.0 },
        };
        total += 2.5 * between(a, b) as f64;
        if dy == 0 {
            faces[i][usize::from(dx < 0)] = true;
            faces[j][usize::from(dx > 0)] = true;
        } else if dx == 0 {
            faces[i][2 + usize::from(dy < 0)] = true;
            faces[j][2 + usize::from(dy > 0)] = true;
        }
    }
    // A stock keeps a face for each of its side flows where it can.
    for (used, &side) in faces.iter().zip(side_flows) {
        let free = used.iter().filter(|u| !**u).count();
        total += 0.6 * side.saturating_sub(free) as f64;
    }
    // Two straight pipes crossing on the grid.
    let straight: Vec<((i32, i32), (i32, i32))> = edges
        .iter()
        .map(|&(i, j)| (cells[i], cells[j]))
        .filter(|(a, b)| a.0 == b.0 || a.1 == b.1)
        .collect();
    for (k, (a, b)) in straight.iter().enumerate() {
        for (c, d) in &straight[k + 1..] {
            let (h, v) = if a.1 == b.1 && c.0 == d.0 {
                ((a, b), (c, d))
            } else if a.0 == b.0 && c.1 == d.1 {
                ((c, d), (a, b))
            } else {
                continue;
            };
            let inside = |x: i32, p: i32, q: i32| x > p.min(q) && x < p.max(q);
            if inside(v.0.0, h.0.0, h.1.0) && inside(h.0.1, v.0.1, v.1.1) {
                total += 2.0;
            }
        }
    }
    // A chain is a row before it is a block.
    let rows: HashSet<i32> = cells.iter().map(|c| c.1).collect();
    total + 0.05 * (rows.len() as f64 - 1.0)
}

/// A first placement: each stock a column after the longest path of flows into
/// it, spread over rows within a column.
fn layered(n: usize, edges: &[(usize, usize)]) -> Vec<(i32, i32)> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut inflow = vec![0usize; n];
    for &(a, b) in edges {
        out[a].push(b);
        inflow[b] += 1;
    }
    // Depth-first, ignoring the edges that close a cycle.
    let mut order = Vec::new();
    let mut state = vec![0u8; n];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots: Vec<usize> = (0..n).collect();
    roots.sort_by_key(|&i| (inflow[i], i));
    for root in roots {
        if state[root] != 0 {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        state[root] = 1;
        while let Some((i, k)) = stack.pop() {
            if k < out[i].len() {
                stack.push((i, k + 1));
                let j = out[i][k];
                if state[j] != 1 {
                    forward[i].push(j);
                }
                if state[j] == 0 {
                    state[j] = 1;
                    stack.push((j, 0));
                }
            } else {
                state[i] = 2;
                order.push(i);
            }
        }
    }
    let mut col = vec![0i32; n];
    for &i in order.iter().rev() {
        for &j in &forward[i] {
            col[j] = col[j].max(col[i] + 1);
        }
    }
    let mut used: HashMap<i32, i32> = HashMap::new();
    let mut cells = vec![(0, 0); n];
    for &i in order.iter().rev() {
        let slot = used.entry(col[i]).or_insert(0);
        // Rows outward from the first: 0, 1, -1, 2, ...
        let row = if *slot % 2 == 1 {
            (*slot + 1) / 2
        } else {
            -(*slot / 2)
        };
        *slot += 1;
        cells[i] = (col[i], row);
    }
    cells
}

#[cfg(test)]
#[path = "backbone_tests.rs"]
mod tests;
