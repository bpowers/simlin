// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which sheet of a Vensim sketch each thing an edit adds goes on. The diagram
//! is one the reader makes of a file with three views; what a save writes is
//! held in simlin-tests (`mdl_saves_of_edits.rs`).

use simlin_base::datamodel::view_element::{
    Alias, Aux, Cloud, Flow, FlowPoint, LabelSide, Link, LinkShape, Stock,
};
use simlin_base::datamodel::{StockFlow, View, ViewElement};

use super::{Sheets, put_on_sheets};

const FILE: &str = "{UTF-8}\na = 1 ~~|\nb = 2 ~~|\nc = 3 ~~|\nlevel = INTEG(0, 1) ~~|\n\
    INITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = 1 ~~|\nSAVEPER = 1 ~~|\n\
    \\\\\\---/// Sketch information - do not modify anything except names\n\
    V300  Do not put anything below this section - it will be ignored\n*One\n\
    $192-192-192,0,Arial|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|96,96,100,0\n\
    10,1,a,100,100,20,10,8,3,0,0,0,0,0,0\n\
    \\\\\\---/// Sketch information - do not modify anything except names\n\
    V300  Do not put anything below this section - it will be ignored\n*Two\n\
    $192-192-192,0,Arial|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|96,96,100,0\n\
    10,1,b,100,100,20,10,8,3,0,0,0,0,0,0\n10,2,level,200,200,40,20,3,3,0,0,0,0,0,0\n\
    \\\\\\---/// Sketch information - do not modify anything except names\n\
    V300  Do not put anything below this section - it will be ignored\n*Three\n\
    $192-192-192,0,Arial|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|96,96,100,0\n\
    10,1,c,100,100,20,10,8,3,0,0,0,0,0,0\n///---\\\\\\\n";

fn three_sheets() -> StockFlow {
    let project = simlin_formats::open_vensim(FILE).expect("the file reads");
    let View::StockFlow(view) = &project.models[0].views[0];
    view.clone()
}

