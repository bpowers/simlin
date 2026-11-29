// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! A whole diagram composed from its elements: each connected part drawn on its
//! own (chains shaped, nodes arranged, then everything searched together), and
//! the parts set out on one page.

use std::collections::{HashMap, HashSet};

use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::LinkShape;
use simlin_diagram::common::{Point, Rect};

use super::anneal::{Effort, Freedom, Search};
use super::arrange::arrange;
use super::backbone::{Anchor, Flow, Route, chains, draw_chains, place_flow};
use super::ghosts::add_ghosts;
use super::scene::{Kind, LabelVariant, Scene, union};
use super::text::{default_wrapping, wrappings};

/// Space kept around a part of a diagram that shares no link with the rest.
const PART_MARGIN: f64 = 20.0;
/// And around one with a chain in it, which its parameters may yet join.
const CHAIN_MARGIN: f64 = 38.0;

/// The proportions parts are packed toward, width over height.
const PAGE_SHAPE: f64 = 1.6;

/// How a diagram is searched for: many starts briefly, the best of them
/// longer, the best of those to the end. Where a search ends up depends more
/// on where it starts than on how long it runs, so a start that does not look
/// promising early is worth no more time.
#[derive(Clone, Debug)]
pub(crate) struct Race {
    /// How many starts.
    pub(crate) starts: usize,
    /// Each round's search, and how many go on from it.
    pub(crate) rounds: Vec<(Effort, usize)>,
}

const SKETCH: Effort = Effort {
    per_node: 50,
    more: 2_000,
    most: 10_000,
    hot: 0.5,
    cold: 0.04,
};
const REFINE: Effort = Effort {
    per_node: 200,
    more: 8_000,
    most: 40_000,
    hot: 0.3,
    cold: 0.02,
};
const FINISH: Effort = Effort {
    per_node: 600,
    more: 20_000,
    most: 130_000,
    hot: 0.3,
    cold: 0.007,
};
/// The search after ghosts are added to a drawn diagram.
pub(crate) const REDRAW: Effort = Effort {
    per_node: 250,
    more: 6_000,
    most: 90_000,
    hot: 0.22,
    cold: 0.007,
};

impl Race {
    /// The race a diagram made for someone to read is drawn by. Where there are
    /// no threads to run it on it is a third as long, and its diagrams cost
    /// about a twentieth more.
    pub(crate) fn thorough() -> Race {
        if cfg!(target_arch = "wasm32") {
            return Race {
                starts: 6,
                rounds: vec![(SKETCH, 2), (REFINE, 1), (FINISH, 1)],
            };
        }
        Race {
            starts: 20,
            rounds: vec![(SKETCH, 6), (REFINE, 3), (FINISH, 1)],
        }
    }

    /// For a part of one node, which has nothing to search for but its name.
    fn alone() -> Race {
        const NAME: Effort = Effort {
            per_node: 0,
            more: 0,
            most: 0,
            hot: 1.0,
            cold: 1.0,
        };
        Race {
            starts: 1,
            rounds: vec![(NAME, 1)],
        }
    }

    /// A single start searched once: a sound diagram, quickly.
    pub(crate) fn quick() -> Race {
        Race {
            starts: 1,
            rounds: vec![(REFINE, 1)],
        }
    }

    fn run(&self, part: &[ViewElement], names: &Names, seed: u64) -> (Scene, Vec<Flow>) {
        let mut field: Vec<(f64, Scene, Vec<Flow>)> =
            each((0..self.starts as u64).collect(), |t| {
                let (scene, flows) = begin(part, names, seed.wrapping_mul(1_000).wrapping_add(t));
                (f64::INFINITY, scene, flows)
            });
        for (round, (effort, keep)) in self.rounds.iter().enumerate() {
            let runners = field.into_iter().enumerate().collect();
            field = each(runners, |(lane, (_, mut scene, mut flows))| {
                let seed = seed ^ ((round as u64) << 32) ^ ((lane as u64) << 40);
                let all = Freedom::full(&scene);
                let cost = Search::new(&mut scene, &mut flows, &all, seed).run(effort);
                (cost, scene, flows)
            });
            field.sort_by(|a, b| a.0.total_cmp(&b.0));
            field.truncate(*keep);
        }
        let (_, scene, flows) = field.swap_remove(0);
        (scene, flows)
    }
}

