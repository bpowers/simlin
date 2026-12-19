// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Incremental layout: bring an existing diagram in line with a patched model
//! while leaving every element the patch did not touch exactly where it is --
//! draw what is new and place it (`insert`), re-attach the flows whose stocks
//! changed, and diff the connectors and clouds.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use simlin_base::common::canonicalize;
use simlin_base::datamodel::view_element::{self, FlowPoint, LabelSide, LinkShape};
use simlin_base::datamodel::{self, ViewElement};
use simlin_edit::editing::{Point, Sheets, put_on_sheets};

use super::elements::{
    arrayed_idents, create_element, finish_flow_geometry, linked_dependencies,
    validate_view_completeness,
};
use super::metadata::ComputedMetadata;
use super::scene::{Kind, rect_around};
use super::state::{LayoutState, NewElements};
use super::text::default_wrapping;
use super::{compose, compute_dependency_metadata, generate_best_layout, insert};

/// The seed placements are searched from.
const SEED: u64 = 42;

/// Perform three-way connector diff: compare old links in LayoutState
/// against edges derived from the current dep_graph, then preserve
/// unchanged links, remove stale ones, and create new links with
/// default shapes.
///
/// A preserved link stays where it is in the view's element list and a
/// created one is appended, in `(from_uid, to_uid)` order: the element list is
/// the view's draw order and what a saved file lists, so an edit that leaves a
/// link alone must not move it, and two syncs of one edit must produce one
/// list.
///
/// A dependency with no link gets one only when both its ends are drawn and
/// `draws(from, to)` accepts its idents: incremental layout draws a connector
/// only where the edit is about it, so a connector an author left out of the
/// view stays out. A link drawing no dependency the model has survives when
/// `keeps(reader)` accepts the ident of the variable it points into (through
/// an alias; empty when it points at no variable): an imported view's
/// connector the extraction does not explain is an author's choice that only
/// an edit to its reader may undo.
pub(crate) fn diff_connectors(
    state: &mut LayoutState,
    metadata: &ComputedMetadata,
    draws: impl Fn(&str, &str) -> bool,
    keeps: impl Fn(&str) -> bool,
) {
    // Ordered by uid pair: each created link allocates the next uid and is
    // appended, so the edges must come out in one order however the maps hash
    // (the incremental analogue of #633).
    let new_edges: BTreeMap<(i32, i32), (String, String)> = linked_dependencies(metadata)
        .filter_map(|(source, reader)| {
            let from = state.uid_manager.get_uid(source)?;
            let to = state.uid_manager.get_uid(reader)?;
            Some(((from, to), (source.to_string(), reader.to_string())))
        })
        .collect();

    // Build alias UID -> primary variable UID mapping so that old links
    // targeting aliases are recognized as semantically equivalent to the
    // primary variable link. Without this, imported views with causal links
    // terminating on aliases would lose those links after an incremental edit.
    let alias_to_primary: HashMap<i32, i32> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Alias(a) => Some((a.uid, a.alias_of_uid)),
            _ => None,
        })
        .collect();

    let ident_of: HashMap<i32, String> = state
        .elements
        .iter()
        .filter(|e| {
            matches!(
                e,
                ViewElement::Stock(_)
                    | ViewElement::Flow(_)
                    | ViewElement::Aux(_)
                    | ViewElement::Module(_)
            )
        })
        .filter_map(|e| Some((e.get_uid(), canonicalize(e.get_name()?).into_owned())))
        .collect();

    // A link survives when the dependency it draws, read through aliases, is
    // still one the model has. Every such link survives: an imported view can
    // draw one dependency several times, through different aliases of the same
    // variable. A link drawing no dependency survives where `keeps` says so.
    let mut drawn: HashSet<(i32, i32)> = HashSet::new();
    state.elements.retain(|elem| {
        let ViewElement::Link(l) = elem else {
            return true;
        };
        let edge = (
            alias_to_primary
                .get(&l.from_uid)
                .copied()
                .unwrap_or(l.from_uid),
            alias_to_primary.get(&l.to_uid).copied().unwrap_or(l.to_uid),
        );
        if new_edges.contains_key(&edge) {
            drawn.insert(edge);
            return true;
        }
        keeps(ident_of.get(&edge.1).map(String::as_str).unwrap_or(""))
    });

    for (&(from_uid, to_uid), (from_ident, to_ident)) in &new_edges {
        // A link is drawn between two drawn variables: a variable with a uid
        // may still be one the view leaves out (a project MCP opened gives
        // every variable a uid), and a link into it would reference no element.
        if drawn.contains(&(from_uid, to_uid))
            || !ident_of.contains_key(&from_uid)
            || !ident_of.contains_key(&to_uid)
            || !draws(from_ident, to_ident)
        {
            continue;
        }
        let uid = state.uid_manager.alloc("");
        state.elements.push(ViewElement::Link(view_element::Link {
            uid,
            from_uid,
            to_uid,
            shape: LinkShape::Straight,
            polarity: None,
        }));
    }
}

/// Remove every ghost whose links this edit has taken away: it stood where it
/// did for its readers. One that had none to begin with is an author's, and
/// stays.
fn drop_unused_ghosts(state: &mut LayoutState, old_view: &datamodel::StockFlow) {
    fn linked<'a>(elements: impl IntoIterator<Item = &'a ViewElement>) -> HashSet<i32> {
        elements
            .into_iter()
            .filter_map(|e| match e {
                ViewElement::Link(l) => Some([l.from_uid, l.to_uid]),
                _ => None,
            })
            .flatten()
            .collect()
    }
    let before = linked(&old_view.elements);
    let now = linked(&state.elements);
    state.elements.retain(|e| match e {
        ViewElement::Alias(a) => now.contains(&a.uid) || !before.contains(&a.uid),
        _ => true,
    });
}

