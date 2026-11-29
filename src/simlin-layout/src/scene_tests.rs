// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::HashMap as Map;

use simlin_diagram::connector::connector_polyline;
use simlin_diagram::label::{LabelProps, label_bounds};

use super::*;
use crate::compose::write_back;
use crate::test_support::*;

/// A link's polyline is the curve the renderer draws, apart from where the
/// renderer stops it short at the two shapes: every point of the drawn curve is
/// on it. Over every link of views that between them draw straight links, arcs
/// both ways, and links at arrayed variables, aliases and modules.
#[test]
fn a_link_is_the_curve_the_renderer_draws() {
    let (mut straight, mut arcs, mut at_arrayed, mut at_alias) = (0, 0, 0, 0);
    for rel in DRAWN {
        let project = load(rel);
        let view = shipped(&project);
        let is_arrayed = arrayed(&project);
        let scene = Scene::from_elements(&view.elements, &is_arrayed);
        let by_uid: Map<i32, &ViewElement> =
            view.elements.iter().map(|e| (e.get_uid(), e)).collect();
        for e in &view.elements {
            let ViewElement::Link(l) = e else { continue };
            let Some(link) = scene.links.iter().find(|k| k.uid == l.uid) else {
                assert!(
                    matches!(l.shape, LinkShape::MultiPoint(_)) || l.from_uid == l.to_uid,
                    "{rel}: only what the renderer does not draw is left out"
                );
                continue;
            };
            let (from, to) = (by_uid[&l.from_uid], by_uid[&l.to_uid]);
            for p in connector_polyline(l, from, to, &is_arrayed, 24) {
                let off = link
                    .points()
                    .windows(2)
                    .map(|w| {
                        let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
                        let t = ((p.x - w[0].x) * dx + (p.y - w[0].y) * dy)
                            / (dx * dx + dy * dy).max(1e-9);
                        let t = t.clamp(0.0, 1.0);
                        dist(w[0].x + t * dx - p.x, w[0].y + t * dy - p.y)
                    })
                    .fold(f64::INFINITY, f64::min);
                // Between its sample points the polyline cuts the arc's corner.
                assert!(off < 2.5, "{rel}: link {} is {off} off at {p:?}", l.uid);
            }
            if link.is_straight() {
                straight += 1;
            } else {
                arcs += 1;
            }
            at_arrayed += usize::from(scene.info[link.from].arrayed || scene.info[link.to].arrayed);
            at_alias += usize::from(scene.info[link.from].kind == Kind::Alias);
        }
    }
    assert!(straight > 0 && arcs > 0 && at_arrayed > 0 && at_alias > 0);
}

/// A name's box is where the renderer draws it, on every side: against the same
/// edge of the shape, centered on the same axis, with the same height. (How wide
/// it is the renderer estimates at a fixed width a character, which no drawn
/// name has.)
#[test]
fn a_name_is_where_the_renderer_draws_it() {
    let name = "births per\\nthousand";
    for side in [
        LabelSide::Bottom,
        LabelSide::Top,
        LabelSide::Left,
        LabelSide::Right,
        LabelSide::Center,
    ] {
        let ViewElement::Aux(mut a) = aux_at(1, name, 200.0, 100.0) else {
            unreachable!()
        };
        a.label_side = side;
        let scene = Scene::from_elements(&[ViewElement::Aux(a)], &|_| false);
        let ours = scene.nodes[0].label.expect("a name");
        let drawn = label_bounds(&LabelProps::new(
            200.0,
            100.0,
            side,
            display_name(name).to_string(),
        ));
        let middle = |r: &Rect| (r.top + r.bottom) / 2.0;
        match side {
            LabelSide::Bottom => assert!((ours.top - drawn.top).abs() <= 4.0, "{side:?}"),
            LabelSide::Top => assert!((ours.bottom - drawn.bottom).abs() <= 4.0, "{side:?}"),
            LabelSide::Left => assert!((ours.right - drawn.right).abs() <= 4.0, "{side:?}"),
            LabelSide::Right => assert!((ours.left - drawn.left).abs() <= 4.0, "{side:?}"),
            LabelSide::Center => assert_eq!(ours.top, drawn.top, "{side:?}"),
        }
        assert!((middle(&ours) - middle(&drawn)).abs() <= 4.0, "{side:?}");
        assert_eq!(ours.bottom - ours.top, drawn.bottom - drawn.top, "{side:?}");
    }
}