/// `f` of each item, in parallel where there are threads, in the items' order.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn each<T: Send, U: Send>(items: Vec<T>, f: impl Fn(T) -> U + Send + Sync) -> Vec<U> {
    use rayon::prelude::*;
    items.into_par_iter().map(f).collect()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn each<T, U>(items: Vec<T>, f: impl Fn(T) -> U) -> Vec<U> {
    items.into_iter().map(f).collect()
}

/// Elements (links included) below which a diagram is drawn without ghosts:
/// it is small enough to follow every link.
pub(crate) const GHOSTS_FROM: usize = 30;

/// Lay out `elements` from scratch: positions, pipes, label sides and
/// wrappings and link shapes are all chosen here, whatever they were, and
/// ghosts are added where they pay. The diagram's top-left corner ends up at
/// `(margin, margin)`; returns the page it takes.
pub(crate) fn compose(
    elements: &mut Vec<ViewElement>,
    is_arrayed: &(dyn Fn(&str) -> bool + Sync),
    race: &Race,
    seed: u64,
    margin: f64,
) -> Option<Rect> {
    let mut names = Names {
        plain: elements
            .iter()
            .filter_map(|e| e.get_name().map(|n| (e.get_uid(), n.to_string())))
            .collect(),
        settled: HashMap::new(),
        is_arrayed,
    };
    let order: HashMap<i32, usize> = elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.get_uid(), i))
        .collect();
    let mut next_uid = elements.iter().map(ViewElement::get_uid).max().unwrap_or(0);
    let mut alloc = || {
        next_uid += 1;
        next_uid
    };

    // Ghosts first: they decide which parts are connected at all.
    let mut parts: Vec<Vec<ViewElement>> = Vec::new();
    for mut part in split(std::mem::take(elements)) {
        if part.len() > GHOSTS_FROM {
            let (mut scene, mut flows) = begin(&part, &names, seed);
            let all = Freedom::full(&scene);
            Search::new(&mut scene, &mut flows, &all, seed).run(&SKETCH);
            if add_ghosts(&scene, &mut part, |_| true, &mut alloc) {
                names.settle(&part, false);
                parts.extend(split(part));
                continue;
            }
        }
        parts.push(part);
    }

    let mut drawn: Vec<Vec<ViewElement>> = Vec::new();
    for mut part in parts {
        let alone = Race::alone();
        let race = if part.len() == 1 { &alone } else { race };
        let (scene, flows) = race.run(&part, &names, seed);
        write_back(&scene, &flows, &mut part, |_| true);
        if part.len() > GHOSTS_FROM && add_ghosts(&scene, &mut part, |_| true, &mut alloc) {
            names.settle(&part, true);
            for mut piece in split(part) {
                let (mut scene, mut flows) = resume(&piece, &names, &flows, &scene);
                let all = Freedom::full(&scene);
                Search::new(&mut scene, &mut flows, &all, seed).run(&REDRAW);
                write_back(&scene, &flows, &mut piece, |_| true);
                drawn.push(piece);
            }
        } else {
            drawn.push(part);
        }
    }

    let mut footprints: Vec<Footprint> = drawn
        .iter()
        .map(|part| {
            let scene = scene_with_names(part, &names);
            let chain = scene.info.iter().any(|i| i.kind == Kind::Stock);
            Footprint {
                boxes: scene
                    .node_box
                    .iter()
                    .chain(&scene.link_box)
                    .copied()
                    .collect(),
                margin: if chain { CHAIN_MARGIN } else { PART_MARGIN },
            }
        })
        .collect();
    let shifts = pack(&footprints);
    for (footprint, by) in footprints.iter_mut().zip(&shifts) {
        for b in &mut footprint.boxes {
            *b = moved(b, by.x, by.y);
        }
    }
    let page = footprints
        .iter()
        .flat_map(|f| f.boxes.iter().copied())
        .reduce(union);
    let (dx, dy) = page.map_or((0.0, 0.0), |page| {
        ((margin - page.left).round(), (margin - page.top).round())
    });
    for (part, by) in drawn.into_iter().zip(shifts) {
        for mut e in part {
            translate(&mut e, by.x + dx, by.y + dy);
            elements.push(e);
        }
    }
    // Elements keep the order they came in; what was added follows.
    elements.sort_by_key(|e| {
        let uid = e.get_uid();
        (order.get(&uid).copied().unwrap_or(usize::MAX), uid)
    });
    page.map(|page| moved(&page, dx, dy))
}

