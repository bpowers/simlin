// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use simlin_base::datamodel::ViewElement;
use simlin_diagram::flow_geometry::flow_invariant_violations;

use super::*;
use crate::compose::write_back;
use crate::test_support::*;

/// Two stocks `(dx, dy)` apart, and a flow from the first to the second.
fn pair(dx: f64, dy: f64) -> Vec<ViewElement> {
    vec![
        stock_at(1, "a", 500.0, 500.0),
        stock_at(2, "b", 500.0 + dx, 500.0 + dy),
        flow_at(
            3,
            "f",
            (500.0, 500.0),
            &[(500.0, 500.0), (500.0 + dx, 500.0 + dy)],
            [1, 2],
        ),
    ]
}

/// Every pipe a route gives is one the editor would draw: attached to the faces
/// it names clear of their corners, every segment along an axis and long
/// enough, its valve on it. For every pair of faces, every pair of places along
/// them, and several crossbars and valves, over stocks in every direction from
/// each other: near and far, in line and a little out of it.
#[test]
fn every_route_draws_a_sound_pipe() {
    let offsets = [
        -260.0, -110.0, -48.0, -20.0, -3.0, 0.0, 2.0, 8.0, 14.0, 25.0, 60.0, 110.0, 260.0,
    ];
    let mut drawn = 0;
    let mut unsound: Vec<String> = Vec::new();
    for dx in offsets {
        for dy in offsets {
            if f64::abs(dx) < 60.0 && f64::abs(dy) < 60.0 {
                continue;
            }
            let mut elements = pair(dx, dy);
            let mut scene = Scene::from_elements(&elements, &|_| false);
            let (a, b, valve) = (scene.by_uid[&1], scene.by_uid[&2], scene.by_uid[&3]);
            let anchors = |stock: usize| {
                FACES.into_iter().flat_map(move |face| {
                    face.slots()
                        .into_iter()
                        .map(move |off| Anchor { stock, face, off })
                })
            };
            for from in anchors(a) {
                for to in anchors(b) {
                    for (mid, t) in [(0.15, 0.2), (0.5, 0.5), (0.95, 0.8)] {
                        let mut flow = Flow {
                            valve,
                            clouds: [None, None],
                            route: Route::Between {
                                from,
                                to,
                                mid,
                                valve: t,
                            },
                        };
                        place_flow(&mut scene, &mut flow);
                        write_back(&scene, &[flow], &mut elements, |_| true);
                        drawn += 1;
                        if let Some(v) = flow_invariant_violations(&elements).first() {
                            unsound.push(format!(
                                "{dx},{dy} {from:?} to {to:?} mid {mid} valve {t}: {v}: {:?}",
                                scene.nodes[valve].pipe
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(drawn > 40_000, "{drawn}");
    assert!(
        unsound.is_empty(),
        "{} of {drawn}, the first of them {}",
        unsound.len(),
        unsound[0]
    );
}

/// The same for pipes to and from clouds.
#[test]
fn every_side_flow_draws_a_sound_pipe() {
    for outflow in [true, false] {
        let ends = if outflow { [1, 3] } else { [3, 1] };
        let mut elements = vec![
            stock_at(1, "a", 500.0, 500.0),
            flow_at(
                2,
                "f",
                (500.0, 500.0),
                &[(500.0, 500.0), (600.0, 500.0)],
                ends,
            ),
            cloud_at(3, 2, 600.0, 500.0),
        ];
        let mut scene = Scene::from_elements(&elements, &|_| false);
        let cloud = Some(scene.by_uid[&3]);
        for face in FACES {
            for off in face.slots() {
                for (reach, t) in [(84.0, 0.3), (118.0, 0.5), (230.0, 0.7)] {
                    let mut flow = Flow {
                        valve: scene.by_uid[&2],
                        clouds: if outflow {
                            [None, cloud]
                        } else {
                            [cloud, None]
                        },
                        route: Route::Cloud {
                            stock: Anchor {
                                stock: scene.by_uid[&1],
                                face,
                                off,
                            },
                            reach,
                            valve: t,
                            outflow,
                        },
                    };
                    place_flow(&mut scene, &mut flow);
                    write_back(&scene, &[flow], &mut elements, |_| true);
                    assert_eq!(
                        flow_invariant_violations(&elements),
                        Vec::<String>::new(),
                        "{face:?}+{off} reach {reach} valve {t}"
                    );
                }
            }
        }
    }
}

/// A drawn chain runs left to right on one row, pitched evenly, whichever order
/// its stocks are listed in.
#[test]
fn a_chain_runs_left_to_right() {
    for order in [[1, 2, 3], [3, 1, 2], [2, 3, 1]] {
        let mut elements: Vec<ViewElement> = order
            .iter()
            .map(|&uid| stock_at(uid, &format!("s{uid}"), 0.0, 0.0))
            .collect();
        for (uid, ends) in [(4, [1, 2]), (5, [2, 3])] {
            elements.push(flow_at(
                uid,
                "f",
                (0.0, 0.0),
                &[(0.0, 0.0), (1.0, 0.0)],
                ends,
            ));
        }
        let mut scene = Scene::from_elements(&elements, &|_| false);
        let flows = draw_chains(&mut scene, 1);
        assert_eq!(chains(&scene).len(), 1);
        assert_eq!(flows.len(), 2);
        let at = |uid: i32| scene.nodes[scene.by_uid[&uid]].c;
        for uid in [2, 3] {
            assert_eq!(at(uid).y, at(1).y, "{order:?}");
            assert_eq!(at(uid).x - at(uid - 1).x, STOCK_PITCH_X, "{order:?}");
        }
        for uid in [4, 5] {
            assert_eq!(scene.nodes[scene.by_uid[&uid]].pipe.len(), 2, "{order:?}");
        }
    }
}

/// Stocks a chain branches to never share a spot, and flows that share a face
/// never share a place on it.
#[test]
fn branches_and_shared_faces_are_kept_apart() {
    // One stock out to four, each also in from a cloud.
    let mut elements: Vec<ViewElement> = (1..=5).map(|uid| stock_at(uid, "s", 0.0, 0.0)).collect();
    for k in 2..=5 {
        elements.push(flow_at(
            k + 10,
            "f",
            (0.0, 0.0),
            &[(0.0, 0.0), (1.0, 0.0)],
            [1, k],
        ));
        elements.push(flow_at(
            k + 20,
            "g",
            (0.0, 0.0),
            &[(0.0, 0.0), (1.0, 0.0)],
            [k + 30, k],
        ));
        elements.push(cloud_at(k + 30, k + 20, 0.0, 0.0));
    }
    let mut scene = Scene::from_elements(&elements, &|_| false);
    let flows = draw_chains(&mut scene, 1);
    write_back(&scene, &flows, &mut elements, |_| true);
    assert_eq!(flow_invariant_violations(&elements), Vec::<String>::new());
    let stocks: Vec<Point> = (1..=5)
        .map(|uid| scene.nodes[scene.by_uid[&uid]].c)
        .collect();
    for (k, a) in stocks.iter().enumerate() {
        for b in &stocks[k + 1..] {
            assert!((a.x - b.x).abs() >= 90.0 || (a.y - b.y).abs() >= 70.0);
        }
    }
    let mut ends: Vec<Point> = Vec::new();
    for e in &elements {
        if let ViewElement::Flow(f) = e {
            for p in [&f.points[0], &f.points[f.points.len() - 1]] {
                if p.attached_to_uid.is_some_and(|uid| uid <= 5) {
                    ends.push(pt(p.x, p.y));
                }
            }
        }
    }
    for (k, a) in ends.iter().enumerate() {
        for b in &ends[k + 1..] {
            assert!((a.x - b.x).hypot(a.y - b.y) >= 8.0, "{a:?} and {b:?}");
        }
    }
}

/// A flow from a stock back to itself runs out of one face and around into
/// another.
#[test]
fn a_flow_from_a_stock_to_itself_runs_around_a_corner() {
    let mut elements = vec![
        stock_at(1, "a", 500.0, 500.0),
        flow_at(
            2,
            "f",
            (500.0, 500.0),
            &[(500.0, 500.0), (500.0, 500.0)],
            [1, 1],
        ),
    ];
    let mut scene = Scene::from_elements(&elements, &|_| false);
    let flows = draw_chains(&mut scene, 1);
    write_back(&scene, &flows, &mut elements, |_| true);
    assert_eq!(flow_invariant_violations(&elements), Vec::<String>::new());
}