/// Diff clouds for all flows: preserve existing clouds that are still
/// needed, remove clouds whose flow endpoint is now connected to a
/// stock, and create new clouds for newly-unconnected flow endpoints.
pub(crate) fn diff_clouds(state: &mut LayoutState, metadata: &ComputedMetadata) {
    // Index existing clouds by (flow_uid, is_source).
    // A source cloud is at the first flow point, a sink at the last.
    // We distinguish them by checking their position against the flow
    // element's points when possible, but we can also use a simpler
    // heuristic: group all clouds by flow_uid.
    let mut old_clouds_by_flow: HashMap<i32, Vec<ViewElement>> = HashMap::new();
    for elem in &state.elements {
        if let ViewElement::Cloud(c) = elem {
            old_clouds_by_flow
                .entry(c.flow_uid)
                .or_default()
                .push(elem.clone());
        }
    }

    // Determine which clouds should exist for each flow
    let mut needed_flow_uids: HashSet<i32> = HashSet::new();
    // Track which flows need source/sink clouds, and which may keep one they
    // have: where the stock is one the view leaves out, the end is the author's.
    let mut need_source: HashSet<i32> = HashSet::new();
    let mut need_sink: HashSet<i32> = HashSet::new();
    let mut keep_source: HashSet<i32> = HashSet::new();
    let mut keep_sink: HashSet<i32> = HashSet::new();
    let undrawn = |stock: &str| {
        !state
            .uid_manager
            .get_uid(stock)
            .is_some_and(|uid| state.draws_stock(uid))
    };

    for (flow_ident, (from_stock, to_stock)) in &metadata.flow_to_stocks {
        let flow_uid = match state.uid_manager.get_uid(flow_ident) {
            Some(uid) => uid,
            None => continue,
        };
        needed_flow_uids.insert(flow_uid);
        for (stock, need, keep) in [
            (from_stock, &mut need_source, &mut keep_source),
            (to_stock, &mut need_sink, &mut keep_sink),
        ] {
            match stock {
                None => {
                    need.insert(flow_uid);
                }
                Some(stock) if undrawn(stock) => {
                    keep.insert(flow_uid);
                }
                Some(_) => {}
            }
        }
    }

    // Snapshot flow endpoint positions before mutating state.elements
    let flow_endpoints: HashMap<i32, (Point, Point)> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Flow(f) if !f.points.is_empty() => {
                let first = point_of(&f.points[0]);
                let last_idx = f.points.len() - 1;
                let last = point_of(&f.points[last_idx]);
                Some((f.uid, (first, last)))
            }
            _ => None,
        })
        .collect();

    // For each flow, determine what to keep vs create. A preserved cloud keeps
    // its place in the element list and a created one is appended, flows in
    // uid order: the element list is the view's draw order and what a saved
    // file lists, so a cloud the edit leaves alone must not move in it, and two
    // syncs of one edit must produce one list.
    let all_flow_uids: BTreeSet<i32> = needed_flow_uids
        .iter()
        .chain(old_clouds_by_flow.keys())
        .copied()
        .collect();
    let mut kept: HashSet<i32> = HashSet::new();
    let mut created: Vec<ViewElement> = Vec::new();

    for flow_uid in all_flow_uids {
        let old_clouds = old_clouds_by_flow
            .get(&flow_uid)
            .cloned()
            .unwrap_or_default();
        let needs_source = need_source.contains(&flow_uid);
        let needs_sink = need_sink.contains(&flow_uid);
        let wants_source = needs_source || keep_source.contains(&flow_uid);
        let wants_sink = needs_sink || keep_sink.contains(&flow_uid);

        let needed_count = wants_source as usize + wants_sink as usize;

        if needed_count == 0 {
            continue;
        }

        // Preserve existing clouds by matching to needed roles (source/sink)
        // based on proximity to flow endpoints, rather than iteration order.
        let endpoints = flow_endpoints.get(&flow_uid);
        let mut preserved_source = false;
        let mut preserved_sink = false;
        let mut used_uids: HashSet<i32> = HashSet::new();

        let find_nearest =
            |clouds: &[ViewElement], target: &Point, exclude: &HashSet<i32>| -> Option<i32> {
                clouds
                    .iter()
                    .filter_map(|c| match c {
                        ViewElement::Cloud(cloud) if !exclude.contains(&cloud.uid) => {
                            let d = (cloud.x - target.x).powi(2) + (cloud.y - target.y).powi(2);
                            Some((cloud.uid, d))
                        }
                        _ => None,
                    })
                    .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(uid, _)| uid)
            };

        if let Some((src_pos, snk_pos)) = endpoints {
            if wants_source && let Some(uid) = find_nearest(&old_clouds, src_pos, &used_uids) {
                used_uids.insert(uid);
                preserved_source = true;
            }
            if wants_sink && let Some(uid) = find_nearest(&old_clouds, snk_pos, &used_uids) {
                used_uids.insert(uid);
                preserved_sink = true;
            }
        } else {
            // No endpoint info: preserve in order as a fallback
            for cloud in &old_clouds {
                if let ViewElement::Cloud(c) = cloud {
                    if wants_source && !preserved_source {
                        used_uids.insert(c.uid);
                        preserved_source = true;
                    } else if wants_sink && !preserved_sink {
                        used_uids.insert(c.uid);
                        preserved_sink = true;
                    }
                }
            }
        }

        kept.extend(used_uids);

        // Create new clouds for roles that couldn't be filled from old clouds,
        // at the drawn pipe's ends. A flow with no drawn pipe -- one the view
        // leaves out, which may still have a uid -- has nowhere to put a cloud,
        // and a cloud of it would belong to no element.
        let Some(&(src_pos, snk_pos)) = endpoints else {
            continue;
        };
        for (needed, preserved, at) in [
            (needs_source, preserved_source, src_pos),
            (needs_sink, preserved_sink, snk_pos),
        ] {
            if !needed || preserved {
                continue;
            }
            let cloud_uid = state.uid_manager.alloc("");
            created.push(ViewElement::Cloud(view_element::Cloud {
                uid: cloud_uid,
                flow_uid,
                x: at.x,
                y: at.y,
                compat: None,
            }));
        }
    }

    state
        .elements
        .retain(|elem| !matches!(elem, ViewElement::Cloud(c) if !kept.contains(&c.uid)));
    state.elements.extend(created);

    // Repair pass: for XMILE-imported views a cloud element may exist but the
    // corresponding flow point's attached_to_uid may be None.  Wire up any
    // unattached flow endpoints to their matching cloud.
    //
    // Build a map from flow_uid to the clouds that now exist for it.
    let mut clouds_by_flow: HashMap<i32, Vec<(i32, f64, f64)>> = HashMap::new();
    for elem in &state.elements {
        if let ViewElement::Cloud(c) = elem {
            clouds_by_flow
                .entry(c.flow_uid)
                .or_default()
                .push((c.uid, c.x, c.y));
        }
    }

    for elem in &mut state.elements {
        let flow = match elem {
            ViewElement::Flow(f) => f,
            _ => continue,
        };
        let Some(clouds) = clouds_by_flow.get(&flow.uid) else {
            continue;
        };
        if flow.points.len() < 2 {
            continue;
        }

        // For each flow endpoint (source=0, sink=last) that is unattached,
        // assign the nearest cloud.  We use a simple squared-distance heuristic
        // which is correct for both single-cloud and two-cloud cases.
        let last = flow.points.len() - 1;
        for pt_idx in [0, last] {
            if flow.points[pt_idx].attached_to_uid.is_some() {
                continue;
            }
            let px = flow.points[pt_idx].x;
            let py = flow.points[pt_idx].y;
            let nearest = clouds.iter().min_by(|(_, ax, ay), (_, bx, by)| {
                let da = (ax - px).powi(2) + (ay - py).powi(2);
                let db = (bx - px).powi(2) + (by - py).powi(2);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
            if let Some(&(cloud_uid, _, _)) = nearest {
                flow.points[pt_idx].attached_to_uid = Some(cloud_uid);
            }
        }
    }
}

/// Assemble a [`datamodel::StockFlow`] from finalized layout state, copying
/// metadata (name, view box, zoom, font, sketch_compat) from `template`.
///
/// The view box is copied verbatim, never recomputed from the elements: the
/// editor stores its viewport there (the pan offset and the canvas size it
/// was last shown at, `Canvas.tsx` `getCanvasOffset`), and an incremental
/// pass runs after every kernel/MCP edit of a diagram someone is looking
/// at -- re-boxing it to the content bounds snaps their pan back and, when
/// the size no longer matches the canvas, triggers the editor's
/// proportional refit, so the diagram jumps on every "Updated from Python".
/// Content that ends up outside the viewport is the editor's business (it
/// re-centres an offscreen diagram on mount). Only a from-scratch layout
/// synthesises a box.
pub(crate) fn build_stock_flow_from_state(
    state: LayoutState,
    template: &datamodel::StockFlow,
) -> datamodel::StockFlow {
    // Every element is laid out afresh; each one the layout left as it was
    // shares the template's allocation again, so an undo copy of the view
    // costs what the layout changed.
    let mut elements: datamodel::SharedVec<datamodel::ViewElement> = state.elements.into();
    elements.share_identical(&template.elements, datamodel::ViewElement::get_uid);
    datamodel::StockFlow {
        name: template.name.clone(),
        elements,
        view_box: template.view_box.clone(),
        zoom: if template.zoom > 0.0 {
            template.zoom
        } else {
            1.0
        },
        use_lettered_polarity: template.use_lettered_polarity,
        font: template.font.clone(),
        sketch_compat: template.sketch_compat.clone(),
    }
}

/// `idents` less the ones in `placed`.
fn without(idents: Vec<String>, placed: &HashSet<String>) -> Vec<String> {
    idents.into_iter().filter(|i| !placed.contains(i)).collect()
}

/// Move a drawn element by `(dx, dy)`, a flow's pipe with it.
fn translate_view_element(elem: &mut ViewElement, dx: f64, dy: f64) {
    match elem {
        ViewElement::Stock(s) => {
            s.x += dx;
            s.y += dy;
        }
        ViewElement::Flow(f) => {
            f.x += dx;
            f.y += dy;
            for pt in &mut f.points {
                pt.x += dx;
                pt.y += dy;
            }
        }
        ViewElement::Aux(a) => {
            a.x += dx;
            a.y += dy;
        }
        ViewElement::Module(m) => {
            m.x += dx;
            m.y += dy;
        }
        ViewElement::Cloud(c) => {
            c.x += dx;
            c.y += dy;
        }
        ViewElement::Alias(a) => {
            a.x += dx;
            a.y += dy;
        }
        ViewElement::Link(_) | ViewElement::Group(_) => {}
    }
}

/// How far past a stock's face a cloud end is placed beyond the cloud's own
/// radius, so the cloud reads as off the stock rather than on it.
const DETACHED_CLOUD_GAP: f64 = 2.0;

fn point_of(p: &FlowPoint) -> Point {
    Point::new(p.x, p.y)
}

/// Where a flow end that becomes a cloud goes: `p` itself when no stock body
/// holds it (a deleted stock's face, open space), else along its pipe toward
/// `adjacent`, past the stock's face by the cloud's radius and a gap, so the
/// pipe keeps its line and the cloud sits off the stock it left.
fn clear_of_stocks(p: Point, adjacent: Point, stocks: &[Point]) -> Point {
    use simlin_diagram::constants::{CLOUD_RADIUS, STOCK_HEIGHT, STOCK_WIDTH};
    const EPS: f64 = 1e-6;
    let (half_w, half_h) = (STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0);
    let Some(center) = stocks
        .iter()
        .find(|c| (p.x - c.x).abs() <= half_w + EPS && (p.y - c.y).abs() <= half_h + EPS)
    else {
        return p;
    };
    let (dx, dy) = (adjacent.x - p.x, adjacent.y - p.y);
    let len = dx.hypot(dy);
    if len <= EPS {
        return p;
    }
    let (ux, uy) = (dx / len, dy / len);
    // The distance along the pipe at which the end leaves the stock's body.
    let exit = |v: f64, c: f64, half: f64, u: f64| {
        if u > EPS {
            (c + half - v) / u
        } else if u < -EPS {
            (c - half - v) / u
        } else {
            f64::INFINITY
        }
    };
    let leave = exit(p.x, center.x, half_w, ux)
        .min(exit(p.y, center.y, half_h, uy))
        .max(0.0);
    let step = leave + CLOUD_RADIUS + DETACHED_CLOUD_GAP;
    Point::new(p.x + ux * step, p.y + uy * step)
}

/// How far past a flow end, along its end segment, a cloud may be set when no
/// position along the pipe clears: the space a deleted stock took, or open
/// space off a stock the flow left.
const MAX_CLOUD_EXTENSION: f64 = 4.0 * simlin_diagram::constants::CLOUD_RADIUS;

/// Where a flow end that becomes a cloud goes when its cloud would cover
/// another shape, and how many of the pipe's points it passes: the nearest
/// position, a pixel at a time, whose cloud covers none of `shapes`, either
/// along the pipe from the end toward the valve (stopping a cloud's and a
/// valve's radius short of it, the pipe dropping the points the end passes)
/// or past the end along its segment (extending the pipe, at most
/// `MAX_CLOUD_EXTENSION`), the position along the pipe on a tie; the end
/// itself when it is clear or nothing is. `path` runs from the end inward.
/// Flows that met a deleted stock keep their ends on its faces, where clouds
/// on perpendicular faces cover each other; an imported view can draw two
/// flows leaving one face point along one line, so the end segment alone may
/// not separate them; and one can draw a parameter on the short pipe between
/// a stock and a valve, where only the space the stock took is clear.
fn clear_along_pipe(
    path: &[Point],
    valve: Point,
    shapes: &[simlin_diagram::common::Rect],
) -> (Point, usize) {
    use simlin_diagram::constants::{AUX_RADIUS, CLOUD_RADIUS};
    use simlin_edit::editing::{arc_position, point_at_arc};
    /// The step, in px, at which candidate positions are tried.
    const STEP: f64 = 1.0;
    const EPS: f64 = 1e-9;
    let covers = |q: Point| {
        shapes.iter().any(|r| {
            let w = r.right.min(q.x + CLOUD_RADIUS) - r.left.max(q.x - CLOUD_RADIUS);
            let h = r.bottom.min(q.y + CLOUD_RADIUS) - r.top.max(q.y - CLOUD_RADIUS);
            w > 0.0 && h > 0.0
        })
    };
    let Some(&end) = path.first() else {
        return (Point::new(f64::NAN, f64::NAN), 0);
    };
    if path.len() < 2 || !covers(end) {
        return (end, 0);
    }
    let arcs: Vec<f64> = std::iter::once(0.0)
        .chain(path.windows(2).scan(0.0, |total, w| {
            *total += (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
            Some(*total)
        }))
        .collect();
    let inward_limit = arc_position(path, valve) - CLOUD_RADIUS - AUX_RADIUS;
    let (dx, dy) = (end.x - path[1].x, end.y - path[1].y);
    let segment = dx.hypot(dy);
    let outward = (segment > EPS).then(|| (dx / segment, dy / segment));
    let reach = inward_limit.max(MAX_CLOUD_EXTENSION);
    let steps = (reach / STEP).floor() as usize;
    for k in 1..=steps {
        let d = k as f64 * STEP;
        if d <= inward_limit {
            let q = point_at_arc(path, d);
            if !covers(q) {
                let passed = arcs[1..path.len() - 1]
                    .iter()
                    .filter(|&&a| a <= d + EPS)
                    .count();
                return (q, passed);
            }
        }
        if let Some((ux, uy)) = outward
            && d <= MAX_CLOUD_EXTENSION
        {
            let q = Point::new(end.x + ux * d, end.y + uy * d);
            if !covers(q) {
                return (q, 0);
            }
        }
    }
    (end, 0)
}

/// What one end of a re-attached flow becomes.
enum RetargetedEnd {
    /// Still attached where the model says.
    Kept,
    /// Attaches to a different stock, drawn at a center.
    Stock(i32, Point),
    /// Becomes a cloud at a point, past this many of the pipe's points, which
    /// the pipe drops.
    Cloud(Point, usize),
}

/// Re-attach a drawn flow whose stocks changed by moving only the ends that
/// changed, through the editing core that routes a touch edit's pipes: an end
/// that becomes a cloud stays where it was (moved off a stock it no longer
/// attaches to, and along its pipe off any shape its cloud would cover) and the
/// pipe is healed; an end that attaches to another stock
/// is routed to it with the rest of the pipe kept where it stays valid; when
/// both do, the pipe is routed afresh, around every stock. The flow keeps its
/// uid, name and valve (unless a new cloud would cover the valve, which then
/// takes the pipe's middle); its label side is reset to the default for its
/// orientation, for `place_created` to choose again. `expected` names the stock
/// uid each end must attach to (`None`: a cloud of its own).
///
/// Returns false, touching nothing, when an end must attach to a stock with no
/// drawn position yet (one this pass creates): that flow is rebuilt as a new
/// flow instead.
fn retarget_flow(
    state: &mut LayoutState,
    flow_uid: i32,
    expected: [Option<i32>; 2],
    stock_centers: &BTreeMap<i32, Point>,
) -> bool {
    use simlin_diagram::constants::{AUX_RADIUS, CLOUD_RADIUS};
    use simlin_edit::editing::{
        CloudRef, FlowEnd, FlowGeometry, flow_terminals, free_terminal, heal, place_valve, route,
        route_end, target_stock_terminal,
    };
    let Some(index) = state
        .elements
        .iter()
        .position(|e| matches!(e, ViewElement::Flow(f) if f.uid == flow_uid))
    else {
        return false;
    };
    let ViewElement::Flow(flow) = state.elements[index].clone() else {
        return false;
    };
    let n = flow.points.len();
    if n < 2 {
        return false;
    }
    let stocks: Vec<Point> = stock_centers.values().copied().collect();
    // Every shape but this flow's own valve and clouds, which a cloud end this
    // pass creates must not cover: another flow's cloud (one an earlier
    // re-attachment made included), a valve, a parameter.
    let shapes: Vec<simlin_diagram::common::Rect> = state
        .elements
        .iter()
        .filter(|e| match e {
            ViewElement::Flow(f) => f.uid != flow_uid,
            ViewElement::Cloud(c) => c.flow_uid != flow_uid,
            _ => true,
        })
        .filter_map(drawn_shape)
        .collect();

    let (ends, current) = {
        let by_uid: HashMap<i32, &ViewElement> =
            state.elements.iter().map(|e| (e.get_uid(), e)).collect();
        let mut ends: Vec<RetargetedEnd> = Vec::with_capacity(2);
        for (i, point) in [0, n - 1].into_iter().enumerate() {
            let attached = flow.points[point].attached_to_uid;
            let own_cloud = attached.is_some_and(
                |u| matches!(by_uid.get(&u), Some(ViewElement::Cloud(c)) if c.flow_uid == flow_uid),
            );
            ends.push(match expected[i] {
                Some(stock) if attached == Some(stock) => RetargetedEnd::Kept,
                Some(stock) => match stock_centers.get(&stock) {
                    Some(&center) => RetargetedEnd::Stock(stock, center),
                    None => return false,
                },
                None if own_cloud => RetargetedEnd::Kept,
                None => {
                    // The pipe from this end inward, its end moved off any
                    // stock body first.
                    let mut path: Vec<Point> = flow.points.iter().map(point_of).collect();
                    if i == 1 {
                        path.reverse();
                    }
                    path[0] = clear_of_stocks(path[0], path[1], &stocks);
                    let (at, passed) = clear_along_pipe(&path, Point::new(flow.x, flow.y), &shapes);
                    RetargetedEnd::Cloud(at, passed)
                }
            });
        }
        (ends, flow_terminals(&flow, |uid| by_uid.get(&uid).copied()))
    };

    let mut terminals = current;
    let mut base = flow.clone();
    let mut created_clouds: Vec<i32> = Vec::new();
    for (i, end) in ends.iter().enumerate() {
        let terminal = match *end {
            RetargetedEnd::Kept => continue,
            RetargetedEnd::Stock(uid, center) => target_stock_terminal(uid, center),
            RetargetedEnd::Cloud(at, passed) => {
                let uid = state.uid_manager.alloc("");
                created_clouds.push(uid);
                // Both ends stop short of the valve, so the points one end
                // passes are never the other's.
                if i == 0 {
                    base.points.drain(..passed);
                } else {
                    let len = base.points.len();
                    base.points.truncate(len - passed);
                }
                let point = if i == 0 { 0 } else { base.points.len() - 1 };
                base.points[point].x = at.x;
                base.points[point].y = at.y;
                base.points[point].attached_to_uid = Some(uid);
                free_terminal(at, Some(CloudRef { uid, at }))
            }
        };
        if i == 0 {
            terminals.source = terminal;
        } else {
            terminals.sink = terminal;
        }
    }
    let terminal_stocks: HashSet<i32> = [&terminals.source, &terminals.sink]
        .into_iter()
        .filter_map(|t| t.stock_center().and(t.uid()))
        .collect();
    let occupied: Vec<Point> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Flow(f) if f.uid != flow_uid => Some(f),
            _ => None,
        })
        .flat_map(|f| [f.points.first(), f.points.last()])
        .flatten()
        .filter(|p| {
            p.attached_to_uid
                .is_some_and(|u| terminal_stocks.contains(&u))
        })
        .map(point_of)
        .collect();
    let to_stock = |end: &RetargetedEnd| matches!(end, RetargetedEnd::Stock(..));
    let FlowGeometry {
        flow: mut next,
        clouds: moved_clouds,
    } = match (to_stock(&ends[0]), to_stock(&ends[1])) {
        (false, false) => heal(&base, &terminals, stocks.as_slice()),
        (true, false) => route_end(
            &base,
            FlowEnd::Source,
            terminals.source,
            terminals.sink,
            &occupied,
            stocks.as_slice(),
        ),
        (false, true) => route_end(
            &base,
            FlowEnd::Sink,
            terminals.sink,
            terminals.source,
            &occupied,
            stocks.as_slice(),
        ),
        (true, true) => route(
            terminals.source,
            terminals.sink,
            &base,
            FlowEnd::Source,
            &occupied,
            stocks.as_slice(),
        ),
    };
    let Some(last) = next.points.len().checked_sub(1).filter(|&l| l > 0) else {
        return false;
    };
    let end_at = |uid: i32| {
        [&next.points[0], &next.points[last]]
            .into_iter()
            .find(|p| p.attached_to_uid == Some(uid))
            .map(point_of)
    };
    let valve = Point::new(next.x, next.y);
    let covered = created_clouds.iter().any(|&uid| {
        end_at(uid)
            .is_some_and(|at| (at.x - valve.x).hypot(at.y - valve.y) < CLOUD_RADIUS + AUX_RADIUS)
    });
    if covered {
        let path: Vec<Point> = next.points.iter().map(point_of).collect();
        let middle = place_valve(&path, FlowEnd::Source, None);
        (next.x, next.y) = (middle.x, middle.y);
    }
    let created: Vec<(i32, Point)> = created_clouds
        .iter()
        .filter_map(|&uid| end_at(uid).map(|at| (uid, at)))
        .collect();
    let (dx, dy) = (
        next.points[last].x - next.points[0].x,
        next.points[last].y - next.points[0].y,
    );
    next.label_side = if dx.abs() >= dy.abs() {
        LabelSide::Top
    } else {
        LabelSide::Left
    };

    let ends_now: HashSet<i32> = [
        next.points[0].attached_to_uid,
        next.points[last].attached_to_uid,
    ]
    .into_iter()
    .flatten()
    .collect();
    let removed: HashSet<i32> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Cloud(c) if c.flow_uid == flow_uid && !ends_now.contains(&c.uid) => {
                Some(c.uid)
            }
            _ => None,
        })
        .collect();
    state
        .elements
        .retain(|e| !matches!(e, ViewElement::Cloud(c) if removed.contains(&c.uid)));
    for mv in &moved_clouds {
        for e in &mut state.elements {
            if let ViewElement::Cloud(c) = e
                && c.uid == mv.uid
            {
                (c.x, c.y) = (mv.at.x, mv.at.y);
            }
        }
    }
    for (uid, at) in &created {
        state.elements.push(ViewElement::Cloud(view_element::Cloud {
            uid: *uid,
            flow_uid,
            x: at.x,
            y: at.y,
            compat: None,
        }));
    }
    if let Some(slot) = state
        .elements
        .iter_mut()
        .find(|e| matches!(e, ViewElement::Flow(f) if f.uid == flow_uid))
    {
        *slot = ViewElement::Flow(next);
    }
    true
}