fn moved(r: &Rect, dx: f64, dy: f64) -> Rect {
    Rect {
        left: r.left + dx,
        right: r.right + dx,
        top: r.top + dy,
        bottom: r.bottom + dy,
    }
}

/// A drawn diagram's scene again, for `piece` of it: its flows as they were
/// routed in `scene`.
pub(crate) fn resume(
    piece: &[ViewElement],
    names: &Names,
    flows: &[Flow],
    scene: &Scene,
) -> (Scene, Vec<Flow>) {
    let mut next = scene_with_names(piece, names);
    next.corner = scene.corner;
    let there = |i: usize| next.by_uid.get(&scene.info[i].uid).copied();
    let anchor = |a: Anchor| there(a.stock).map(|stock| Anchor { stock, ..a });
    let kept = flows
        .iter()
        .filter_map(|f| {
            Some(Flow {
                valve: there(f.valve)?,
                clouds: f.clouds.map(|c| c.and_then(there)),
                route: match f.route {
                    Route::Between {
                        from,
                        to,
                        mid,
                        valve,
                    } => Route::Between {
                        from: anchor(from)?,
                        to: anchor(to)?,
                        mid,
                        valve,
                    },
                    Route::Cloud {
                        stock,
                        reach,
                        valve,
                        outflow,
                    } => Route::Cloud {
                        stock: anchor(stock)?,
                        reach,
                        valve,
                        outflow,
                    },
                    Route::Free => Route::Free,
                },
            })
        })
        .collect();
    (next, kept)
}

/// `view` with every name sided and wrapped as a diagram drawn here would have
/// it, and nothing else changed: what an arrangement made in another tool,
/// whose names are drawn differently, is worth as an arrangement.
#[cfg(any(test, feature = "layout_eval"))]
pub(crate) fn with_names_placed(
    view: &simlin_base::datamodel::StockFlow,
    is_arrayed: &(dyn Fn(&str) -> bool + Sync),
) -> simlin_base::datamodel::StockFlow {
    let mut elements: Vec<ViewElement> = view.elements.to_vec();
    let names = Names {
        plain: elements
            .iter()
            .filter_map(|e| {
                let name = e.get_name()?;
                Some((e.get_uid(), name.replace("\\n", " ").replace('\n', " ")))
            })
            .collect(),
        settled: HashMap::new(),
        is_arrayed,
    };
    let mut scene = scene_with_names(&elements, &names);
    let freedom = Freedom {
        node: vec![false; scene.info.len()],
        name: vec![true; scene.info.len()],
        link: vec![false; scene.links.len()],
    };
    let mut flows = Vec::new();
    Search::new(&mut scene, &mut flows, &freedom, 1).run(&REFINE);
    write_back(&scene, &flows, &mut elements, |uid| {
        scene.by_uid.contains_key(&uid)
    });
    simlin_base::datamodel::StockFlow {
        elements: elements.into(),
        ..view.clone()
    }
}

/// The names of a diagram's variables, by uid.
pub(crate) struct Names<'a> {
    /// As the model gives them.
    pub(crate) plain: HashMap<i32, String>,
    /// The wrapping of each variable drawn again as a ghost: the ghost, which
    /// may be in another part of the diagram, draws it too.
    pub(crate) settled: HashMap<i32, String>,
    pub(crate) is_arrayed: &'a (dyn Fn(&str) -> bool + Sync),
}

impl Names<'_> {
    /// Settle the wrapping of every variable `elements` has a ghost of: as it
    /// is now drawn in `elements`, or else its best.
    fn settle(&mut self, elements: &[ViewElement], drawn: bool) {
        for e in elements {
            let ViewElement::Alias(a) = e else { continue };
            let uid = a.alias_of_uid;
            if self.settled.contains_key(&uid) {
                continue;
            }
            let now = elements
                .iter()
                .find(|e| e.get_uid() == uid)
                .and_then(|e| e.get_name())
                .filter(|_| drawn)
                .map(str::to_string);
            let name = now.or_else(|| self.plain.get(&uid).map(|plain| default_wrapping(plain)));
            if let Some(name) = name {
                self.settled.insert(uid, name);
            }
        }
    }
}

