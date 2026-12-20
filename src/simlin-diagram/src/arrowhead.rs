// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use crate::common::{Point, escape_xml_attr, svg_number};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrowheadType {
    Flow,
    Connector,
}

/// The SVG large-arc flag of the arc that bows an arrowhead's back edge.
pub(crate) const ARROWHEAD_BACK_LARGE_ARC: bool = false;
/// The SVG sweep flag of the arc that bows an arrowhead's back edge.
pub(crate) const ARROWHEAD_BACK_SWEEP: bool = true;

/// An arrowhead's outline before its rotation: a point at `tip`, and a back
/// edge from `back_start` to `back_end` bowed by an arc of radius
/// `back_radius`, drawn with [`ARROWHEAD_BACK_LARGE_ARC`] and
/// [`ARROWHEAD_BACK_SWEEP`]. The drawing turns the whole outline
/// `rotation_deg` degrees about the tip, as SVG `rotate(deg, tip)` does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowheadGeometry {
    pub tip: Point,
    pub back_start: Point,
    pub back_end: Point,
    pub back_radius: f64,
    pub rotation_deg: f64,
}

/// The arrowhead of `size` drawn at `(x, y)` pointing `angle` degrees.
pub(crate) fn arrowhead_geometry(x: f64, y: f64, angle: f64, size: f64) -> ArrowheadGeometry {
    let r = size;
    ArrowheadGeometry {
        tip: Point { x, y },
        back_start: Point {
            x: x - r,
            y: y + r / 2.0,
        },
        back_end: Point {
            x: x - r,
            y: y - r / 2.0,
        },
        back_radius: r * 3.0,
        rotation_deg: angle,
    }
}

pub(crate) fn render_arrowhead_geometry(g: &ArrowheadGeometry, typ: ArrowheadType) -> String {
    let path = format!(
        "M{},{}L{},{}A{},{} 0 {},{} {},{}z",
        svg_number(g.tip.x),
        svg_number(g.tip.y),
        svg_number(g.back_start.x),
        svg_number(g.back_start.y),
        svg_number(g.back_radius),
        svg_number(g.back_radius),
        ARROWHEAD_BACK_LARGE_ARC as u8,
        ARROWHEAD_BACK_SWEEP as u8,
        svg_number(g.back_end.x),
        svg_number(g.back_end.y)
    );

    let path_class = match typ {
        ArrowheadType::Flow => "simlin-arrowhead-flow",
        ArrowheadType::Connector => "simlin-arrowhead-link",
    };

    let transform = format!(
        "rotate({},{},{})",
        svg_number(g.rotation_deg),
        svg_number(g.tip.x),
        svg_number(g.tip.y)
    );

    format!(
        "<path d=\"{}\" class=\"{}\" transform=\"{}\"></path>",
        escape_xml_attr(&path),
        path_class,
        escape_xml_attr(&transform)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_arrowhead_flow() {
        let svg = render_arrowhead_geometry(
            &arrowhead_geometry(100.0, 200.0, 0.0, 8.0),
            ArrowheadType::Flow,
        );
        assert!(svg.contains("simlin-arrowhead-flow"));
        assert!(svg.contains("rotate(0,100,200)"));
    }

    #[test]
    fn test_render_arrowhead_connector() {
        let svg = render_arrowhead_geometry(
            &arrowhead_geometry(50.0, 60.0, 90.0, 6.0),
            ArrowheadType::Connector,
        );
        assert!(svg.contains("simlin-arrowhead-link"));
        assert!(svg.contains("rotate(90,50,60)"));
    }

    #[test]
    fn the_printed_arrowhead_is_its_geometry() {
        let g = arrowhead_geometry(10.0, 20.0, 45.0, 6.0);
        assert_eq!(g.tip, Point { x: 10.0, y: 20.0 });
        assert_eq!(g.back_start, Point { x: 4.0, y: 23.0 });
        assert_eq!(g.back_end, Point { x: 4.0, y: 17.0 });
        assert_eq!(g.back_radius, 18.0);
        let svg = render_arrowhead_geometry(&g, ArrowheadType::Connector);
        assert!(svg.contains("d=\"M10,20L4,23A18,18 0 0,1 4,17z\""));
        assert!(svg.contains("rotate(45,10,20)"));
    }
}