/// Slide the valve of every flow in `retargeted` (the flows this pass
/// re-attached) along its pipe to the position nearest where it sits whose
/// valve covers no other shape, when where it sits covers one: a person may
/// have parked a parameter, or drawn another valve or cloud, exactly where the
/// new pipe puts the valve. The valve keeps
/// `VALVE_CLAMP_MARGIN` from the pipe's ends; a pipe with no clear position
/// keeps its valve.
fn keep_retargeted_valves_clear(elements: &mut [ViewElement], retargeted: &HashSet<i32>) {
    use simlin_diagram::common::Rect;
    use simlin_diagram::constants::AUX_RADIUS;
    use simlin_edit::editing::{VALVE_CLAMP_MARGIN, arc_position, path_length, point_at_arc};
    /// The step, in px of arc length, at which candidate valve positions are
    /// tried.
    const STEP: f64 = 1.0;
    let shapes: Vec<(i32, Rect)> = elements
        .iter()
        .filter_map(|e| drawn_shape(e).map(|r| (e.get_uid(), r)))
        .collect();
    for elem in elements.iter_mut() {
        let ViewElement::Flow(f) = elem else { continue };
        if !retargeted.contains(&f.uid) || f.points.len() < 2 {
            continue;
        }
        let clear = |p: simlin_edit::editing::Point| {
            shapes
                .iter()
                .filter(|(uid, _)| *uid != f.uid)
                .all(|(_, r)| {
                    let w = r.right.min(p.x + AUX_RADIUS) - r.left.max(p.x - AUX_RADIUS);
                    let h = r.bottom.min(p.y + AUX_RADIUS) - r.top.max(p.y - AUX_RADIUS);
                    w <= 0.0 || h <= 0.0
                })
        };
        let valve = simlin_edit::editing::Point::new(f.x, f.y);
        if clear(valve) {
            continue;
        }
        let length = path_length(&f.points);
        if length < 2.0 * VALVE_CLAMP_MARGIN {
            continue;
        }
        let at = arc_position(&f.points, valve);
        let steps = ((length - 2.0 * VALVE_CLAMP_MARGIN) / STEP).floor() as usize;
        let best = (0..=steps)
            .map(|i| VALVE_CLAMP_MARGIN + i as f64 * STEP)
            .filter(|&s| clear(point_at_arc(&f.points, s)))
            .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        if let Some(s) = best {
            let p = point_at_arc(&f.points, s);
            (f.x, f.y) = (p.x, p.y);
        }
    }
}

