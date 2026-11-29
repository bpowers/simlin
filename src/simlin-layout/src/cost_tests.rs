// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use simlin_base::datamodel::ViewElement;
use simlin_base::datamodel::view_element::LinkShape;

use super::*;
use crate::test_support::*;

fn plain(_: &str) -> bool {
    false
}

fn view(elements: Vec<ViewElement>) -> StockFlow {
    StockFlow {
        name: None,
        elements: elements.into(),
        view_box: Default::default(),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    }
}

/// A chain of one stock between two clouds, with a parameter for each flow.
/// Every kind of thing a diagram is charged for can be done to it.
fn clean() -> Vec<ViewElement> {
    let mut out = vec![
        stock_at(1, "population", 300.0, 200.0),
        flow_at(
            2,
            "births",
            (210.0, 200.0),
            &[(132.0, 200.0), (277.5, 200.0)],
            [3, 1],
        ),
        cloud_at(3, 2, 132.0, 200.0),
        flow_at(
            4,
            "deaths",
            (390.0, 200.0),
            &[(322.5, 200.0), (468.0, 200.0)],
            [1, 5],
        ),
        cloud_at(5, 4, 468.0, 200.0),
        aux_at(6, "birth rate", 210.0, 290.0),
        aux_at(7, "lifetime", 390.0, 290.0),
        link(8, 6, 2, LinkShape::Straight),
        link(9, 7, 4, LinkShape::Straight),
        link(10, 1, 2, LinkShape::Arc(136.0)),
        link(11, 1, 4, LinkShape::Arc(44.0)),
    ];
    for e in &mut out {
        if let ViewElement::Flow(f) = e {
            f.label_side = LabelSide::Top;
        }
    }
    out
}

fn edit(uid: i32, change: impl Fn(&mut ViewElement)) -> Vec<ViewElement> {
    let mut out = clean();
    change(
        out.iter_mut()
            .find(|e| e.get_uid() == uid)
            .expect("an element of the clean diagram"),
    );
    out
}

fn moved(uid: i32, x: f64, y: f64) -> Vec<ViewElement> {
    edit(uid, |e| match e {
        ViewElement::Aux(a) => (a.x, a.y) = (x, y),
        ViewElement::Stock(s) => (s.x, s.y) = (x, y),
        _ => panic!("not a variable with a position of its own"),
    })
}

fn bowed(uid: i32, shape: LinkShape) -> Vec<ViewElement> {
    edit(uid, |e| match e {
        ViewElement::Link(l) => l.shape = shape.clone(),
        _ => panic!("not a link"),
    })
}

fn sided(uid: i32, side: LabelSide) -> Vec<ViewElement> {
    edit(uid, |e| match e {
        ViewElement::Aux(a) => a.label_side = side,
        ViewElement::Flow(f) => f.label_side = side,
        ViewElement::Stock(s) => s.label_side = side,
        _ => panic!("not a named element"),
    })
}

fn with(extra: Vec<ViewElement>) -> Vec<ViewElement> {
    let mut out = clean();
    out.extend(extra);
    out
}