/// The scene `elements` draw, with every wrapping of every name on offer.
pub(crate) fn scene_with_names(elements: &[ViewElement], names: &Names) -> Scene {
    let mut scene = Scene::from_elements(elements, names.is_arrayed);
    let sources: HashMap<i32, i32> = elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Alias(a) => Some((a.uid, a.alias_of_uid)),
            _ => None,
        })
        .collect();
    for i in 0..scene.info.len() {
        let uid = scene.info[i].uid;
        if let Some(name) = names.settled.get(sources.get(&uid).unwrap_or(&uid)) {
            scene.info[i].labels = vec![LabelVariant::new(name)];
            scene.nodes[i].wrap = 0;
            continue;
        }
        let Some(name) = names.plain.get(&uid) else {
            continue;
        };
        let now = scene.info[i].labels.first().map(|l| l.name.clone());
        let labels: Vec<LabelVariant> = wrappings(name)
            .iter()
            .map(|n| LabelVariant::new(n))
            .collect();
        scene.nodes[i].wrap = labels
            .iter()
            .position(|l| Some(&l.name) == now.as_ref())
            .unwrap_or(0);
        scene.info[i].labels = labels;
    }
    scene.refresh_all();
    scene
}

/// A first placement of everything.
fn begin(elements: &[ViewElement], names: &Names, seed: u64) -> (Scene, Vec<Flow>) {
    let mut scene = scene_with_names(elements, names);
    for link in &mut scene.links {
        link.bow = 0.0;
    }
    let mut flows = draw_chains(&mut scene, seed);
    let chain_list = chains(&scene);
    arrange(&mut scene, &chain_list, seed);
    for flow in &mut flows {
        place_flow(&mut scene, flow);
    }
    scene.refresh_all();
    (scene, flows)
}

/// Write a scene's positions, pipes, names and bows onto the elements it was
/// built from, those whose uid `writes` accepts.
pub(crate) fn write_back(
    scene: &Scene,
    flows: &[Flow],
    elements: &mut [ViewElement],
    writes: impl Fn(i32) -> bool,
) {
    let redrawn: HashMap<usize, &Flow> = flows.iter().map(|f| (f.valve, f)).collect();
    let links: HashMap<i32, usize> = scene
        .links
        .iter()
        .enumerate()
        .map(|(k, l)| (l.uid, k))
        .collect();
    for e in elements.iter_mut().filter(|e| writes(e.get_uid())) {
        if let ViewElement::Link(l) = e {
            let Some(&k) = links.get(&l.uid) else {
                continue;
            };
            let link = &scene.links[k];
            l.shape = if link.is_straight() {
                LinkShape::Straight
            } else {
                LinkShape::Arc(super::scene::wrap_degrees(link.chord + link.bow))
            };
            continue;
        }
        let Some(&i) = scene.by_uid.get(&e.get_uid()) else {
            continue;
        };
        let node = &scene.nodes[i];
        let name = scene.info[i].labels.get(node.wrap).map(|v| v.name.clone());
        match e {
            ViewElement::Aux(a) => {
                (a.x, a.y, a.label_side) = (node.c.x, node.c.y, node.side);
                if let Some(name) = name {
                    a.name = name;
                }
            }
            ViewElement::Stock(s) => {
                (s.x, s.y, s.label_side) = (node.c.x, node.c.y, node.side);
                if let Some(name) = name {
                    s.name = name;
                }
            }
            ViewElement::Module(m) => {
                (m.x, m.y, m.label_side) = (node.c.x, node.c.y, node.side);
                if let Some(name) = name {
                    m.name = name;
                }
            }
            ViewElement::Alias(a) => (a.x, a.y, a.label_side) = (node.c.x, node.c.y, node.side),
            ViewElement::Cloud(c) => (c.x, c.y) = (node.c.x, node.c.y),
            ViewElement::Flow(f) => {
                (f.x, f.y, f.label_side) = (node.c.x, node.c.y, node.side);
                if let Some(name) = name {
                    f.name = name;
                }
                if redrawn.contains_key(&i) {
                    let ends = scene.info[i].ends;
                    let last = node.pipe.len() - 1;
                    f.points = node
                        .pipe
                        .iter()
                        .enumerate()
                        .map(|(k, p)| simlin_base::datamodel::view_element::FlowPoint {
                            x: p.x,
                            y: p.y,
                            attached_to_uid: match k {
                                0 => ends[0].map(|j| scene.info[j].uid),
                                k if k == last => ends[1].map(|j| scene.info[j].uid),
                                _ => None,
                            },
                        })
                        .collect();
                }
            }
            ViewElement::Link(_) | ViewElement::Group(_) => {}
        }
    }
}