/// Move each created or rebuilt parameter, module or stock whose shape still
/// covers another shape to the nearest clear spot: rings a parameter's radius
/// apart around where it sits, the first clear position by ring and then by
/// angle. A created element in a crowded region may cost least where it covers
/// something, and a variable redrawn in place as a stock takes a larger body at
/// its old center; nothing drawn before the sync may move, so the created or
/// rebuilt element takes the clearance. `moves` accepts the uids this pass created or rebuilt; a stock a
/// flow attaches to stays, since moving it would tear the pipe.
fn keep_created_nodes_clear(elements: &mut [ViewElement], moves: impl Fn(i32) -> bool) {
    use simlin_diagram::common::Rect;
    use simlin_diagram::constants::AUX_RADIUS;
    const MAX_RINGS: usize = 24;
    let overlaps = |a: &Rect, b: &Rect| {
        a.right.min(b.right) - a.left.max(b.left) > 0.0
            && a.bottom.min(b.bottom) - a.top.max(b.top) > 0.0
    };
    for i in 0..elements.len() {
        if !matches!(
            elements[i],
            ViewElement::Aux(_)
                | ViewElement::Module(_)
                | ViewElement::Alias(_)
                | ViewElement::Stock(_)
        ) || !moves(elements[i].get_uid())
        {
            continue;
        }
        let uid = elements[i].get_uid();
        let attached = elements.iter().any(|e| {
            matches!(e, ViewElement::Flow(f)
                if f.points.iter().any(|p| p.attached_to_uid == Some(uid)))
        });
        if attached {
            continue;
        }
        let Some(shape) = drawn_shape(&elements[i]) else {
            continue;
        };
        let others: Vec<Rect> = elements
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .filter_map(|(_, e)| drawn_shape(e))
            .collect();
        let clear = |dx: f64, dy: f64| {
            let moved = Rect {
                left: shape.left + dx,
                right: shape.right + dx,
                top: shape.top + dy,
                bottom: shape.bottom + dy,
            };
            !others.iter().any(|r| overlaps(&moved, r))
        };
        if clear(0.0, 0.0) {
            continue;
        }
        let found = (1..=MAX_RINGS).find_map(|k| {
            let radius = k as f64 * AUX_RADIUS;
            let n = 8 * k;
            (0..n)
                .map(|m| {
                    let angle = std::f64::consts::TAU * m as f64 / n as f64;
                    (radius * angle.cos(), radius * angle.sin())
                })
                .find(|&(dx, dy)| clear(dx, dy))
        });
        if let Some((dx, dy)) = found {
            translate_view_element(&mut elements[i], dx, dy);
        }
    }
}

