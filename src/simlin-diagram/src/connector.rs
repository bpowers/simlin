// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::f64::consts::PI;

use crate::arrowhead::{
    ArrowheadGeometry, ArrowheadType, arrowhead_geometry, render_arrowhead_geometry,
};
use crate::common::{
    Circle, Point, Rect, deg_to_rad, escape_xml_attr, is_inf, is_zero, js_format_number,
    rad_to_deg, square,
};
use crate::constants::*;
use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::{self, LinkShape};

/// Number of straight segments used to approximate a drawn arc connector when
/// producing its polyline for hit testing. 16 segments closely tracks the
/// curve: the maximum chord-to-arc deviation for a half-circle sampled this
/// finely is well under a pixel at typical diagram radii. It does not affect
/// rendered SVG (the renderer still emits a single `A` arc command).
pub const ARC_POLYLINE_SAMPLES: usize = 16;

enum ElementShape {
    Circle { r: f64 },
    Rect { hw: f64, hh: f64 },
}

fn element_shape(element: &ViewElement) -> ElementShape {
    match element {
        ViewElement::Stock(_) => ElementShape::Rect {
            hw: STOCK_WIDTH / 2.0,
            hh: STOCK_HEIGHT / 2.0,
        },
        ViewElement::Module(_) => ElementShape::Rect {
            hw: MODULE_WIDTH / 2.0,
            hh: MODULE_HEIGHT / 2.0,
        },
        _ => ElementShape::Circle { r: AUX_RADIUS },
    }
}

fn ray_rect_intersection(cx: f64, cy: f64, hw: f64, hh: f64, theta: f64) -> Point {
    let cos_t = theta.cos();
    let sin_t = theta.sin();

    let t = if is_zero(cos_t) {
        hh / sin_t.abs()
    } else if is_zero(sin_t) {
        hw / cos_t.abs()
    } else {
        let t_x = hw / cos_t.abs();
        let t_y = hh / sin_t.abs();
        t_x.min(t_y)
    };

    Point {
        x: cx + t * cos_t,
        y: cy + t * sin_t,
    }
}

fn circle_rect_intersections(circ: &Circle, cx: f64, cy: f64, hw: f64, hh: f64) -> Vec<Point> {
    let eps = 1e-9;
    let mut points = Vec::with_capacity(8);

    // Horizontal edges (y = cy +/- hh)
    for y_edge in [cy - hh, cy + hh] {
        let dy = y_edge - circ.y;
        let disc = circ.r * circ.r - dy * dy;
        if disc >= 0.0 {
            let sqrt_disc = disc.sqrt();
            for x in [circ.x + sqrt_disc, circ.x - sqrt_disc] {
                if x >= cx - hw - eps && x <= cx + hw + eps {
                    points.push(Point { x, y: y_edge });
                }
            }
        }
    }

    // Vertical edges (x = cx +/- hw)
    for x_edge in [cx - hw, cx + hw] {
        let dx = x_edge - circ.x;
        let disc = circ.r * circ.r - dx * dx;
        if disc >= 0.0 {
            let sqrt_disc = disc.sqrt();
            for y in [circ.y + sqrt_disc, circ.y - sqrt_disc] {
                if y >= cy - hh - eps && y <= cy + hh + eps {
                    let is_dup = points
                        .iter()
                        .any(|p| (p.x - x_edge).abs() < eps && (p.y - y).abs() < eps);
                    if !is_dup {
                        points.push(Point { x: x_edge, y });
                    }
                }
            }
        }
    }

    points
}

fn is_element_arrayed(element: &ViewElement, is_arrayed_fn: &dyn Fn(&str) -> bool) -> bool {
    match element {
        ViewElement::Aux(a) => is_arrayed_fn(&a.name),
        ViewElement::Stock(s) => is_arrayed_fn(&s.name),
        ViewElement::Flow(f) => is_arrayed_fn(&f.name),
        _ => false,
    }
}