/// The connected parts of a diagram, in the order their first element is
/// listed.
fn split(elements: Vec<ViewElement>) -> Vec<Vec<ViewElement>> {
    let index: HashMap<i32, usize> = elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.get_uid(), i))
        .collect();
    let mut parent: Vec<usize> = (0..elements.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut join = |i: usize, uid: i32| {
        if let Some(&j) = index.get(&uid) {
            let (a, b) = (root(&mut parent, i), root(&mut parent, j));
            parent[a.max(b)] = a.min(b);
        }
    };
    for (i, e) in elements.iter().enumerate() {
        match e {
            ViewElement::Link(l) => {
                join(i, l.from_uid);
                join(i, l.to_uid);
            }
            ViewElement::Flow(f) => {
                for p in &f.points {
                    if let Some(uid) = p.attached_to_uid {
                        join(i, uid);
                    }
                }
            }
            ViewElement::Cloud(c) => join(i, c.flow_uid),
            _ => {}
        }
    }
    let mut parts: Vec<Vec<ViewElement>> = Vec::new();
    let mut part_of: HashMap<usize, usize> = HashMap::new();
    for (i, e) in elements.into_iter().enumerate() {
        let r = root(&mut parent, i);
        let p = *part_of.entry(r).or_insert_with(|| {
            parts.push(Vec::new());
            parts.len() - 1
        });
        parts[p].push(e);
    }
    parts
}

/// The grid parts are fitted together on.
const CELL: f64 = 16.0;

/// What a part of a diagram draws, and the space it is to be given.
struct Footprint {
    boxes: Vec<Rect>,
    margin: f64,
}

/// How far to move each part, given the boxes it draws, so that together they
/// make one compact page of moderate proportions: of the pages of several widths
/// they might be set out on, the best.
fn pack(parts: &[Footprint]) -> Vec<Point> {
    let bounds: Vec<Option<Rect>> = parts
        .iter()
        .map(|part| part.boxes.iter().copied().reduce(union))
        .collect();
    let size = |i: usize| bounds[i].map_or(0.0, |b| (b.right - b.left) * (b.bottom - b.top));
    let mut order: Vec<usize> = (0..parts.len()).filter(|&i| bounds[i].is_some()).collect();
    order.sort_by(|&a, &b| size(b).total_cmp(&size(a)).then(a.cmp(&b)));
    let shapes: Vec<Shape> = parts
        .iter()
        .zip(&bounds)
        .map(|(part, b)| Shape::of(part, b.as_ref()))
        .collect();

    let area: f64 = shapes.iter().map(|s| s.cells.len() as f64).sum();
    let even = (area * PAGE_SHAPE).sqrt();
    let mut best: Option<(f64, Vec<(i64, i64)>)> = None;
    for scale in [0.8, 1.0, 1.25, 1.6, f64::INFINITY] {
        let (cost, at) = set_out(&shapes, &order, even * scale);
        if best.as_ref().is_none_or(|(least, _)| cost < *least) {
            best = Some((cost, at));
        }
    }
    let (_, at) = best.expect("some width was tried");
    at.into_iter()
        .zip(&bounds)
        .map(|((x, y), b)| {
            let b = b.unwrap_or(Rect {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            });
            Point {
                x: (x as f64 * CELL - b.left).round(),
                y: (y as f64 * CELL - b.top).round(),
            }
        })
        .collect()
}