/// The uid and place of a variable of the file.
fn drawn(view: &StockFlow, name: &str) -> (i32, f64, f64) {
    view.elements
        .iter()
        .find_map(|e| match e {
            ViewElement::Aux(v) if v.name == name => Some((v.uid, v.x, v.y)),
            ViewElement::Stock(v) if v.name == name => Some((v.uid, v.x, v.y)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{name} is drawn"))
}

fn aux(uid: i32, (x, y): (f64, f64)) -> ViewElement {
    ViewElement::Aux(Aux {
        name: format!("new {uid}"),
        uid,
        x,
        y,
        label_side: LabelSide::Bottom,
        compat: None,
    })
}

fn link(uid: i32, from_uid: i32, to_uid: i32) -> ViewElement {
    ViewElement::Link(Link {
        uid,
        from_uid,
        to_uid,
        shape: LinkShape::Straight,
        polarity: None,
    })
}

/// The title of the sheet each of `uids` is on after `added` joins the diagram.
fn sheets_of(added: Vec<ViewElement>, uids: &[i32]) -> Vec<String> {
    let stored = three_sheets();
    let mut next = stored.clone();
    next.elements.extend(added);
    put_on_sheets(&mut next, &stored);
    let on = simlin_formats::mdl::sketch_segments(&next);
    // What was there is where it was.
    let titles = |view: &StockFlow| -> Vec<(String, String)> {
        simlin_formats::mdl::sketch_segments(view)
            .iter()
            .flat_map(|(marker, elements)| {
                let title = marker.expect("each sheet has a marker").name.clone();
                elements
                    .iter()
                    .filter(|e| stored.elements.iter().any(|s| s.get_uid() == e.get_uid()))
                    .filter_map(move |e| Some((title.clone(), e.get_name()?.to_string())))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    assert_eq!(titles(&next), titles(&stored));
    uids.iter()
        .map(|uid| {
            let (marker, _) = on
                .iter()
                .find(|(_, elements)| elements.iter().any(|e| e.get_uid() == *uid))
                .unwrap_or_else(|| panic!("{uid} is on a sheet"));
            marker.expect("each sheet has a marker").name.clone()
        })
        .collect()
}

#[test]
fn a_new_element_is_on_the_sheet_of_what_it_joins_or_where_it_is_drawn() {
    let view = three_sheets();
    let (a, b, c) = (drawn(&view, "a"), drawn(&view, "b"), drawn(&view, "c"));
    let level = drawn(&view, "level");
    let near = |(_, x, y): (i32, f64, f64)| (x + 5.0, y + 5.0);

    // Joined to nothing: where it is drawn, and above everything the first.
    assert_eq!(sheets_of(vec![aux(90, near(b))], &[90]), ["Two"]);
    assert_eq!(sheets_of(vec![aux(90, (0.0, -900.0))], &[90]), ["One"]);
    assert_eq!(sheets_of(vec![aux(90, (0.0, 9000.0))], &[90]), ["Three"]);

    // Joined to one: that one's sheet, wherever it is drawn, and the arrow
    // with it, whichever end is new and whichever comes first in the list.
    for (from, to) in [(b.0, 90), (90, b.0)] {
        let joined = vec![link(91, from, to), aux(90, near(c))];
        assert_eq!(sheets_of(joined, &[90, 91]), ["Two", "Two"]);
    }
    // Through another new one.
    let chain = vec![
        aux(90, near(c)),
        aux(92, near(c)),
        link(91, 90, 92),
        link(93, 92, a.0),
    ];
    assert_eq!(sheets_of(chain, &[90, 91, 92, 93]), ["One"; 4]);

    // Joined to two sheets: the one it is drawn on, or else the first joined.
    let both = |at| vec![aux(90, at), link(91, a.0, 90), link(92, c.0, 90)];
    assert_eq!(sheets_of(both(near(c)), &[90]), ["Three"]);
    assert_eq!(sheets_of(both(near(b)), &[90]), ["One"]);

    // An arrow between two that are drawn: its sheet, or its reader's.
    assert_eq!(sheets_of(vec![link(91, level.0, b.0)], &[91]), ["Two"]);
    assert_eq!(sheets_of(vec![link(91, a.0, c.0)], &[91]), ["Three"]);

    // A ghost is not on the sheet of what it stands for.
    let ghost = ViewElement::Alias(Alias {
        uid: 90,
        alias_of_uid: a.0,
        x: near(c).0,
        y: near(c).1,
        label_side: LabelSide::Bottom,
        compat: None,
    });
    assert_eq!(sheets_of(vec![ghost], &[90]), ["Three"]);
}

#[test]
fn a_new_flow_is_on_its_stocks_sheet() {
    let view = three_sheets();
    let (level, x, y) = drawn(&view, "level");
    let point = |x: f64, uid: i32| FlowPoint {
        x,
        y,
        attached_to_uid: Some(uid),
    };
    let flow = ViewElement::Flow(Flow {
        name: "in".to_string(),
        uid: 90,
        x: x - 60.0,
        y,
        label_side: LabelSide::Bottom,
        points: vec![point(x - 100.0, 91), point(x - 22.5, level)],
        compat: None,
        label_compat: None,
    });
    let cloud = ViewElement::Cloud(Cloud {
        uid: 91,
        flow_uid: 90,
        x: x - 100.0,
        y,
        compat: None,
    });
    let stock = ViewElement::Stock(Stock {
        name: "alone".to_string(),
        uid: 92,
        x,
        y: y + 5.0,
        label_side: LabelSide::Bottom,
        compat: None,
    });
    assert_eq!(
        sheets_of(vec![cloud, flow, stock], &[90, 91, 92]),
        ["Two"; 3]
    );
}

#[test]
fn a_diagram_with_no_markers_has_no_sheets() {
    let mut stored = three_sheets();
    stored
        .elements
        .retain(|e| !matches!(e, ViewElement::Group(_)));
    let mut next = stored.clone();
    next.elements.push(aux(90, (0.0, 0.0)));
    let as_it_was = next.clone();
    put_on_sheets(&mut next, &stored);
    assert!(next == as_it_was);
    let (a, c) = (drawn(&stored, "a").0, drawn(&stored, "c").0);
    assert!(Sheets::of(next.elements.iter(), &stored).together(a, c));

    let stored = three_sheets();
    let sheets = Sheets::of(stored.elements.iter(), &stored);
    let (b, level) = (drawn(&stored, "b").0, drawn(&stored, "level").0);
    assert!(sheets.together(b, level) && !sheets.together(a, c));
}
