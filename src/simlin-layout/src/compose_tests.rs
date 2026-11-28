// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use super::*;
use crate::cost::{Term, view_cost};
use crate::test_support::*;
use crate::{LayoutConfig, LayoutSearch, generate_layout_with_config};
use simlin_base::common::canonicalize;
use simlin_base::datamodel::view_element::LabelSide;
use simlin_base::datamodel::{self, StockFlow};
use simlin_diagram::flow_geometry::flow_invariant_violations;

const MARGIN: f64 = 40.0;

/// A brief race: what any diagram is composed by, at a fraction of the search.
fn brief() -> Race {
    Race {
        starts: 2,
        rounds: vec![(SKETCH, 1)],
    }
}

fn composed(
    elements: &[ViewElement],
    is_arrayed: &(dyn Fn(&str) -> bool + Sync),
    seed: u64,
) -> (Vec<ViewElement>, Option<Rect>) {
    let mut out = elements.to_vec();
    let page = compose(&mut out, is_arrayed, &brief(), seed, MARGIN);
    (out, page)
}

/// The elements a whole layout of a model composes: what its shipped view
/// draws, with every ghost undone.
fn undrawn(rel: &str) -> (datamodel::Project, Vec<ViewElement>) {
    let project = load(rel);
    let sources: HashMap<i32, i32> = shipped(&project)
        .elements
        .iter()
        .filter_map(|e| match e {
            ViewElement::Alias(a) => Some((a.uid, a.alias_of_uid)),
            _ => None,
        })
        .collect();
    let source = |uid: i32| sources.get(&uid).copied().unwrap_or(uid);
    let elements = shipped(&project)
        .elements
        .iter()
        .filter(|e| !matches!(e, ViewElement::Alias(_) | ViewElement::Group(_)))
        .cloned()
        .map(|mut e| {
            if let ViewElement::Link(l) = &mut e {
                (l.from_uid, l.to_uid) = (source(l.from_uid), source(l.to_uid));
            }
            e
        })
        .collect();
    (project, elements)
}

fn as_view(elements: &[ViewElement]) -> StockFlow {
    StockFlow {
        name: None,
        elements: elements.to_vec().into(),
        view_box: Default::default(),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    }
}

/// What every composed diagram keeps, whatever the model: each element once, in
/// its order; the ends of every link and flow; every name, broken only where
/// its words are; sound pipes; and a page that starts at the margin and holds
/// everything drawn.
#[test]
fn a_composed_diagram_keeps_what_it_draws() {
    for rel in DRAWN {
        let (project, elements) = undrawn(rel);
        let is_arrayed = arrayed(&project);
        let (out, page) = composed(&elements, &is_arrayed, 1);
        let uids = |es: &[ViewElement]| -> Vec<i32> { es.iter().map(|e| e.get_uid()).collect() };
        assert_eq!(uids(&out[..elements.len()]), uids(&elements), "{rel}");
        assert!(
            out[elements.len()..]
                .iter()
                .all(|e| matches!(e, ViewElement::Alias(_))),
            "{rel}: only ghosts are added"
        );
        let source: HashMap<i32, i32> = out
            .iter()
            .filter_map(|e| match e {
                ViewElement::Alias(a) => Some((a.uid, a.alias_of_uid)),
                _ => None,
            })
            .collect();
        for (was, is) in elements.iter().zip(&out) {
            match (was, is) {
                (ViewElement::Link(a), ViewElement::Link(b)) => {
                    let from = source.get(&b.from_uid).copied().unwrap_or(b.from_uid);
                    assert_eq!((a.from_uid, a.to_uid), (from, b.to_uid), "{rel}");
                }
                (ViewElement::Flow(a), ViewElement::Flow(b)) => {
                    let ends = |f: &simlin_base::datamodel::view_element::Flow| {
                        let last = f.points.len() - 1;
                        [0, last].map(|k| f.points[k].attached_to_uid)
                    };
                    assert_eq!(ends(a), ends(b), "{rel}");
                }
                _ => {}
            }
            let ident = |e: &ViewElement| e.get_name().map(|n| canonicalize(n).into_owned());
            assert_eq!(ident(was), ident(is), "{rel}");
        }
        assert_eq!(
            flow_invariant_violations(&out),
            Vec::<String>::new(),
            "{rel}"
        );
        let scene = Scene::from_elements(&out, &is_arrayed);
        let drawn = scene.page().expect("something is drawn");
        let page = page.expect("a page");
        for (a, b) in [
            (drawn.left, page.left),
            (drawn.top, page.top),
            (drawn.right, page.right),
            (drawn.bottom, page.bottom),
        ] {
            assert!((a - b).abs() < 1.0, "{rel}: {drawn:?} on {page:?}");
        }
        assert!((page.left - MARGIN).abs() <= 0.5 && (page.top - MARGIN).abs() <= 0.5);
    }
}