pub fn get_visual_center(
    element: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> (f64, f64) {
    let (cx, cy) = match element {
        ViewElement::Aux(a) => (a.x, a.y),
        ViewElement::Stock(s) => (s.x, s.y),
        ViewElement::Flow(f) => (f.x, f.y),
        ViewElement::Module(m) => (m.x, m.y),
        ViewElement::Alias(a) => (a.x, a.y),
        ViewElement::Cloud(c) => (c.x, c.y),
        ViewElement::Link(_) | ViewElement::Group(_) => (0.0, 0.0),
    };

    let offset = if is_element_arrayed(element, is_arrayed_fn) {
        ARRAYED_OFFSET
    } else {
        0.0
    };

    (cx - offset, cy - offset)
}

pub(crate) fn opposite_theta(theta: f64) -> f64 {
    let mut t = theta + PI;
    if t > PI {
        t -= 2.0 * PI;
    }
    t
}

pub(crate) fn intersect_element_straight(
    element: &ViewElement,
    theta: f64,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> Point {
    let (cx, cy) = get_visual_center(element, is_arrayed_fn);

    match element_shape(element) {
        ElementShape::Circle { r } => Point {
            x: cx + r * theta.cos(),
            y: cy + r * theta.sin(),
        },
        ElementShape::Rect { hw, hh } => ray_rect_intersection(cx, cy, hw, hh, theta),
    }
}

pub(crate) fn intersect_element_arc(
    element: &ViewElement,
    circ: &Circle,
    inv: bool,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> Point {
    let (cx, cy) = get_visual_center(element, is_arrayed_fn);

    match element_shape(element) {
        ElementShape::Circle { r } => {
            // atan (not tan), mirroring both the Rect branch below and the
            // TypeScript renderer: a tight arc between nearby elements can
            // push r/circ.r past tan's pi/2 asymptote, where tan goes huge or
            // flips sign and swings the arrowhead to the wrong side. atan is
            // bounded and monotonic for all ratios.
            let off_theta = (r / circ.r).atan();
            let element_center_theta = (cy - circ.y).atan2(cx - circ.x);
            let theta = element_center_theta + if inv { 1.0 } else { -1.0 } * off_theta;

            Point {
                x: circ.x + circ.r * theta.cos(),
                y: circ.y + circ.r * theta.sin(),
            }
        }
        ElementShape::Rect { hw, hh } => {
            let intersections = circle_rect_intersections(circ, cx, cy, hw, hh);
            if intersections.is_empty() {
                let dir = (cy - circ.y).atan2(cx - circ.x);
                return ray_rect_intersection(cx, cy, hw, hh, dir);
            }

            // Use a reference point on the arc to pick the correct intersection.
            // atan (not tan) gives a monotonic, bounded angular offset that avoids
            // discontinuities when r_approx/circ.r crosses tan's asymptotes.
            let r_approx = hw.max(hh);
            let off_theta = (r_approx / circ.r).atan();
            let element_center_theta = (cy - circ.y).atan2(cx - circ.x);
            let target_theta = element_center_theta + if inv { 1.0 } else { -1.0 } * off_theta;
            let target = Point {
                x: circ.x + circ.r * target_theta.cos(),
                y: circ.y + circ.r * target_theta.sin(),
            };

            intersections
                .into_iter()
                .min_by(|a, b| {
                    let da = square(a.x - target.x) + square(a.y - target.y);
                    let db = square(b.x - target.x) + square(b.y - target.y);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap()
        }
    }
}

pub(crate) fn is_straight_line(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> bool {
    match &element.shape {
        LinkShape::Straight => true,
        LinkShape::Arc(arc) => {
            let from_visual = get_visual_center(from, is_arrayed_fn);
            let to_visual = get_visual_center(to, is_arrayed_fn);
            let mid_theta = (to_visual.1 - from_visual.1).atan2(to_visual.0 - from_visual.0);
            let takeoff_angle = deg_to_rad(*arc);
            (mid_theta - takeoff_angle).abs() < deg_to_rad(STRAIGHT_LINE_MAX)
        }
        LinkShape::MultiPoint(_) => false,
    }
}

pub(crate) fn arc_circle(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> Option<Circle> {
    let from_visual = get_visual_center(from, is_arrayed_fn);
    let to_visual = get_visual_center(to, is_arrayed_fn);

    let arc = match &element.shape {
        LinkShape::Arc(a) => *a,
        _ => return None,
    };

    let slope_takeoff = deg_to_rad(arc).tan();
    let mut slope_perp_to_takeoff = -1.0 / slope_takeoff;
    if is_zero(slope_perp_to_takeoff) {
        slope_perp_to_takeoff = 0.0;
    } else if is_inf(slope_perp_to_takeoff) {
        slope_perp_to_takeoff = if slope_perp_to_takeoff > 0.0 {
            f64::INFINITY
        } else {
            f64::NEG_INFINITY
        };
    }

    let b_from = from_visual.1 - slope_perp_to_takeoff * from_visual.0;

    let (cx, cy) = if from_visual.1 == to_visual.1 {
        let cx = (from_visual.0 + to_visual.0) / 2.0;
        let cy = slope_perp_to_takeoff * cx + b_from;
        (cx, cy)
    } else {
        let slope_bisector = (from_visual.1 - to_visual.1) / (from_visual.0 - to_visual.0);
        let slope_perp_to_bisector = -1.0 / slope_bisector;
        let midx = (from_visual.0 + to_visual.0) / 2.0;
        let midy = (from_visual.1 + to_visual.1) / 2.0;
        let b_perp = midy - slope_perp_to_bisector * midx;

        if is_inf(slope_perp_to_takeoff) {
            let cx = from_visual.0;
            let cy = slope_perp_to_bisector * cx + b_perp;
            (cx, cy)
        } else {
            let cx = (b_from - b_perp) / (slope_perp_to_bisector - slope_perp_to_takeoff);
            let cy = slope_perp_to_takeoff * cx + b_from;
            (cx, cy)
        }
    };

    let cr = (square(from_visual.0 - cx) + square(from_visual.1 - cy)).sqrt();
    Some(Circle {
        x: cx,
        y: cy,
        r: cr,
    })
}

/// A straight connector's drawn geometry: the segment between the two
/// elements' boundaries along the bearing of their centers, and that bearing
/// in degrees for the arrowhead.
#[derive(Debug, Clone, Copy)]
pub struct StraightGeometry {
    pub start: Point,
    pub end: Point,
    pub arrow_theta: f64,
}

impl StraightGeometry {
    /// The arrowhead at the segment's end.
    pub fn arrowhead(&self) -> ArrowheadGeometry {
        arrowhead_geometry(self.end.x, self.end.y, self.arrow_theta, ARROWHEAD_RADIUS)
    }
}

pub(crate) fn straight_geometry(
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> StraightGeometry {
    let from_visual = get_visual_center(from, is_arrayed_fn);
    let to_visual = get_visual_center(to, is_arrayed_fn);
    let theta = (to_visual.1 - from_visual.1).atan2(to_visual.0 - from_visual.0);
    StraightGeometry {
        start: intersect_element_straight(from, theta, is_arrayed_fn),
        end: intersect_element_straight(to, opposite_theta(theta), is_arrayed_fn),
        arrow_theta: rad_to_deg(theta),
    }
}

/// The SVG class a connector's visible path carries.
fn connector_class(dashed: bool) -> &'static str {
    if dashed {
        "simlin-connector simlin-connector-dashed"
    } else {
        "simlin-connector"
    }
}

fn render_straight_line(g: &StraightGeometry, dashed: bool) -> String {
    let path = format!(
        "M{},{}L{},{}",
        js_format_number(g.start.x),
        js_format_number(g.start.y),
        js_format_number(g.end.x),
        js_format_number(g.end.y)
    );

    let mut svg = String::new();
    svg.push_str("<g>");
    svg.push_str(&format!(
        "<path d=\"{}\" class=\"simlin-connector-bg\"></path>",
        escape_xml_attr(&path)
    ));
    svg.push_str(&format!(
        "<path d=\"{}\" class=\"{}\"></path>",
        escape_xml_attr(&path),
        connector_class(dashed)
    ));
    svg.push_str(&render_arrowhead_geometry(
        &g.arrowhead(),
        ArrowheadType::Connector,
    ));
    svg.push_str("</g>");
    svg
}

/// The exact scalars `render_arc` needs to format its SVG, plus what an arc
/// sampler needs to reproduce the drawn curve as a polyline. All fields are
/// raw f64 (no pre-rounding): rounding happens only at the `js_format_number`
/// boundary in `render_arc`, so the SVG string stays byte-for-byte identical
/// to the pre-factor-out code (and to the TypeScript renderer).
#[derive(Debug, Clone, Copy)]
pub struct ArcGeometry {
    /// SVG path start (= `from_visual`, the source element center).
    pub start: Point,
    /// SVG path end (= `to_visual`, the target element center).
    pub arc_end: Point,
    /// Arc center and radius.
    pub circ: Circle,
    /// SVG large-arc-flag.
    pub sweep: bool,
    /// SVG sweep-flag.
    pub inv: bool,
    /// Arrowhead anchor point on the target element boundary.
    pub end: Point,
    /// Final arrowhead rotation in degrees (already adjusted for `inv`).
    pub arrow_theta: f64,
}

impl ArcGeometry {
    /// The arrowhead where the arc meets the target element.
    pub fn arrowhead(&self) -> ArrowheadGeometry {
        arrowhead_geometry(self.end.x, self.end.y, self.arrow_theta, ARROWHEAD_RADIUS)
    }
}

/// Compute the drawn-arc geometry for a connector. Returns `None` in the two
/// cases the renderer draws nothing: a non-`Arc` shape (e.g. `MultiPoint`) and
/// a degenerate arc where `arc_circle` cannot be constructed. The body is the
/// verbatim geometry the original `render_arc` computed (lines that produced
/// `circ`, `inv`, `sweep`, `start`, `arc_end`, `end`, and `arrow_theta`).
fn arc_geometry(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> Option<ArcGeometry> {
    let from_visual = get_visual_center(from, is_arrayed_fn);
    let to_visual = get_visual_center(to, is_arrayed_fn);

    let circ = arc_circle(element, from, to, is_arrayed_fn)?;

    let takeoff_angle = match &element.shape {
        LinkShape::Arc(arc) => deg_to_rad(*arc),
        _ => return None,
    };

    let (takeoff_x, takeoff_y) = (takeoff_angle.cos(), takeoff_angle.sin());

    // The arc leaves the source along its takeoff, so it runs around its circle
    // the way the takeoff turns about the circle's center -- also where it is
    // exactly half the circle, and the center is on neither side of the chord.
    let inv = (from_visual.0 - circ.x) * takeoff_y - (from_visual.1 - circ.y) * takeoff_x > 0.0;

    // It is the longer way around when it bulges to the side the center is on.
    let chord = (to_visual.0 - from_visual.0, to_visual.1 - from_visual.1);
    let side1 = (circ.x - from_visual.0) * chord.1 - (circ.y - from_visual.1) * chord.0;
    let side2 = takeoff_x * chord.1 - takeoff_y * chord.0;
    let sweep = (side1 < 0.0) == (side2 < 0.0);

    let start = Point {
        x: from_visual.0,
        y: from_visual.1,
    };
    let arc_end = Point {
        x: to_visual.0,
        y: to_visual.1,
    };
    let end = intersect_element_arc(to, &circ, !inv, is_arrayed_fn);

    let mut arrow_theta = rad_to_deg((end.y - circ.y).atan2(end.x - circ.x)) - 90.0;
    if inv {
        arrow_theta += 180.0;
    }

    Some(ArcGeometry {
        start,
        arc_end,
        circ,
        sweep,
        inv,
        end,
        arrow_theta,
    })
}

/// The box a connector's arc covers, its ends included: `None` for a connector
/// drawn straight, which stays between the elements it joins, or not drawn.
///
/// On thousandths of a unit, so that the last bit of a trigonometric function,
/// which the two renderers' languages may round differently, never decides
/// which whole unit a fit-to-content edge falls on.
pub fn connector_bounds(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> Option<Rect> {
    let ConnectorGeometry::Arc(g) = connector_geometry(element, from, to, is_arrayed_fn) else {
        return None;
    };
    let full = 2.0 * PI;
    let ahead = |from: f64, to: f64| {
        let d = if g.inv { to - from } else { from - to };
        ((d % full) + full) % full
    };
    let start = (g.start.y - g.circ.y).atan2(g.start.x - g.circ.x);
    let end = (g.arc_end.y - g.circ.y).atan2(g.arc_end.x - g.circ.x);
    let span = ahead(start, end);
    let mut xs = vec![g.start.x, g.arc_end.x];
    let mut ys = vec![g.start.y, g.arc_end.y];
    // Where the arc turns back: the extremes of its circle that lie on it.
    for (theta, x, y) in [
        (0.0, 1.0, 0.0),
        (PI / 2.0, 0.0, 1.0),
        (PI, -1.0, 0.0),
        (-PI / 2.0, 0.0, -1.0),
    ] {
        if ahead(start, theta) < span {
            xs.push(g.circ.x + g.circ.r * x);
            ys.push(g.circ.y + g.circ.r * y);
        }
    }
    let tidy = |v: f64| (v * 1000.0 + 0.5).floor() / 1000.0;
    let least = |vs: &[f64]| tidy(vs.iter().copied().fold(f64::INFINITY, f64::min));
    let most = |vs: &[f64]| tidy(vs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let bounds = Rect {
        top: least(&ys),
        left: least(&xs),
        right: most(&xs),
        bottom: most(&ys),
    };
    let finite = [bounds.top, bounds.left, bounds.right, bounds.bottom]
        .iter()
        .all(|v| v.is_finite());
    finite.then_some(bounds)
}

/// Sample the drawn SVG arc as a polyline from `g.start` to `g.arc_end` along
/// `g.circ`, around it the way the SVG sweep-flag (`g.inv`) says. Its circle and
/// that direction are the whole arc: the large-arc flag follows from them, and
/// on exactly half a circle says nothing. Returns `samples.max(2) + 1` points.
fn sample_arc(g: &ArcGeometry, samples: usize) -> Vec<Point> {
    let n = samples.max(2);
    let theta0 = (g.start.y - g.circ.y).atan2(g.start.x - g.circ.x);
    let theta1 = (g.arc_end.y - g.circ.y).atan2(g.arc_end.x - g.circ.x);
    let full = 2.0 * PI;
    let delta = if g.inv {
        (theta1 - theta0).rem_euclid(full)
    } else {
        -(theta0 - theta1).rem_euclid(full)
    };
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let th = theta0 + delta * t;
            Point {
                x: g.circ.x + g.circ.r * th.cos(),
                y: g.circ.y + g.circ.r * th.sin(),
            }
        })
        .collect()
}

/// The polyline the renderer draws for a connector. Straight links are clipped to element boundaries (matching
/// `render_straight_line`); arcs are sampled center-to-center along the arc
/// circle (matching `render_arc`, which draws start=from_visual to
/// arc_end=to_visual); MultiPoint links return an empty vec because the
/// renderer draws nothing for them today (known gap).
pub fn connector_polyline(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
    arc_samples: usize,
) -> Vec<Point> {
    match connector_geometry(element, from, to, is_arrayed_fn) {
        ConnectorGeometry::Straight(g) => vec![g.start, g.end],
        ConnectorGeometry::Arc(g) => sample_arc(&g, arc_samples),
        // MultiPoint or degenerate arc: renderer draws nothing
        ConnectorGeometry::Undrawable => Vec::new(),
    }
}

/// How a connector is drawn: straight, as an arc, or not at all (a
/// `MultiPoint` link, or an arc whose circle cannot be constructed). This is
/// the one statement of that choice; `render_connector`, the scene, and
/// `connector_polyline` all read it.
#[derive(Debug)]
pub enum ConnectorGeometry {
    Straight(StraightGeometry),
    Arc(ArcGeometry),
    Undrawable,
}

pub fn connector_geometry(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> ConnectorGeometry {
    if is_straight_line(element, from, to, is_arrayed_fn) {
        ConnectorGeometry::Straight(straight_geometry(from, to, is_arrayed_fn))
    } else {
        match arc_geometry(element, from, to, is_arrayed_fn) {
            Some(g) => ConnectorGeometry::Arc(g),
            None => ConnectorGeometry::Undrawable,
        }
    }
}

/// A connector into a stock is drawn dashed, as the web canvas's
/// `isDashed: to.type === 'stock'` draws it.
pub(crate) fn connector_is_dashed(to: &ViewElement) -> bool {
    matches!(to, ViewElement::Stock(_))
}

fn render_arc(g: &ArcGeometry, dashed: bool) -> String {
    let path = format!(
        "M{},{}A{},{} 0 {},{} {},{}",
        js_format_number(g.start.x),
        js_format_number(g.start.y),
        js_format_number(g.circ.r),
        js_format_number(g.circ.r),
        g.sweep as u8,
        g.inv as u8,
        js_format_number(g.arc_end.x),
        js_format_number(g.arc_end.y)
    );

    let mut svg = String::new();
    svg.push_str("<g>");
    svg.push_str(&format!(
        "<path d=\"{}\" class=\"simlin-connector-bg\"></path>",
        escape_xml_attr(&path)
    ));
    svg.push_str(&format!(
        "<path d=\"{}\" class=\"{}\"></path>",
        escape_xml_attr(&path),
        connector_class(dashed)
    ));
    svg.push_str(&render_arrowhead_geometry(
        &g.arrowhead(),
        ArrowheadType::Connector,
    ));
    svg.push_str("</g>");
    svg
}

pub(crate) fn render_connector(
    element: &view_element::Link,
    from: &ViewElement,
    to: &ViewElement,
    is_arrayed_fn: &dyn Fn(&str) -> bool,
) -> String {
    let dashed = connector_is_dashed(to);
    match connector_geometry(element, from, to, is_arrayed_fn) {
        ConnectorGeometry::Straight(g) => render_straight_line(&g, dashed),
        ConnectorGeometry::Arc(g) => render_arc(&g, dashed),
        ConnectorGeometry::Undrawable => "<g></g>".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use simlin_base::datamodel::view_element::LabelSide;

    fn make_aux_ve(x: f64, y: f64, name: &str, uid: i32) -> ViewElement {
        ViewElement::Aux(view_element::Aux {
            name: name.to_string(),
            uid,
            x,
            y,
            label_side: LabelSide::Bottom,
            compat: None,
        })
    }

    fn make_stock_ve(x: f64, y: f64, name: &str, uid: i32) -> ViewElement {
        ViewElement::Stock(view_element::Stock {
            name: name.to_string(),
            uid,
            x,
            y,
            label_side: LabelSide::Bottom,
            compat: None,
        })
    }

    fn not_arrayed(_name: &str) -> bool {
        false
    }

    #[test]
    fn test_render_connector_straight() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Straight,
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 100.0, "b", 2);

        let svg = render_connector(&link, &from, &to, &not_arrayed);
        assert!(svg.contains("simlin-connector"));
        assert!(svg.contains("simlin-arrowhead-link"));
        assert!(!svg.contains("simlin-connector-dashed"));
    }

    #[test]
    fn test_render_connector_to_stock_is_dashed() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Straight,
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_stock_ve(200.0, 100.0, "b", 2);

        let svg = render_connector(&link, &from, &to, &not_arrayed);
        assert!(svg.contains("simlin-connector-dashed"));
    }

    #[test]
    fn test_render_connector_arc() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Arc(30.0),
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 200.0, "b", 2);

        let svg = render_connector(&link, &from, &to, &not_arrayed);
        assert!(svg.contains("<g>"));
        assert!(svg.contains("simlin-arrowhead-link"));
    }

    /// Byte-identical regression guard for the arc factor-out *and* the
    /// cross-toolchain portability of emitted SVG coordinates. The expected
    /// string is the OUTPUT of the coordinate-quantization helper
    /// `common::js_format_number` (6 decimal places, trailing-zero-trimmed);
    /// without quantization, 1-ULP f64 differences from compiler or hardware
    /// variation would change individual bytes (e.g. `273.2050807568877` vs
    /// `273.20508075688764`) and trip this guard on otherwise-equivalent
    /// builds. The TypeScript renderer must format coordinates identically so
    /// the cross-language parity at `src/diagram/tests/svg-rendering.test.ts`
    /// (`expect(rustSvg).toBe(tsSvg)`) keeps holding.
    #[test]
    fn test_render_arc_svg_byte_identical() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Arc(30.0),
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 200.0, "b", 2);

        let svg = render_connector(&link, &from, &to, &not_arrayed);
        let expected = "<g><path d=\"M100,100A273.205081,273.205081 0 0,1 200,200\" class=\"simlin-connector-bg\"></path><path d=\"M100,100A273.205081,273.205081 0 0,1 200,200\" class=\"simlin-connector\"></path><g><path d=\"M199.874164,192.284057L188.624164,196.784057A27,27 0 0,1 188.624164,187.784057z\" class=\"simlin-arrowhead-bg\" transform=\"rotate(58.113228,195.374164,192.284057)\"></path><path d=\"M195.374164,192.284057L189.374164,195.284057A18,18 0 0,1 189.374164,189.284057z\" class=\"simlin-arrowhead-link\" transform=\"rotate(58.113228,195.374164,192.284057)\"></path></g></g>";
        assert_eq!(svg, expected);
        assert!(svg.starts_with("<g><path d=\"M100,100A"));
    }

    #[test]
    fn test_connector_polyline_straight_uses_boundary_endpoints() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Straight,
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 100.0, "b", 2);

        let poly = connector_polyline(&link, &from, &to, &not_arrayed, ARC_POLYLINE_SAMPLES);
        assert_eq!(poly.len(), 2, "straight link yields exactly two points");

        // Endpoints are clipped to the element boundary (AUX_RADIUS), NOT the
        // raw centers (100,100) and (200,100). theta = 0 along +x.
        let expected_start = intersect_element_straight(&from, 0.0, &not_arrayed);
        let expected_end = intersect_element_straight(&to, opposite_theta(0.0), &not_arrayed);
        assert!((poly[0].x - expected_start.x).abs() < 1e-9);
        assert!((poly[0].y - expected_start.y).abs() < 1e-9);
        assert!((poly[1].x - expected_end.x).abs() < 1e-9);
        assert!((poly[1].y - expected_end.y).abs() < 1e-9);
        // Sanity: start is offset from the center by AUX_RADIUS, not at center.
        assert!((poly[0].x - (100.0 + AUX_RADIUS)).abs() < 1e-9);
        assert!((poly[1].x - (200.0 - AUX_RADIUS)).abs() < 1e-9);
    }

    #[test]
    fn test_connector_polyline_arc_samples_on_circle() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::Arc(30.0),
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 200.0, "b", 2);

        let poly = connector_polyline(&link, &from, &to, &not_arrayed, ARC_POLYLINE_SAMPLES);
        assert_eq!(
            poly.len(),
            ARC_POLYLINE_SAMPLES + 1,
            "arc yields ARC_POLYLINE_SAMPLES segments => N+1 points"
        );

        // The drawn arc goes center-to-center (start = from_visual,
        // arc_end = to_visual).
        let first = poly.first().unwrap();
        let last = poly.last().unwrap();
        assert!((first.x - 100.0).abs() < 1e-6 && (first.y - 100.0).abs() < 1e-6);
        assert!((last.x - 200.0).abs() < 1e-6 && (last.y - 200.0).abs() < 1e-6);

        // Every sampled point lies on the arc circle.
        let circ = arc_circle(&link, &from, &to, &not_arrayed).unwrap();
        for p in &poly {
            let d = (square(p.x - circ.x) + square(p.y - circ.y)).sqrt();
            assert!(
                (d - circ.r).abs() < 1e-6,
                "point ({}, {}) not on arc circle: dist {} vs r {}",
                p.x,
                p.y,
                d,
                circ.r
            );
        }
    }

    #[test]
    fn test_connector_polyline_multipoint_is_empty() {
        let link = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::MultiPoint(vec![]),
            polarity: None,
        };
        let from = make_aux_ve(100.0, 100.0, "a", 1);
        let to = make_aux_ve(200.0, 200.0, "b", 2);

        let poly = connector_polyline(&link, &from, &to, &not_arrayed, ARC_POLYLINE_SAMPLES);
        assert!(
            poly.is_empty(),
            "MultiPoint links draw nothing, so the polyline is empty"
        );
    }

    // --- ray_rect_intersection tests ---

    fn assert_on_rect_boundary(p: Point, cx: f64, cy: f64, hw: f64, hh: f64) {
        let on_left_right = ((p.x - cx).abs() - hw).abs() < 1e-6;
        let on_top_bottom = ((p.y - cy).abs() - hh).abs() < 1e-6;
        assert!(
            on_left_right || on_top_bottom,
            "Point ({}, {}) is not on boundary of rect centered ({}, {}) with hw={}, hh={}",
            p.x,
            p.y,
            cx,
            cy,
            hw,
            hh
        );
        assert!(
            (p.x - cx).abs() <= hw + 1e-6,
            "x={} is outside rect x-range",
            p.x
        );
        assert!(
            (p.y - cy).abs() <= hh + 1e-6,
            "y={} is outside rect y-range",
            p.y
        );
    }

    #[test]
    fn test_ray_rect_cardinal_right() {
        let p = ray_rect_intersection(100.0, 100.0, 22.5, 17.5, 0.0);
        assert!((p.x - 122.5).abs() < 1e-6);
        assert!((p.y - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_ray_rect_cardinal_down() {
        let p = ray_rect_intersection(100.0, 100.0, 22.5, 17.5, PI / 2.0);
        assert!((p.x - 100.0).abs() < 1e-6);
        assert!((p.y - 117.5).abs() < 1e-6);
    }

    #[test]
    fn test_ray_rect_cardinal_left() {
        let p = ray_rect_intersection(100.0, 100.0, 22.5, 17.5, PI);
        assert!((p.x - 77.5).abs() < 1e-6);
        assert!((p.y - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_ray_rect_cardinal_up() {
        let p = ray_rect_intersection(100.0, 100.0, 22.5, 17.5, -PI / 2.0);
        assert!((p.x - 100.0).abs() < 1e-6);
        assert!((p.y - 82.5).abs() < 1e-6);
    }

    #[test]
    fn test_ray_rect_diagonal_45_hits_top_bottom() {
        // For a 45x35 rect (hw=22.5, hh=17.5), 45 degrees hits the
        // right edge since hw > hh: t_x = 22.5, t_y = 17.5, min is t_y
        // Wait: t_x = hw/|cos(45)| = 22.5/0.707 = 31.8
        //       t_y = hh/|sin(45)| = 17.5/0.707 = 24.7
        // So t_y < t_x, ray hits top/bottom edge first
        let p = ray_rect_intersection(0.0, 0.0, 22.5, 17.5, PI / 4.0);
        assert!((p.y - 17.5).abs() < 1e-6, "should hit bottom edge");
        assert_on_rect_boundary(p, 0.0, 0.0, 22.5, 17.5);
    }

    #[test]
    fn test_ray_rect_preserves_angle() {
        let cx = 50.0;
        let cy = 80.0;
        for angle_deg in [15.0, 30.0, 60.0, 75.0, 120.0, 210.0, 300.0, 350.0] {
            let theta = deg_to_rad(angle_deg);
            let p = ray_rect_intersection(cx, cy, 22.5, 17.5, theta);
            let actual_theta = (p.y - cy).atan2(p.x - cx);
            let diff = (actual_theta - theta).abs();
            let diff = if diff > PI { 2.0 * PI - diff } else { diff };
            assert!(
                diff < 1e-6,
                "angle mismatch at {} degrees: expected {}, got {}",
                angle_deg,
                theta,
                actual_theta
            );
            assert_on_rect_boundary(p, cx, cy, 22.5, 17.5);
        }
    }

    // --- circle_rect_intersections tests ---

    fn assert_on_circle(p: Point, circ: &Circle) {
        let dist = (square(p.x - circ.x) + square(p.y - circ.y)).sqrt();
        assert!(
            (dist - circ.r).abs() < 1e-6,
            "Point ({}, {}) is not on circle center ({}, {}) r={}. dist={}",
            p.x,
            p.y,
            circ.x,
            circ.y,
            circ.r,
            dist
        );
    }

    #[test]
    fn test_circle_rect_no_intersection() {
        // Circle far from rectangle
        let circ = Circle {
            x: 500.0,
            y: 500.0,
            r: 10.0,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, 22.5, 17.5);
        assert!(points.is_empty());
    }

    #[test]
    fn test_circle_rect_inside_no_intersection() {
        // Circle entirely inside rectangle
        let circ = Circle {
            x: 0.0,
            y: 0.0,
            r: 5.0,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, 22.5, 17.5);
        assert!(points.is_empty());
    }

    #[test]
    fn test_circle_rect_crosses_right_edge() {
        // Circle centered to the right, crossing the right edge
        let circ = Circle {
            x: 30.0,
            y: 0.0,
            r: 10.0,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, 22.5, 17.5);
        assert!(!points.is_empty());
        for p in &points {
            assert_on_circle(*p, &circ);
            assert_on_rect_boundary(*p, 0.0, 0.0, 22.5, 17.5);
        }
    }

    #[test]
    fn test_circle_rect_large_circle_multiple_edges() {
        // Large circle centered outside, crossing multiple edges
        let circ = Circle {
            x: 50.0,
            y: 0.0,
            r: 50.0,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, 22.5, 17.5);
        assert!(
            points.len() >= 2,
            "expected at least 2 intersections, got {}",
            points.len()
        );
        for p in &points {
            assert_on_circle(*p, &circ);
            assert_on_rect_boundary(*p, 0.0, 0.0, 22.5, 17.5);
        }
    }

    #[test]
    fn test_circle_rect_centered_at_rect_center() {
        // Circle centered at rectangle center; r=25 is between
        // max(hw,hh)=22.5 and corner distance=28.5, so it crosses all 4 edges
        let circ = Circle {
            x: 0.0,
            y: 0.0,
            r: 25.0,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, 22.5, 17.5);
        assert_eq!(
            points.len(),
            8,
            "expected 8 intersections (2 per edge), got {}",
            points.len()
        );
        for p in &points {
            assert_on_circle(*p, &circ);
            assert_on_rect_boundary(*p, 0.0, 0.0, 22.5, 17.5);
        }
    }

    #[test]
    fn test_circle_rect_no_corner_duplicates() {
        // Circle passing through corner of rectangle should not duplicate
        let hw: f64 = 3.0;
        let hh: f64 = 4.0;
        let corner_dist = (hw * hw + hh * hh).sqrt();
        let circ = Circle {
            x: 0.0,
            y: 0.0,
            r: corner_dist,
        };
        let points = circle_rect_intersections(&circ, 0.0, 0.0, hw, hh);
        // Should have exactly 4 corners, no duplicates
        assert_eq!(
            points.len(),
            4,
            "expected 4 corner points, got {}",
            points.len()
        );
    }

    // --- intersect_element_straight with stock tests ---

    #[test]
    fn test_straight_connector_to_stock_from_left() {
        let stock = make_stock_ve(200.0, 100.0, "s", 2);

        // theta = 0 (pointing right toward stock)
        let end = intersect_element_straight(&stock, PI, &not_arrayed);
        // Should hit the left edge of the stock: x = 200 - 22.5 = 177.5
        assert!((end.x - 177.5).abs() < 1e-6, "x={}, expected 177.5", end.x);
        assert!((end.y - 100.0).abs() < 1e-6, "y={}, expected 100.0", end.y);
    }

    #[test]
    fn test_straight_connector_to_stock_from_above() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);

        // theta = -PI/2 (pointing up, so connector approaches from above)
        let end = intersect_element_straight(&stock, PI / 2.0, &not_arrayed);
        // Should hit the top edge of the stock: y = 200 - 17.5 = 182.5
        assert!((end.x - 200.0).abs() < 1e-6, "x={}, expected 200.0", end.x);
        assert!((end.y - 217.5).abs() < 1e-6, "y={}, expected 217.5", end.y);
    }

    #[test]
    fn test_straight_connector_to_stock_diagonal() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);
        let theta = deg_to_rad(225.0); // approaching from bottom-right

        let end = intersect_element_straight(&stock, theta, &not_arrayed);
        assert_on_rect_boundary(end, 200.0, 200.0, STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0);
    }

    #[test]
    fn test_straight_connector_to_aux_unchanged() {
        let aux = make_aux_ve(200.0, 100.0, "a", 1);
        let theta = 0.0;

        let end = intersect_element_straight(&aux, theta, &not_arrayed);
        // Should use circle formula with AUX_RADIUS
        assert!((end.x - (200.0 + AUX_RADIUS)).abs() < 1e-6);
        assert!((end.y - 100.0).abs() < 1e-6);
    }

    // --- intersect_element_arc with stock tests ---

    #[test]
    fn test_arc_connector_to_stock_on_boundary() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);
        // Arc circle that passes through the stock center
        let circ = Circle {
            x: 100.0,
            y: 100.0,
            r: (square(200.0 - 100.0) + square(200.0 - 100.0)).sqrt(),
        };

        let end = intersect_element_arc(&stock, &circ, false, &not_arrayed);
        assert_on_rect_boundary(end, 200.0, 200.0, STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0);
    }

    #[test]
    fn test_arc_connector_to_stock_on_arc_circle() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);
        let circ = Circle {
            x: 100.0,
            y: 100.0,
            r: (square(200.0 - 100.0) + square(200.0 - 100.0)).sqrt(),
        };

        let end = intersect_element_arc(&stock, &circ, false, &not_arrayed);
        assert_on_circle(end, &circ);
    }

    #[test]
    fn test_arc_connector_to_aux_unchanged() {
        let aux = make_aux_ve(200.0, 200.0, "a", 1);
        let circ = Circle {
            x: 100.0,
            y: 100.0,
            r: (square(200.0 - 100.0) + square(200.0 - 100.0)).sqrt(),
        };

        let end = intersect_element_arc(&aux, &circ, false, &not_arrayed);
        // Should still be on the circle (existing behavior)
        assert_on_circle(end, &circ);
    }

    #[test]
    fn test_arc_connector_to_stock_inv_flag_matters() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);
        let circ = Circle {
            x: 150.0,
            y: 50.0,
            r: 180.0,
        };

        let end_no_inv = intersect_element_arc(&stock, &circ, false, &not_arrayed);
        let end_inv = intersect_element_arc(&stock, &circ, true, &not_arrayed);

        // The two points should be different (different sides of the element)
        let dx = end_no_inv.x - end_inv.x;
        let dy = end_no_inv.y - end_inv.y;
        let dist = (dx * dx + dy * dy).sqrt();
        assert!(
            dist > 1.0,
            "inv flag should produce different points, got dist={}",
            dist
        );
    }

    #[test]
    fn test_arc_connector_to_stock_small_radius_inv_matters() {
        let stock = make_stock_ve(200.0, 200.0, "s", 2);
        // Small arc radius where r_approx/circ.r > pi/2 would cause tan()
        // to cross an asymptote (22.5 / 13 ≈ 1.73 > pi/2 ≈ 1.57)
        let circ = Circle {
            x: 190.0,
            y: 190.0,
            r: 13.0,
        };

        let end_no_inv = intersect_element_arc(&stock, &circ, false, &not_arrayed);
        let end_inv = intersect_element_arc(&stock, &circ, true, &not_arrayed);

        assert_on_rect_boundary(
            end_no_inv,
            200.0,
            200.0,
            STOCK_WIDTH / 2.0,
            STOCK_HEIGHT / 2.0,
        );
        assert_on_rect_boundary(end_inv, 200.0, 200.0, STOCK_WIDTH / 2.0, STOCK_HEIGHT / 2.0);
        assert_on_circle(end_no_inv, &circ);
        assert_on_circle(end_inv, &circ);

        let dx = end_no_inv.x - end_inv.x;
        let dy = end_no_inv.y - end_inv.y;
        let dist = (dx * dx + dy * dy).sqrt();
        assert!(
            dist > 1.0,
            "inv flag should select different points even with small arc radius, got dist={}",
            dist
        );
    }

    /// An arc leaves its source along its takeoff, whichever way its chord
    /// runs: over every takeoff and chord on a grid that holds the exact half
    /// circles (a takeoff square to its chord), leaving out only the straight
    /// links and the takeoffs so near backward that no circle holds both ends.
    #[test]
    fn an_arc_leaves_along_its_takeoff() {
        let mut half_circles = 0;
        for chord in (0..360).step_by(15) {
            let (sin, cos) = deg_to_rad(chord as f64).sin_cos();
            // On whole coordinates, as a chord along an axis is drawn.
            let (x, y) = ((120.0 * cos).round(), (120.0 * sin).round());
            let from = make_aux_ve(300.0, 300.0, "a", 1);
            let to = make_aux_ve(300.0 + x, 300.0 + y, "b", 2);
            for takeoff in (-180..180).step_by(5) {
                let mut bow = (takeoff as f64 - rad_to_deg(y.atan2(x))) % 360.0;
                if bow > 180.0 {
                    bow -= 360.0;
                } else if bow <= -180.0 {
                    bow += 360.0;
                }
                if bow.abs() < STRAIGHT_LINE_MAX || bow.abs() > 150.0 {
                    continue;
                }
                half_circles += usize::from(bow.abs() == 90.0);
                let link = view_element::Link {
                    uid: 10,
                    from_uid: 1,
                    to_uid: 2,
                    shape: LinkShape::Arc(takeoff as f64),
                    polarity: None,
                };
                let pts = connector_polyline(&link, &from, &to, &not_arrayed, 64);
                assert!(
                    pts.len() > 2,
                    "chord {chord}, takeoff {takeoff}: an arc is drawn"
                );
                let (dx, dy) = (pts[1].x - pts[0].x, pts[1].y - pts[0].y);
                let (sin, cos) = deg_to_rad(takeoff as f64).sin_cos();
                let along = (dx * cos + dy * sin) / (dx * dx + dy * dy).sqrt();
                assert!(
                    along > 0.99,
                    "chord {chord}, takeoff {takeoff}: leaves {dx},{dy}"
                );
                let end = pts[pts.len() - 1];
                assert!((end.x - 300.0 - x).abs() < 1e-6 && (end.y - 300.0 - y).abs() < 1e-6);
            }
        }
        assert!(half_circles > 0);
    }

    /// The box of an arc is the box of its drawn curve, whichever way its chord
    /// and its takeoff run; a straight link has none.
    #[test]
    fn an_arcs_bounds_are_its_curves() {
        for chord in (0..360).step_by(15) {
            let (sin, cos) = deg_to_rad(chord as f64).sin_cos();
            let from = make_aux_ve(300.0, 300.0, "a", 1);
            let to = make_aux_ve(300.0 + 120.0 * cos, 300.0 + 120.0 * sin, "b", 2);
            for bow in (-150..=150).step_by(10) {
                let mut takeoff = (chord + bow) as f64;
                if takeoff > 180.0 {
                    takeoff -= 360.0;
                }
                let link = view_element::Link {
                    uid: 10,
                    from_uid: 1,
                    to_uid: 2,
                    shape: LinkShape::Arc(takeoff),
                    polarity: None,
                };
                let bounds = connector_bounds(&link, &from, &to, &not_arrayed);
                if is_straight_line(&link, &from, &to, &not_arrayed) {
                    assert_eq!(bounds, None);
                    continue;
                }
                let b = bounds.expect("an arc has bounds");
                let pts = connector_polyline(&link, &from, &to, &not_arrayed, 720);
                let least =
                    |of: fn(&Point) -> f64| pts.iter().map(of).fold(f64::INFINITY, f64::min);
                let most =
                    |of: fn(&Point) -> f64| pts.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
                for (ours, curve) in [
                    (b.left, least(|p| p.x)),
                    (b.right, most(|p| p.x)),
                    (b.top, least(|p| p.y)),
                    (b.bottom, most(|p| p.y)),
                ] {
                    assert!(
                        (ours - curve).abs() < 0.01,
                        "chord {chord}, bow {bow}: {ours} for {curve}"
                    );
                }
            }
        }
        // A link between things that draw nowhere is not drawn.
        let multi = view_element::Link {
            uid: 10,
            from_uid: 1,
            to_uid: 2,
            shape: LinkShape::MultiPoint(Vec::new()),
            polarity: None,
        };
        let (a, b) = (
            make_aux_ve(0.0, 0.0, "a", 1),
            make_aux_ve(90.0, 0.0, "b", 2),
        );
        assert_eq!(connector_bounds(&multi, &a, &b, &not_arrayed), None);
    }
}