/// Keep the bow of every curved link the view already drew whose endpoint this
/// pass moved (a re-attached or rebuilt flow's valve, a variable redrawn in
/// place that moved off a shape): its takeoff angle turns with the chord
/// between its ends, so it curves as it did relative to that line.
fn rebow_moved_links(elements: &mut [ViewElement], old_view: &datamodel::StockFlow) {
    use simlin_diagram::connector::get_visual_center;
    let not_arrayed = |_: &str| false;
    let centers = |els: &mut dyn Iterator<Item = &ViewElement>| -> HashMap<i32, (f64, f64)> {
        els.filter(|e| !matches!(e, ViewElement::Link(_) | ViewElement::Group(_)))
            .map(|e| (e.get_uid(), get_visual_center(e, &not_arrayed)))
            .collect()
    };
    let before = centers(&mut old_view.elements.iter());
    let after = centers(&mut elements.iter());
    let drawn_before: HashSet<i32> = old_view
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .map(ViewElement::get_uid)
        .collect();
    let chord = |a: (f64, f64), b: (f64, f64)| (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
    for elem in elements.iter_mut() {
        let ViewElement::Link(link) = elem else {
            continue;
        };
        let LinkShape::Arc(takeoff) = link.shape else {
            continue;
        };
        if !drawn_before.contains(&link.uid) {
            continue;
        }
        let (Some(&f0), Some(&t0), Some(&f1), Some(&t1)) = (
            before.get(&link.from_uid),
            before.get(&link.to_uid),
            after.get(&link.from_uid),
            after.get(&link.to_uid),
        ) else {
            continue;
        };
        if (f0, t0) == (f1, t1) {
            continue;
        }
        link.shape = LinkShape::Arc(takeoff + chord(f1, t1) - chord(f0, t0));
    }
}

/// The links this pass creates: those with a uid the view before it did not
/// use.
fn created_links(state: &LayoutState, old_view: &datamodel::StockFlow) -> HashSet<i32> {
    let old: HashSet<i32> = old_view.elements.iter().map(ViewElement::get_uid).collect();
    state
        .elements
        .iter()
        .filter(|e| matches!(e, ViewElement::Link(_)))
        .map(ViewElement::get_uid)
        .filter(|uid| !old.contains(uid))
        .collect()
}

/// Draws each of `links` whose ends are on two sheets of a Vensim sketch, where
/// no arrow can run, from a ghost of its source on its reader's sheet: one that
/// is there, or a new one, which joins `created`. Returns the diagram's sheets.
fn ghosts_across_sheets(
    state: &mut LayoutState,
    old_view: &datamodel::StockFlow,
    links: &HashSet<i32>,
    created: &mut HashSet<i32>,
) -> Sheets {
    let mut sheets = Sheets::of(state.elements.iter(), old_view);
    for at in 0..state.elements.len() {
        let ViewElement::Link(link) = &state.elements[at] else {
            continue;
        };
        let (from, to) = (link.from_uid, link.to_uid);
        if !links.contains(&link.uid) || sheets.together(from, to) {
            continue;
        }
        let there = state.elements.iter().find_map(|e| match e {
            ViewElement::Alias(ghost)
                if ghost.alias_of_uid == from && sheets.together(ghost.uid, to) =>
            {
                Some(ghost.uid)
            }
            _ => None,
        });
        let ghost = there.unwrap_or_else(|| {
            let uid = state.uid_manager.alloc("");
            state.elements.push(ViewElement::Alias(view_element::Alias {
                uid,
                alias_of_uid: from,
                x: 0.0,
                y: 0.0,
                label_side: LabelSide::Bottom,
                compat: None,
            }));
            created.insert(uid);
            sheets.put_beside(uid, to);
            uid
        });
        if let ViewElement::Link(link) = &mut state.elements[at] {
            link.from_uid = ghost;
        }
    }
    sheets
}

/// Place the nodes in `created` and bow the `links`, with everything else held
/// as it is, and choose the side of every name `resides` accepts.
fn place_created(
    state: &mut LayoutState,
    model: &datamodel::Model,
    created: &HashSet<i32>,
    links: &HashSet<i32>,
    sheets: &Sheets,
    resides: &impl Fn(i32) -> bool,
) {
    let renamed: HashSet<i32> = state
        .elements
        .iter()
        .filter(|e| e.get_name().is_some())
        .map(ViewElement::get_uid)
        .filter(|uid| resides(*uid) && !created.contains(uid))
        .collect();
    let arrayed = arrayed_idents(model);
    let is_arrayed = |name: &str| arrayed.contains(canonicalize(name).as_ref());
    let names = compose::Names {
        plain: state
            .elements
            .iter()
            .filter(|e| created.contains(&e.get_uid()))
            .filter_map(|e| e.get_name().map(|n| (e.get_uid(), n.to_string())))
            .collect(),
        settled: HashMap::new(),
        is_arrayed: &is_arrayed,
    };
    let LayoutState {
        elements,
        uid_manager,
        ..
    } = state;
    insert::insert(
        elements,
        &insert::New {
            nodes: created,
            links,
            renamed: &renamed,
            sheets,
        },
        &names,
        &mut || uid_manager.alloc(""),
        SEED,
    );
}

/// Apply a model patch incrementally to an existing diagram view,
/// preserving existing element positions and only placing new or
/// modified elements.
///
/// The `project` must already reflect the post-patch model state
/// (i.e., `apply_patch` has been called). The `patch` is taken by
/// reference so callers can inspect the operations.
///
/// Contract for elements the patch did not touch: position AND
/// `label_side` are returned byte-for-byte. A variable the view does not
/// draw stays undrawn unless the patch names it, and no connector or cloud the
/// pass creates references it. A label side is chosen only
/// for elements created in this pass -- new variables, kind-changed
/// rebuilds, and flows rebuilt because their attachment changed. The
/// optimizer never revisits an existing side, even when a connector added
/// by this patch now crosses the label: hand placement wins, and the human
/// (or a full relayout) can move it.
///
/// Flows: a flow is rebuilt only when the patch creates it or changes the
/// flow's own attachment -- moves it to another stock, drops it from a
/// stock's list (that end becomes a cloud), lists it on a stock at its cloud
/// end (that end becomes the stock), deletes an attached stock, or changes
/// an attached stock's kind -- because its stored endpoints then name the
/// wrong element. A flow the patch names keeps its geometry (a rename changes
/// only its name), and every other flow, a sibling of a flow added to or
/// removed from the same stock included, comes back byte for byte -- points,
/// valve, label side and clouds -- even where a fresh layout would draw it
/// differently: re-spacing a face moves pipes a human placed. A created
/// flow is searched for with everything else the pass creates (`insert`) and
/// held to the flow invariants (`finish_flow_geometry`). The one repair made to an untouched
/// flow is wiring an endpoint the view left unattached to the flow's own
/// cloud (`diff_clouds`), which moves nothing. `layout_flow_tests.rs`
/// enumerates the arms.
///
/// A new link may be drawn from a ghost of its source, one already there or one
/// this pass adds beside its reader, where that costs a reader of the diagram
/// less than a line across it; a ghost the edit leaves no link at goes.
///
/// Composition:
/// 1. Read the post-patch model's dependencies and chains
/// 2. Take the old view as it is
/// 3. Process deletions and renames from the patch, remove the elements whose
///    kind changed so they are rebuilt, and re-attach the flows whose stocks
///    changed
/// 4. Find what the view must draw and does not
/// 5. Draw it, and diff the connectors and clouds
/// 6. Place it (`insert`), and hold the created flows to the flow invariants
pub fn incremental_layout(
    old_view: &datamodel::StockFlow,
    project: &datamodel::Project,
    model_name: &str,
    patch: &simlin_base::project_patch::ModelPatch,
    db_state: Option<(
        &simlin_engine::db::SimlinDb,
        simlin_engine::db::SourceProject,
    )>,
) -> Result<datamodel::StockFlow, String> {
    if old_view.elements.is_empty() {
        return generate_best_layout(project, model_name, db_state);
    }

    // View-only patches (UpsertView/DeleteView) don't affect model variables,
    // so the diagram should be returned unchanged. Without this guard,
    // diff_connectors would rewrite connectors even though nothing structurally
    // changed.
    let has_variable_ops = patch.ops.iter().any(|op| {
        !matches!(
            op,
            simlin_base::project_patch::ModelOperation::UpsertView { .. }
                | simlin_base::project_patch::ModelOperation::DeleteView { .. }
        )
    });
    if !has_variable_ops {
        return Ok(old_view.clone());
    }

    let not_found = || format!("model '{}' not found in project", model_name);
    let model = project.get_model(model_name).ok_or_else(not_found)?;
    let metadata =
        compute_dependency_metadata(project, model_name, db_state).ok_or_else(not_found)?;

    let sane;
    let old_view = match sanitized(old_view) {
        Some(view) => {
            sane = view;
            &sane
        }
        None => old_view,
    };

    // Step 2
    let mut state = LayoutState::from_existing_view(old_view, model);

    // Step 3: Process deletions and renames
    for op in &patch.ops {
        match op {
            simlin_base::project_patch::ModelOperation::DeleteVariable { ident } => {
                // Deleted and declared again is restated: what is drawn of it
                // stands, as the pipes at it do.
                let ident = canonicalize(ident);
                let restated = model.get_variable(&ident).is_some()
                    && !patch.ops.iter().any(|op| {
                        matches!(
                            op,
                            simlin_base::project_patch::ModelOperation::RenameVariable { to, .. }
                                if canonicalize(to) == ident
                        )
                    });
                if !restated {
                    state.apply_deletion(&ident);
                }
            }
            simlin_base::project_patch::ModelOperation::RenameVariable { from, to } => {
                let new_display = state
                    .display_names
                    .get(&canonicalize(to).into_owned())
                    .cloned()
                    .unwrap_or_else(|| to.clone());
                state.apply_rename(from, to, &new_display);
            }
            _ => {}
        }
    }

    // What the edit is about, for the connectors it may draw: a dependency the
    // view does not draw gets a link only into a variable the patch names (it
    // upserted, renamed, or re-listed that variable), or where either end is an
    // element drawn for the first time, which carries no author's choice about
    // its connectors. A connector an author left out anywhere else stays out.
    let named_by = |op: &simlin_base::project_patch::ModelOperation| {
        let ident = match op {
            simlin_base::project_patch::ModelOperation::UpsertStock(s) => &s.ident,
            simlin_base::project_patch::ModelOperation::UpsertFlow(f) => &f.ident,
            simlin_base::project_patch::ModelOperation::UpsertAux(a) => &a.ident,
            simlin_base::project_patch::ModelOperation::UpsertModule(m) => &m.ident,
            simlin_base::project_patch::ModelOperation::RenameVariable { to, .. } => to,
            simlin_base::project_patch::ModelOperation::UpdateStockFlows { ident, .. } => ident,
            // A field edit that can change what the variable reads names it,
            // as an upsert does; units and notes change no reads.
            simlin_base::project_patch::ModelOperation::SetEquation { ident, .. }
            | simlin_base::project_patch::ModelOperation::SetElementEquation { ident, .. }
            | simlin_base::project_patch::ModelOperation::SetLookup { ident, .. }
            | simlin_base::project_patch::ModelOperation::SetDimensions { ident, .. } => ident,
            simlin_base::project_patch::ModelOperation::SetUnits { .. }
            | simlin_base::project_patch::ModelOperation::SetNotes { .. }
            | simlin_base::project_patch::ModelOperation::DeleteVariable { .. }
            | simlin_base::project_patch::ModelOperation::UpsertView { .. }
            | simlin_base::project_patch::ModelOperation::DeleteView { .. }
            | simlin_base::project_patch::ModelOperation::SetLoopName { .. }
            | simlin_base::project_patch::ModelOperation::EditView { .. } => return None,
        };
        Some(canonicalize(ident).into_owned())
    };
    let named: HashSet<String> = patch.ops.iter().filter_map(named_by).collect();
    let drawn_before: HashSet<String> = state
        .elements
        .iter()
        .filter(|e| {
            matches!(
                e,
                ViewElement::Stock(_)
                    | ViewElement::Flow(_)
                    | ViewElement::Aux(_)
                    | ViewElement::Module(_)
            )
        })
        .filter_map(|e| e.get_name().map(|n| canonicalize(n).into_owned()))
        .collect();
    let draws_connector = |from: &str, to: &str| {
        named.contains(to) || !drawn_before.contains(from) || !drawn_before.contains(to)
    };
    // Likewise a link the view draws for no dependency the model has goes only
    // with an edit to its reader, which a rename, changing no reads, is not. A
    // variable the view does not draw is drawn only when the patch names it: an
    // author who left a variable out of a view keeps it out whatever unrelated
    // edit follows. Whatever the view drew stays drawn, rebuilt where its kind
    // or attachment changed.
    let edited: HashSet<String> = patch
        .ops
        .iter()
        .filter(|op| {
            !matches!(
                op,
                simlin_base::project_patch::ModelOperation::RenameVariable { .. }
            )
        })
        .filter_map(named_by)
        .collect();
    let keeps_connector = |to: &str| !edited.contains(to);
    let draws_element = |ident: &str| named.contains(ident) || drawn_before.contains(ident);

    // Between steps 3 and 4a: detect variables whose type changed (e.g., Aux -> Stock).
    // When a caller issues UpsertStock for a variable that was previously an Aux, there
    // is no DeleteVariable in the patch and the old Aux element is still in state.
    // identify_new_elements only checks for UID presence, not element type, so the
    // stale element would survive.  We detect type mismatches here and remove the
    // old element so it is rebuilt with the correct type, keeping its uid (so its
    // links and aliases survive) and recording its center for the rebuild.
    let mut kind_changed_centers: Vec<(String, Point)> = Vec::new();
    {
        let kind_changed: Vec<String> = model
            .variables
            .iter()
            .filter_map(|var| {
                let canonical = canonicalize(var.get_ident()).into_owned();
                let uid = state.uid_manager.get_uid(&canonical)?;
                // Find the view element for this UID
                let elem = state.elements.iter().find(|e| e.get_uid() == uid)?;
                // Check for a type mismatch
                let mismatch = !matches!(
                    (var, elem),
                    (datamodel::Variable::Stock(_), ViewElement::Stock(_))
                        | (datamodel::Variable::Flow(_), ViewElement::Flow(_))
                        | (datamodel::Variable::Aux(_), ViewElement::Aux(_))
                        | (datamodel::Variable::Module(_), ViewElement::Module(_))
                );
                if mismatch { Some(canonical) } else { None }
            })
            .collect();
        for ident in kind_changed {
            let center = state.uid_manager.get_uid(&ident).and_then(|uid| {
                let element = state.elements.iter().find(|e| e.get_uid() == uid)?;
                element_center(element)
            });
            if let Some(center) = center {
                kind_changed_centers.push((ident.clone(), center));
            }
            state.remove_for_rebuild(&ident);
        }
    }

    // Between steps 3 and 4: detect flows whose stock connections changed.
    // A flow element keeps its old attached_to_uid values when preserved in state,
    // so a flow that moved from one stock to another would keep stale endpoints.
    // Such a flow is re-attached in place (`retarget_flow`): only its changed
    // ends move. When an end must attach to a stock that has no position yet, the
    // flow is removed instead, so identify_new_elements picks it up as new and it
    // is rebuilt with correct endpoints.
    //
    // This also handles transitions between stock and cloud endpoints: if the
    // model now expects a cloud source (from_stock == None) but the preserved
    // flow's source point is still attached to a stock UID, the flow is stale.
    let mut retargeted: HashSet<i32> = HashSet::new();
    {
        let uid_to_ident: HashMap<i32, String> = model
            .variables
            .iter()
            .filter_map(|var| {
                let ident = canonicalize(var.get_ident()).into_owned();
                state.uid_manager.get_uid(&ident).map(|uid| (uid, ident))
            })
            .collect();

        // Build the set of cloud UIDs so we can validate cloud-endpoint assignments.
        // When a cloud is expected (expected_from/to == None), the flow endpoint must
        // be either unattached or attached to a cloud.  Checking against cloud_uids
        // (rather than just "not in stock_uids") catches the case where a stock was
        // kind-changed to an aux: the old UID is reused by the new non-stock element,
        // so the flow must be rebuilt with a proper cloud endpoint.
        let cloud_uids: HashSet<i32> = state
            .elements
            .iter()
            .filter_map(|elem| match elem {
                ViewElement::Cloud(c) => Some(c.uid),
                _ => None,
            })
            .collect();

        // Whether the diagram this pass leaves will draw a stock: an end at one
        // it does not is the author's to place, whatever it is attached to.
        let stands = |ident: &str| {
            draws_element(ident)
                || state
                    .uid_manager
                    .get_uid(ident)
                    .is_some_and(|uid| state.draws_stock(uid))
        };
        let flows_to_reset: Vec<String> = state
            .elements
            .iter()
            .filter_map(|elem| {
                let flow = match elem {
                    ViewElement::Flow(f) => f,
                    _ => return None,
                };
                if flow.points.len() < 2 {
                    return None;
                }
                let flow_ident = uid_to_ident.get(&flow.uid)?;
                let (expected_from, expected_to) = metadata.flow_to_stocks.get(flow_ident)?;

                // An end at a stock must be attached to that stock -- one this
                // pass will draw may have no uid yet -- and an end at none to a
                // cloud, or to nothing.
                let matches = |expected: &Option<String>, attached: Option<i32>| match expected {
                    Some(stock) if !stands(stock) => true,
                    Some(stock) => {
                        attached.is_some() && attached == state.uid_manager.get_uid(stock)
                    }
                    None => attached.is_none_or(|uid| cloud_uids.contains(&uid)),
                };
                let last = flow.points.len() - 1;
                let from_matches = matches(expected_from, flow.points[0].attached_to_uid);
                let to_matches = matches(expected_to, flow.points[last].attached_to_uid);

                if from_matches && to_matches {
                    None
                } else {
                    Some(flow_ident.clone())
                }
            })
            .collect();

        // The stocks a re-attached pipe routes around and whose bodies a cloud
        // end stays out of: every drawn stock, plus the stocks a kind change
        // redraws in place below.
        let stock_centers: BTreeMap<i32, Point> = state
            .elements
            .iter()
            .filter_map(|e| match e {
                ViewElement::Stock(s) => Some((s.uid, Point::new(s.x, s.y))),
                _ => None,
            })
            .chain(kind_changed_centers.iter().filter_map(|(ident, pos)| {
                matches!(
                    model.get_variable(ident),
                    Some(datamodel::Variable::Stock(_))
                )
                .then_some(())?;
                let uid = state.uid_manager.get_uid(ident)?;
                Some((uid, *pos))
            }))
            .collect();
        for flow_ident in flows_to_reset {
            let uid = state.uid_manager.get_uid(&flow_ident);
            let expected = metadata
                .flow_to_stocks
                .get(&flow_ident)
                .and_then(|(from, to)| {
                    let stock_uid = |s: &Option<String>| match s {
                        None => Some(None),
                        Some(ident) => state.uid_manager.get_uid(ident).map(Some),
                    };
                    Some([stock_uid(from)?, stock_uid(to)?])
                });
            if let (Some(uid), Some(expected)) = (uid, expected)
                && retarget_flow(&mut state, uid, expected, &stock_centers)
            {
                retargeted.insert(uid);
                continue;
            }
            // identify_new_elements sees the uid with no element and classifies
            // the flow as new, so create_flow_view_element rebuilds it with
            // correct endpoints under the same uid, and the links into it
            // survive.
            state.remove_for_rebuild(&flow_ident);
        }
    }
    // A re-attached flow keeps its valve unless a new cloud covered it, when
    // the valve took the pipe's middle, which may be where a person parked
    // something.
    keep_retargeted_valves_clear(&mut state.elements, &retargeted);

    // Step 4
    let new_elements = state.identify_new_elements(model).filtered(draws_element);

    // Every element still standing at this point survived the patch untouched
    // (or was merely renamed): it keeps its position, and a labelled one its
    // label side, for the rest of the pass. Whatever gets created from here on
    // -- new variables, kind-changed rebuilds, flows rebuilt because their
    // attachment changed -- is absent from this snapshot, so `place_created`
    // below chooses its side and may move it. An alias is never created or
    // rebuilt here, so every alias keeps its side.
    let standing_uids: HashSet<i32> = state.elements.iter().map(ViewElement::get_uid).collect();
    let pinned_labels: HashSet<i32> = state
        .elements
        .iter()
        .filter(|elem| {
            matches!(
                elem,
                ViewElement::Stock(_)
                    | ViewElement::Flow(_)
                    | ViewElement::Aux(_)
                    | ViewElement::Module(_)
                    | ViewElement::Alias(_)
            ) && !retargeted.contains(&elem.get_uid())
        })
        .map(ViewElement::get_uid)
        .collect();
    let needs_label_placement = |uid: i32| !pinned_labels.contains(&uid);

    // A variable whose kind changed to a stock, a parameter or a module is
    // redrawn at its old element's center: an agent turning a parameter into a
    // stock changed what it is, not where a person put it. Its label side is
    // chosen afresh (it is absent from `pinned_labels`), and no pass below moves
    // it, unless its new shape covers another shape at that center
    // (`keep_created_nodes_clear`). A variable that became a flow is placed as a new flow, since its valve
    // belongs on the pipe between its stocks.
    let mut rebuilt_in_place: HashSet<i32> = HashSet::new();
    let mut in_place_idents: HashSet<String> = HashSet::new();
    for (ident, pos) in &kind_changed_centers {
        let Some(var) = model.get_variable(ident) else {
            continue;
        };
        let uid = state.get_or_alloc_uid(ident);
        let name = default_wrapping(&state.display_name(ident));
        let (x, y) = (pos.x, pos.y);
        let element = match var {
            datamodel::Variable::Stock(_) => ViewElement::Stock(view_element::Stock {
                name,
                uid,
                x,
                y,
                label_side: LabelSide::Bottom,
                compat: None,
            }),
            datamodel::Variable::Aux(_) => ViewElement::Aux(view_element::Aux {
                name,
                uid,
                x,
                y,
                label_side: LabelSide::Bottom,
                compat: None,
            }),
            datamodel::Variable::Module(_) => ViewElement::Module(view_element::Module {
                name,
                uid,
                x,
                y,
                label_side: LabelSide::Bottom,
            }),
            datamodel::Variable::Flow(_) => continue,
        };
        state.elements.push(element);
        rebuilt_in_place.insert(uid);
        in_place_idents.insert(ident.clone());
    }
    let new_elements = NewElements {
        new_stocks: without(new_elements.new_stocks, &in_place_idents),
        new_flows: new_elements.new_flows,
        new_auxes: without(new_elements.new_auxes, &in_place_idents),
        new_modules: without(new_elements.new_modules, &in_place_idents),
    };
    // What this pass created, less what it redrew in place.
    let moves = |uid: i32| !standing_uids.contains(&uid) && !rebuilt_in_place.contains(&uid);

    // Step 5: Draw what is new, anywhere: where it goes is `insert`'s to say.
    let drawn: HashSet<String> = model
        .variables
        .iter()
        .map(|v| canonicalize(v.get_ident()).into_owned())
        .filter(|ident| {
            new_elements.new_stocks.contains(ident)
                || state
                    .uid_manager
                    .get_uid(ident)
                    .is_some_and(|uid| state.draws_stock(uid))
        })
        .collect();
    let first_created = state.elements.len();
    for ident in new_elements
        .new_stocks
        .iter()
        .chain(&new_elements.new_auxes)
        .chain(&new_elements.new_modules)
        .chain(&new_elements.new_flows)
    {
        let Some(var) = model.get_variable(ident) else {
            continue;
        };
        create_element(&mut state, &metadata, var, &|stock| drawn.contains(stock));
    }
    let mut created: HashSet<i32> = state.elements[first_created..]
        .iter()
        .map(ViewElement::get_uid)
        .collect();

    diff_connectors(&mut state, &metadata, draws_connector, keeps_connector);
    diff_clouds(&mut state, &metadata);

    // Step 6: Place it.
    let links = created_links(&state, old_view);
    let sheets = ghosts_across_sheets(&mut state, old_view, &links, &mut created);
    place_created(
        &mut state,
        model,
        &created,
        &links,
        &sheets,
        &needs_label_placement,
    );
    drop_unused_ghosts(&mut state, old_view);
    let created_flows: HashSet<i32> = state
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Flow(f) if created.contains(&f.uid) => Some(f.uid),
            _ => None,
        })
        .collect();
    finish_flow_geometry(&mut state.elements, |uid| created_flows.contains(&uid));
    keep_created_nodes_clear(&mut state.elements, |uid| {
        moves(uid) || rebuilt_in_place.contains(&uid)
    });
    rebow_moved_links(&mut state.elements, old_view);

    validate_view_completeness(&state, model, draws_element)?;
    let mut view = build_stock_flow_from_state(state, old_view);
    put_on_sheets(&mut view, old_view);
    Ok(view)
}