/// Something done to the clean diagram that the term is there to charge.
fn offenses(term: Term) -> Vec<(&'static str, Vec<ViewElement>)> {
    match term {
        Term::Shapes => vec![
            ("a parameter on another", moved(6, 385.0, 285.0)),
            ("a parameter against a stock", moved(6, 300.0, 230.0)),
            ("a parameter on a pipe", moved(6, 250.0, 200.0)),
        ],
        Term::Names => vec![
            ("a name on a shape", moved(6, 390.0, 262.0)),
            ("two names on each other", moved(6, 365.0, 290.0)),
            (
                "a name on another's pipe",
                with(vec![aux_at(20, "migration", 430.0, 178.0)]),
            ),
        ],
        Term::LinkUnderShape => vec![(
            "a parameter on a link",
            with(vec![aux_at(20, "k", 210.0, 245.0)]),
        )],
        Term::LinkThroughName => vec![
            (
                "a name on a link",
                with(vec![aux_at(20, "some other variable", 216.0, 224.0)]),
            ),
            ("a link out through its own name", sided(6, LabelSide::Top)),
            (
                "a name over its own pipe",
                edit(2, |e| {
                    let ViewElement::Flow(f) = e else {
                        unreachable!()
                    };
                    f.label_side = LabelSide::Right;
                }),
            ),
        ],
        Term::Crossings => vec![(
            "two links crossing",
            with(vec![
                link(20, 6, 4, LinkShape::Straight),
                link(21, 7, 2, LinkShape::Straight),
            ]),
        )],
        Term::Pipes => vec![
            (
                "a link across a pipe",
                with(vec![
                    aux_at(20, "k", 250.0, 120.0),
                    link(21, 20, 6, LinkShape::Straight),
                ]),
            ),
            (
                "two pipes running together",
                with(vec![
                    flow_at(
                        20,
                        "immigration",
                        (180.0, 210.0),
                        &[(120.0, 210.0), (277.5, 210.0)],
                        [21, 1],
                    ),
                    cloud_at(21, 20, 120.0, 210.0),
                ]),
            ),
            (
                "two pipes crossing",
                with(vec![
                    flow_at(
                        20,
                        "through",
                        (240.0, 300.0),
                        &[(240.0, 100.0), (240.0, 400.0)],
                        [21, 22],
                    ),
                    cloud_at(21, 20, 240.0, 100.0),
                    cloud_at(22, 20, 240.0, 400.0),
                ]),
            ),
        ],
        Term::Angles => vec![
            (
                "two links side by side",
                with(vec![
                    aux_at(20, "k", 222.0, 380.0),
                    link(21, 20, 2, LinkShape::Straight),
                ]),
            ),
            (
                "a mutual pair on one line",
                with(vec![
                    link(20, 6, 7, LinkShape::Straight),
                    link(21, 7, 6, LinkShape::Straight),
                ]),
            ),
        ],
        Term::LinkLength => vec![
            ("a link too short for its arrow", moved(6, 210.0, 226.0)),
            ("a link across the page", moved(6, 210.0, 900.0)),
        ],
        Term::LinkBow => vec![
            ("a needless bow", bowed(8, LinkShape::Arc(-25.0))),
            (
                "a stock's own link laid flat",
                bowed(10, LinkShape::Arc(168.0)),
            ),
        ],
        Term::Loops => vec![(
            "a loop drawn as a line",
            with(vec![
                aux_at(20, "crowding", 300.0, 290.0),
                link(21, 1, 20, LinkShape::Straight),
                link(22, 20, 6, LinkShape::Straight),
            ]),
        )],
        Term::Flows => vec![
            (
                "a bent pipe",
                edit(4, |e| {
                    let ViewElement::Flow(f) = e else {
                        unreachable!()
                    };
                    *f = match flow_at(
                        4,
                        "deaths",
                        (380.0, 200.0),
                        &[(322.5, 200.0), (440.0, 200.0), (440.0, 280.0)],
                        [1, 5],
                    ) {
                        ViewElement::Flow(f) => f,
                        _ => unreachable!(),
                    };
                }),
            ),
            ("a pipe off the middle of its face", moved(1, 300.0, 208.0)),
            (
                "a cramped valve",
                edit(4, |e| {
                    let ViewElement::Flow(f) = e else {
                        unreachable!()
                    };
                    f.x = 330.0;
                }),
            ),
        ],
        Term::NamePlacement => vec![
            ("a name to the left", sided(6, LabelSide::Left)),
            (
                "a very long name on one line",
                edit(6, |e| {
                    let ViewElement::Aux(a) = e else {
                        unreachable!()
                    };
                    a.name = "the fraction of the population born in a year".to_string();
                }),
            ),
        ],
        Term::Alignment => vec![("a parameter a little off its flow", moved(6, 214.0, 290.0))],
        Term::Extent => vec![("a part left far away", moved(6, 210.0, 900.0))],
        Term::Ghosts => vec![("a ghost", with(vec![alias_at(20, 6, 300.0, 400.0)]))],
    }
}