/// The cells of the page's grid a part covers, margin included, from its
/// top-left corner.
struct Shape {
    cells: Vec<(i64, i64)>,
    w: i64,
    h: i64,
}

impl Shape {
    fn of(part: &Footprint, bounds: Option<&Rect>) -> Shape {
        let Some(bounds) = bounds else {
            return Shape {
                cells: Vec::new(),
                w: 0,
                h: 0,
            };
        };
        let mut cells = HashSet::new();
        for b in &part.boxes {
            let cell = |v: f64| (v / CELL).floor() as i64;
            let m = part.margin;
            for x in cell(b.left - bounds.left - m)..=cell(b.right - bounds.left + m) {
                for y in cell(b.top - bounds.top - m)..=cell(b.bottom - bounds.top + m) {
                    cells.insert((x, y));
                }
            }
        }
        let mut cells: Vec<(i64, i64)> = cells.into_iter().collect();
        cells.sort_unstable();
        Shape {
            cells,
            w: ((bounds.right - bounds.left) / CELL).ceil() as i64 + 2,
            h: ((bounds.bottom - bounds.top) / CELL).ceil() as i64 + 2,
        }
    }
}

/// Set parts out in `order` on a page no wider than `width` where that holds
/// them: each where it adds least to the page, in the empty corners of what is
/// already there where it fits. Returns what the page costs and where each is.
fn set_out(shapes: &[Shape], order: &[usize], width: f64) -> (f64, Vec<(i64, i64)>) {
    let page_cost = |w: i64, h: i64| {
        let (w, h) = (w as f64, h as f64);
        w * h * (1.0 + 0.35 * (w / h / PAGE_SHAPE).ln().abs())
    };
    let mut taken: HashSet<(i64, i64)> = HashSet::new();
    let mut at = vec![(0, 0); shapes.len()];
    let (mut page_w, mut page_h) = (0i64, 0i64);
    for &i in order {
        let shape = &shapes[i];
        let mut best: Option<(f64, i64, i64)> = None;
        // Past the page by both parts' margins, nothing is in the way.
        let past = 2 * ((CHAIN_MARGIN / CELL).ceil() as i64 + 1);
        for y in 0..=page_h + past {
            for x in 0..=page_w + past {
                if x > 0 && (x + shape.w) as f64 > width {
                    break;
                }
                let page = page_cost(page_w.max(x + shape.w), page_h.max(y + shape.h));
                let cost = page + 0.02 * (x + y) as f64;
                if best.is_some_and(|(least, _, _)| cost >= least) {
                    continue;
                }
                if shape
                    .cells
                    .iter()
                    .all(|&(cx, cy)| !taken.contains(&(cx + x, cy + y)))
                {
                    best = Some((cost, x, y));
                }
            }
        }
        let (_, x, y) = best.expect("below the page is always free");
        taken.extend(shape.cells.iter().map(|&(cx, cy)| (cx + x, cy + y)));
        page_w = page_w.max(x + shape.w);
        page_h = page_h.max(y + shape.h);
        at[i] = (x, y);
    }
    if order.is_empty() {
        return (0.0, at);
    }
    (page_cost(page_w, page_h), at)
}

fn translate(e: &mut ViewElement, dx: f64, dy: f64) {
    match e {
        ViewElement::Aux(v) => (v.x, v.y) = (v.x + dx, v.y + dy),
        ViewElement::Stock(v) => (v.x, v.y) = (v.x + dx, v.y + dy),
        ViewElement::Module(v) => (v.x, v.y) = (v.x + dx, v.y + dy),
        ViewElement::Alias(v) => (v.x, v.y) = (v.x + dx, v.y + dy),
        ViewElement::Cloud(v) => (v.x, v.y) = (v.x + dx, v.y + dy),
        ViewElement::Flow(v) => {
            (v.x, v.y) = (v.x + dx, v.y + dy);
            for p in &mut v.points {
                (p.x, p.y) = (p.x + dx, p.y + dy);
            }
        }
        ViewElement::Link(_) | ViewElement::Group(_) => {}
    }
}

#[cfg(test)]
#[path = "compose_tests.rs"]
mod tests;