/// `view` with every number in it one a diagram can hold, or `None` where it has
/// no others: a file may hold any float as a coordinate, and nothing can be
/// placed among elements that are nowhere.
fn sanitized(view: &datamodel::StockFlow) -> Option<datamodel::StockFlow> {
    /// Further out than any diagram reaches, and no further than distances can
    /// be squared.
    const FARTHEST: f64 = 1e9;
    /// The coordinates of an element, its own and its pipe's.
    fn numbers(e: &mut ViewElement) -> Vec<&mut f64> {
        match e {
            ViewElement::Aux(v) => vec![&mut v.x, &mut v.y],
            ViewElement::Stock(v) => vec![&mut v.x, &mut v.y],
            ViewElement::Module(v) => vec![&mut v.x, &mut v.y],
            ViewElement::Alias(v) => vec![&mut v.x, &mut v.y],
            ViewElement::Cloud(v) => vec![&mut v.x, &mut v.y],
            ViewElement::Group(v) => vec![&mut v.x, &mut v.y, &mut v.width, &mut v.height],
            ViewElement::Flow(v) => {
                let mut out = vec![&mut v.x, &mut v.y];
                out.extend(v.points.iter_mut().flat_map(|p| [&mut p.x, &mut p.y]));
                out
            }
            ViewElement::Link(v) => match &mut v.shape {
                LinkShape::Arc(angle) => vec![angle],
                LinkShape::MultiPoint(points) => points
                    .iter_mut()
                    .flat_map(|p| [&mut p.x, &mut p.y])
                    .collect(),
                LinkShape::Straight => Vec::new(),
            },
        }
    }
    let mut elements = view.elements.to_vec();
    let mut found = false;
    for e in &mut elements {
        for v in numbers(e) {
            if !v.is_finite() || v.abs() > FARTHEST {
                *v = 0.0;
                found = true;
            }
        }
    }
    found.then(|| datamodel::StockFlow {
        elements: elements.into(),
        ..view.clone()
    })
}