/// Every term rises for each of the things it is there to charge, and the
/// diagram they are done to is charged for none of them beyond the standing
/// prices: what its links' length, its page and a stock's inflow arc come to.
#[test]
fn every_term_charges_what_it_is_there_for() {
    let base = view_cost(&view(clean()), &plain);
    for term in TERMS {
        for (what, elements) in offenses(term) {
            let cost = view_cost(&view(elements), &plain);
            assert!(
                cost.term(term) > base.term(term) + 1e-3,
                "{term:?}: {what} is charged: {} over {}",
                cost.term(term),
                base.term(term)
            );
        }
        let standing = matches!(
            term,
            Term::LinkLength
                | Term::LinkBow
                | Term::Extent
                | Term::NamePlacement
                | Term::Alignment
                | Term::Flows
        );
        assert!(
            standing || base.term(term) < 0.02,
            "{term:?}: the clean diagram is charged {}",
            base.term(term)
        );
    }
    assert!(base.total() < 0.2, "{base:?}");
}

/// The total is the charges' sum, located where they are made, however the
/// scene is asked.
#[test]
fn the_total_is_the_sum_of_the_charges() {
    for rel in DRAWN {
        let project = load(rel);
        let view = shipped(&project);
        let is_arrayed = arrayed(&project);
        let (cost, charges) = read_view(&view, &is_arrayed);
        let scene = Scene::from_elements(&view.elements, &is_arrayed);
        let variables = scene.variables() as f64;
        let sum: f64 = charges.iter().map(|c| c.amount).sum();
        assert!((cost.total() - sum / variables).abs() < 1e-9, "{rel}");
        assert!((scene.total() - sum).abs() < 1e-9, "{rel}");
        let page = scene.page().expect("a drawn view");
        for c in &charges {
            assert!(c.amount > 0.0, "{rel}: {c:?}");
            let [l, t, r, b] = c.region;
            assert!(l <= r && t <= b, "{rel}: {c:?}");
            // A stock's own box may pass the page's edge by its margin; nothing
            // is charged anywhere else.
            assert!(
                l >= page.left - 1.0
                    && r <= page.right + 1.0
                    && t >= page.top - 1.0
                    && b <= page.bottom + 1.0,
                "{rel}: {c:?} is off the page {page:?}"
            );
        }
        for c in charges {
            assert!(cost.term(c.term) > 0.0);
        }
    }
}

/// A cost is the same for the same picture, wherever on the page it is.
#[test]
fn a_cost_does_not_depend_on_where_the_diagram_is() {
    let project = load(DRAWN[0]);
    let here = shipped(&project);
    let mut there = here.clone();
    there.elements.rewrite(|elements| {
        for e in elements.iter_mut() {
            match e {
                ViewElement::Aux(v) => (v.x, v.y) = (v.x + 512.0, v.y - 256.0),
                ViewElement::Stock(v) => (v.x, v.y) = (v.x + 512.0, v.y - 256.0),
                ViewElement::Module(v) => (v.x, v.y) = (v.x + 512.0, v.y - 256.0),
                ViewElement::Alias(v) => (v.x, v.y) = (v.x + 512.0, v.y - 256.0),
                ViewElement::Cloud(v) => (v.x, v.y) = (v.x + 512.0, v.y - 256.0),
                ViewElement::Flow(v) => {
                    (v.x, v.y) = (v.x + 512.0, v.y - 256.0);
                    for p in &mut v.points {
                        (p.x, p.y) = (p.x + 512.0, p.y - 256.0);
                    }
                }
                ViewElement::Link(_) | ViewElement::Group(_) => {}
            }
        }
    });
    let is_arrayed = arrayed(&project);
    let (a, b) = (
        view_cost(&here, &is_arrayed),
        view_cost(&there, &is_arrayed),
    );
    for term in TERMS {
        assert!((a.term(term) - b.term(term)).abs() < 1e-6, "{term:?}");
    }
}