/// Reading a view and writing it back changes nothing: a scene holds everything
/// about the elements it may write.
#[test]
fn a_view_read_and_written_back_is_itself() {
    for rel in DRAWN {
        let project = load(rel);
        let view = shipped(&project);
        let scene = Scene::from_elements(&view.elements, &arrayed(&project));
        let mut elements = view.elements.to_vec();
        write_back(&scene, &[], &mut elements, |_| true);
        for (was, is) in view.elements.iter().zip(&elements) {
            match (was, is) {
                (ViewElement::Link(a), ViewElement::Link(b)) => match (&a.shape, &b.shape) {
                    (LinkShape::Arc(x), LinkShape::Arc(y)) => {
                        assert!(wrap_degrees(x - y).abs() < 1e-6, "{rel}: {x} and {y}")
                    }
                    // An arc within the renderer's tolerance is a straight line.
                    (LinkShape::Arc(_), LinkShape::Straight) => {}
                    (x, y) => assert_eq!(x, y, "{rel}"),
                },
                (was, is) => assert_eq!(was, is, "{rel}"),
            }
        }
    }
}

fn births() -> Vec<ViewElement> {
    vec![
        stock_at(1, "population", 300.0, 100.0),
        flow_at(
            2,
            "births",
            (200.0, 100.0),
            &[(120.0, 100.0), (277.5, 100.0)],
            [3, 1],
        ),
        cloud_at(3, 2, 120.0, 100.0),
        aux_at(4, "birth rate", 200.0, 200.0),
        aux_at(5, "crowding", 300.0, 200.0),
        link(6, 4, 2, LinkShape::Straight),
        link(7, 1, 2, LinkShape::Arc(-135.0)),
        link(8, 1, 5, LinkShape::Straight),
        link(9, 5, 4, LinkShape::Straight),
    ]
}

/// The loops a diagram shows are the cycles its links and pipes close, each
/// once, and an auxiliary on none of them is on none.
#[test]
fn loops_run_along_links_and_pipes() {
    let scene = Scene::from_elements(&births(), &|_| false);
    let valve = scene.by_uid[&2];
    let at = |uid: i32| {
        LoopStep::Link(
            scene
                .links
                .iter()
                .position(|l| l.uid == uid)
                .expect("a link"),
        )
    };
    let mut loops: Vec<BTreeSet<LoopStep>> = scene
        .loops
        .iter()
        .map(|l| l.iter().copied().collect())
        .collect();
    loops.sort();
    let pipe = LoopStep::Pipe(valve, 1);
    let mut expected = vec![
        BTreeSet::from([at(7), pipe]),
        BTreeSet::from([at(6), at(8), at(9), pipe]),
    ];
    expected.sort();
    assert_eq!(loops, expected);
    let on_loop = |uid: i32| {
        let LoopStep::Link(k) = at(uid) else {
            unreachable!()
        };
        scene.link_loops[k].len()
    };
    assert_eq!([6, 7, 8, 9].map(on_loop), [1, 1, 1, 1]);
    assert_eq!(scene.node_loops[valve].len(), 2);
}

/// What draws nothing is left out, and nothing else fails for it: groups,
/// links with a missing end or both ends the same, and flows attached to
/// nothing.
#[test]
fn elements_that_draw_nothing_are_left_out() {
    let mut elements = births();
    elements.retain(|e| e.get_uid() != 1);
    elements.push(link(10, 4, 4, LinkShape::Straight));
    elements.push(link(11, 4, 99, LinkShape::Straight));
    elements.push(link(12, 4, 5, LinkShape::MultiPoint(Vec::new())));
    elements.push(alias_at(13, 77, 0.0, 0.0));
    elements.push(ViewElement::Group(
        simlin_base::datamodel::view_element::Group {
            uid: 14,
            name: "sector".to_string(),
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            is_mdl_view_marker: false,
        },
    ));
    let scene = Scene::from_elements(&elements, &|_| false);
    let uids: BTreeSet<i32> = scene.links.iter().map(|l| l.uid).collect();
    assert_eq!(uids, BTreeSet::from([6, 9]));
    assert!(!scene.by_uid.contains_key(&14));
    assert_eq!(scene.info[scene.by_uid[&2]].ends[1], None);
    assert!(
        scene.nodes[scene.by_uid[&13]].label.is_none(),
        "a ghost of nothing has no name"
    );
    assert!(scene.loops.is_empty());
}

/// A ghost draws the name of its source, broken into lines as it is there.
#[test]
fn a_ghost_is_named_as_its_source() {
    let mut elements = births();
    elements.push(alias_at(20, 4, 500.0, 200.0));
    let mut scene = Scene::from_elements(&elements, &|_| false);
    let (source, ghost) = (scene.by_uid[&4], scene.by_uid[&20]);
    assert_eq!(scene.aliases[source], [ghost]);
    scene.info[source]
        .labels
        .push(LabelVariant::new("birth\\nrate"));
    scene.nodes[source].wrap = 1;
    scene.refresh_all();
    let size = |i: usize| {
        let r = scene.nodes[i].label.expect("a name");
        (r.right - r.left, r.bottom - r.top)
    };
    assert_eq!(size(source), size(ghost));
    assert_eq!(size(ghost).1, 2.0 * LABEL_LINE);
}