/// The center of a drawn variable.
fn element_center(elem: &ViewElement) -> Option<Point> {
    match elem {
        ViewElement::Aux(a) => Some(Point::new(a.x, a.y)),
        ViewElement::Module(m) => Some(Point::new(m.x, m.y)),
        ViewElement::Stock(s) => Some(Point::new(s.x, s.y)),
        ViewElement::Flow(f) => Some(Point::new(f.x, f.y)),
        _ => None,
    }
}

/// The box of the shape an element draws, its name and pipe aside.
pub(crate) fn drawn_shape(elem: &ViewElement) -> Option<simlin_diagram::common::Rect> {
    let (x, y, kind) = match elem {
        ViewElement::Aux(a) => (a.x, a.y, Kind::Aux),
        ViewElement::Stock(s) => (s.x, s.y, Kind::Stock),
        ViewElement::Module(m) => (m.x, m.y, Kind::Module),
        ViewElement::Cloud(c) => (c.x, c.y, Kind::Cloud),
        ViewElement::Flow(f) => (f.x, f.y, Kind::Valve),
        ViewElement::Alias(a) => (a.x, a.y, Kind::Alias),
        ViewElement::Link(_) | ViewElement::Group(_) => return None,
    };
    let (hw, hh) = kind.half_size();
    Some(rect_around(simlin_diagram::common::Point { x, y }, hw, hh))
}

#[cfg(test)]
#[path = "incremental_sharing_tests.rs"]
mod sharing_tests;

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;