/// One seed, one diagram, however many threads drew it.
#[test]
fn a_diagram_is_decided_by_its_seed() {
    let (project, elements) = undrawn(DRAWN[0]);
    let is_arrayed = arrayed(&project);
    let one = |threads: usize, seed: u64| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("a thread pool")
            .install(|| composed(&elements, &is_arrayed, seed).0)
    };
    assert!(one(1, 4) == one(3, 4));
    assert!(one(1, 4) != one(1, 5));
}

/// The two searches differ in how hard they look, not in what they promise, and
/// looking harder finds better: over several diagrams, since any one quick
/// search may be lucky.
#[test]
fn a_thorough_search_finds_better_than_a_quick_one() {
    let total = |search: LayoutSearch| -> f64 {
        DRAWN[..2]
            .iter()
            .map(|rel| {
                let project = load(rel);
                let is_arrayed = arrayed(&project);
                (0..3)
                    .map(|seed| {
                        let config = LayoutConfig { seed, search };
                        let view = generate_layout_with_config(&project, MODEL, &config, None)
                            .expect("a layout");
                        view_cost(&view, &is_arrayed).total()
                    })
                    .sum::<f64>()
            })
            .sum()
    };
    assert!(total(LayoutSearch::Thorough) < total(LayoutSearch::Quick));
}

/// Nothing at all, and nothing but what draws alone.
#[test]
fn a_diagram_may_hold_next_to_nothing() {
    let (out, page) = composed(&[], &|_| false, 1);
    assert!(out.is_empty() && page.is_none());
    let (out, page) = composed(&[aux_at(1, "alone", 900.0, -300.0)], &|_| false, 1);
    let ViewElement::Aux(a) = &out[0] else {
        unreachable!()
    };
    assert!(page.is_some() && a.x > 0.0 && a.y > 0.0);
}

/// Parts that share no link never overlap, and are set out on a page of
/// moderate proportions: from one to many, all alike or one far larger.
#[test]
fn parts_are_packed_apart() {
    let part = |w: f64, h: f64, margin: f64| Footprint {
        boxes: vec![Rect {
            left: -w / 2.0,
            right: w / 2.0,
            top: 10.0,
            bottom: 10.0 + h,
        }],
        margin,
    };
    let sets: Vec<Vec<Footprint>> = vec![
        vec![],
        vec![part(50.0, 30.0, PART_MARGIN)],
        (0..12).map(|_| part(60.0, 40.0, PART_MARGIN)).collect(),
        std::iter::once(part(800.0, 500.0, CHAIN_MARGIN))
            .chain((0..9).map(|k| part(40.0 + 10.0 * k as f64, 34.0, PART_MARGIN)))
            .collect(),
        (0..6)
            .map(|k| part(300.0, 120.0 + 40.0 * k as f64, CHAIN_MARGIN))
            .collect(),
        // An L: the corner it leaves open is as good a place as any.
        vec![
            Footprint {
                boxes: vec![
                    Rect {
                        left: 0.0,
                        right: 100.0,
                        top: 0.0,
                        bottom: 600.0,
                    },
                    Rect {
                        left: 0.0,
                        right: 900.0,
                        top: 500.0,
                        bottom: 600.0,
                    },
                ],
                margin: CHAIN_MARGIN,
            },
            part(300.0, 200.0, PART_MARGIN),
        ],
    ];
    for parts in sets {
        let shifts = pack(&parts);
        let placed: Vec<Vec<Rect>> = parts
            .iter()
            .zip(&shifts)
            .map(|(p, by)| p.boxes.iter().map(|b| moved(b, by.x, by.y)).collect())
            .collect();
        for (k, a) in placed.iter().enumerate() {
            for (m, b) in placed.iter().enumerate().skip(k + 1) {
                let apart = parts[k].margin.max(parts[m].margin);
                for ra in a {
                    for rb in b {
                        assert!(
                            !super::super::scene::within(ra, rb, apart - 1.0),
                            "{ra:?} and {rb:?}"
                        );
                    }
                }
            }
        }
        if let Some(page) = placed.iter().flatten().copied().reduce(union)
            && placed.len() > 2
        {
            let shape = (page.right - page.left) / (page.bottom - page.top);
            assert!(
                (0.7..4.0).contains(&shape),
                "a page {shape} as wide as high"
            );
        }
    }
}