/// An arrowhead behind a stack of copies is charged, and one in front is not.
#[test]
fn an_arrowhead_behind_a_stack_of_copies_is_charged() {
    let toward = |x: f64, y: f64| {
        view(vec![
            aux_at(1, "source", x, y),
            aux_at(2, "stack", 300.0, 300.0),
            link(3, 1, 2, LinkShape::Straight),
        ])
    };
    let stacked = |name: &str| name == "stack";
    let hidden =
        |x: f64, y: f64| view_cost(&toward(x, y), &stacked).term(Term::LinkUnderShape) > 0.0;
    assert!(hidden(400.0, 300.0), "from the right");
    assert!(hidden(300.0, 400.0), "from below");
    assert!(hidden(400.0, 400.0), "from below right");
    assert!(!hidden(200.0, 300.0), "from the left");
    assert!(!hidden(300.0, 200.0), "from above");
    assert_eq!(
        view_cost(&toward(400.0, 300.0), &plain).term(Term::LinkUnderShape),
        0.0,
        "a single copy hides nothing"
    );
}

/// A stock's flows come in on its left and go out on its right: each way of
/// drawing them otherwise is charged.
#[test]
fn a_chain_reads_left_to_right() {
    let tank = |inflow: (f64, f64), outflow: (f64, f64)| {
        let edge = |p: (f64, f64)| {
            if p.0 != 300.0 {
                (300.0 + 22.5 * (p.0 - 300.0).signum(), p.1)
            } else {
                (p.0, 200.0 + 17.5 * (p.1 - 200.0).signum())
            }
        };
        let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        view(vec![
            stock_at(1, "tank", 300.0, 200.0),
            flow_at(
                2,
                "in",
                mid(inflow, edge(inflow)),
                &[inflow, edge(inflow)],
                [3, 1],
            ),
            cloud_at(3, 2, inflow.0, inflow.1),
            flow_at(
                4,
                "out",
                mid(outflow, edge(outflow)),
                &[edge(outflow), outflow],
                [1, 5],
            ),
            cloud_at(5, 4, outflow.0, outflow.1),
        ])
    };
    let flows = |inflow, outflow| view_cost(&tank(inflow, outflow), &plain).term(Term::Flows);
    let (left, right) = ((160.0, 200.0), (440.0, 200.0));
    let (above, below) = ((300.0, 60.0), (300.0, 340.0));
    let straight = flows(left, right);
    for (what, other) in [
        ("backward", flows(right, left)),
        ("downward", flows(above, below)),
        ("upward", flows(below, above)),
        ("out of the bottom", flows(left, below)),
        ("in from the top", flows(above, right)),
    ] {
        assert!(other > straight + 0.1, "{what}: {other} over {straight}");
    }
}

/// The optimizer counts one pair of nodes or of links once, and finds every
/// pair that charges anything within `REACH` of each other.
#[test]
fn nothing_further_apart_than_the_reach_is_charged() {
    let rules = [
        SHAPE_SHAPE,
        SHAPE_PIPE,
        NAME_SHAPE,
        NAME_NAME,
        NAME_PIPE,
        PIPE_PIPE,
    ];
    let widest = rules.iter().map(|r| r.clear).fold(0.0, f64::max);
    assert_eq!(widest, REACH);
    for rule in rules {
        let at = |gap: f64| {
            rule.cost(
                &super::super::scene::rect_around(Point { x: 0.0, y: 0.0 }, 10.0, 10.0),
                &super::super::scene::rect_around(
                    Point {
                        x: 20.0 + gap,
                        y: 0.0,
                    },
                    10.0,
                    10.0,
                ),
            )
        };
        assert_eq!(at(rule.clear), 0.0);
        assert_eq!(at(0.0), rule.touch);
        assert_eq!(at(-rule.depth), rule.touch + rule.cover);
        // Closer is never cheaper.
        let gaps: Vec<f64> = (-20..30).map(f64::from).collect();
        assert!(gaps.windows(2).all(|g| at(g[0]) >= at(g[1])));
    }
}