/// The corner an L-shaped part leaves open is used.
#[test]
fn parts_fill_the_corners_others_leave() {
    let l = Footprint {
        boxes: vec![
            Rect {
                left: 0.0,
                right: 100.0,
                top: 0.0,
                bottom: 600.0,
            },
            Rect {
                left: 0.0,
                right: 900.0,
                top: 500.0,
                bottom: 600.0,
            },
        ],
        margin: CHAIN_MARGIN,
    };
    let small = Footprint {
        boxes: vec![Rect {
            left: 0.0,
            right: 200.0,
            top: 0.0,
            bottom: 100.0,
        }],
        margin: PART_MARGIN,
    };
    let shifts = pack(&[l, small]);
    let (dx, dy) = (shifts[1].x - shifts[0].x, shifts[1].y - shifts[0].y);
    assert!(
        dx > 100.0 && dx < 700.0 && (0.0..400.0).contains(&dy),
        "{dx},{dy}"
    );
}

/// A name's place and lines may be chosen anew in a diagram from elsewhere, and
/// nothing else of it moves.
#[test]
fn placing_names_moves_nothing_else() {
    for rel in DRAWN {
        let project = load(rel);
        let view = shipped(&project);
        let is_arrayed = arrayed(&project);
        let named = with_names_placed(&view, &is_arrayed);
        assert!(
            view_cost(&named, &is_arrayed).total() <= view_cost(&view, &is_arrayed).total() + 1e-9,
            "{rel}: the names are placed no worse"
        );
        let bare = |view: &StockFlow| -> Vec<ViewElement> {
            let nowhere = || (String::new(), LabelSide::Center);
            view.elements
                .iter()
                .cloned()
                .map(|mut e| {
                    match &mut e {
                        ViewElement::Aux(v) => (v.name, v.label_side) = nowhere(),
                        ViewElement::Stock(v) => (v.name, v.label_side) = nowhere(),
                        ViewElement::Flow(v) => (v.name, v.label_side) = nowhere(),
                        ViewElement::Module(v) => (v.name, v.label_side) = nowhere(),
                        ViewElement::Alias(v) => v.label_side = LabelSide::Center,
                        ViewElement::Link(v) => {
                            v.shape = match v.shape {
                                // To the last bit, through the chord and back.
                                LinkShape::Arc(a) => LinkShape::Arc((a * 1e6).round() / 1e6),
                                ref other => other.clone(),
                            }
                        }
                        ViewElement::Cloud(_) | ViewElement::Group(_) => {}
                    }
                    e
                })
                .collect()
        };
        let (a, b) = (bare(&view), bare(&named));
        for (a, b) in a.iter().zip(&b) {
            if let (ViewElement::Link(x), ViewElement::Link(y)) = (a, b)
                && x.shape != y.shape
            {
                // An arc within the renderer's tolerance is a straight line.
                assert_eq!(y.shape, LinkShape::Straight, "{rel}");
                continue;
            }
            assert_eq!(a, b, "{rel}");
        }
    }
}

/// A part resumed after it was drawn is the part as it was drawn.
#[test]
fn a_drawn_part_resumes_where_it_was() {
    let (project, elements) = undrawn(DRAWN[0]);
    let is_arrayed = arrayed(&project);
    let names = Names {
        plain: elements
            .iter()
            .filter_map(|e| Some((e.get_uid(), e.get_name()?.replace("\\n", " "))))
            .collect(),
        settled: HashMap::new(),
        is_arrayed: &is_arrayed,
    };
    let (scene, flows) = brief().run(&elements, &names, 3);
    let mut drawn = elements;
    write_back(&scene, &flows, &mut drawn, |_| true);
    let (mut again, mut routes) = resume(&drawn, &names, &flows, &scene);
    assert!(routes == flows);
    for flow in &mut routes {
        place_flow(&mut again, flow);
    }
    again.refresh_all();
    assert!((again.total() - scene.total()).abs() < 1e-6);
    let costs = |s: &Scene| -> Vec<Point> { s.nodes.iter().map(|n| n.c).collect() };
    assert!(costs(&again) == costs(&scene));
    assert!(view_cost(&as_view(&drawn), &is_arrayed).term(Term::Shapes) < 0.2);
}
