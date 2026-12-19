// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A Vensim file opened, its diagram edited by a host, and saved as Vensim:
//! what the host's form of a diagram has no place for (the sketch's views,
//! its font, each record's own fields) is written back as the file had it.

use simlin_base::datamodel::{self, View, ViewElement};
use simlin_edit::apply_patch;
use simlin_formats::json;

/// Files that show each kind of loss: several views, and a font and boxes of
/// the modeler's own.
const FILES: &[&str] = &[
    "../../test/bobby/vdf/econ/mark2.mdl",
    "../../test/metasd/pink-noise/PinkNoise2010.mdl",
];

fn open(path: &str) -> datamodel::Project {
    let contents = std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{path}: {err}"));
    simlin_formats::open_vensim(&contents).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn saved(project: &datamodel::Project) -> Vec<String> {
    let text = simlin_formats::to_mdl(project).expect("the project saves");
    text.lines().map(str::to_string).collect()
}

fn drawn(project: &datamodel::Project) -> &datamodel::StockFlow {
    let View::StockFlow(view) = &project.models[0].views[0];
    view
}

/// The diagram as the web app holds it and sends it whole: the engine's JSON,
/// less what `stockFlowViewToJson` and `groupViewElementToJson`
/// (src/core/datamodel.ts) leave out.
fn as_the_web_app_sends_it(project: &datamodel::Project) -> serde_json::Value {
    let view: json::View = project.models[0].views[0].clone().into();
    let mut view = serde_json::to_value(view).expect("a view is JSON");
    view.as_object_mut().unwrap().remove("name");
    for element in view["elements"].as_array_mut().unwrap() {
        element.as_object_mut().unwrap().remove("isMdlViewMarker");
    }
    view
}

/// Lands one model operation, given as the JSON a host sends.
fn land(project: &mut datamodel::Project, kind: &str, payload: serde_json::Value) {
    let patch = serde_json::json!({
        "models": [{ "name": project.models[0].name, "ops": [{ "type": kind, "payload": payload }] }]
    });
    let patch: json::ProjectPatch = serde_json::from_value(patch).expect("a patch");
    apply_patch(project, patch.into()).expect("the patch lands");
}

/// Both ways a host edits a diagram: the web app sends the whole view, and a
/// native host the elements it changed and the uids it removed.
fn both_ways(
    project: &datamodel::Project,
    edit: impl Fn(&mut Vec<serde_json::Value>),
) -> [datamodel::Project; 2] {
    let mut view = as_the_web_app_sends_it(project);
    let before = view["elements"].as_array().unwrap().clone();
    edit(view["elements"].as_array_mut().unwrap());
    let after = view["elements"].as_array().unwrap().clone();
    let mut whole = project.clone();
    land(
        &mut whole,
        "upsertView",
        serde_json::json!({ "index": 0, "view": view }),
    );

    let changed: Vec<_> = after.iter().filter(|e| !before.contains(e)).collect();
    let removed: Vec<_> = before
        .iter()
        .map(|e| &e["uid"])
        .filter(|uid| !after.iter().any(|e| e["uid"] == **uid))
        .collect();
    let mut by_element = project.clone();
    land(
        &mut by_element,
        "editView",
        serde_json::json!({ "index": 0, "upsert": changed, "remove": removed }),
    );
    [whole, by_element]
}

#[test]
fn a_diagram_sent_back_as_it_is_saves_as_it_did() {
    for path in FILES {
        let project = open(path);
        for edited in both_ways(&project, |_| {}) {
            assert_eq!(saved(&edited), saved(&project), "{path}");
        }
    }
}

#[test]
fn moving_an_element_changes_only_its_place_in_the_file() {
    for path in FILES {
        let project = open(path);
        // One nothing is joined to, so its own record alone holds its place.
        let view = drawn(&project);
        let joined: Vec<i32> = view
            .elements
            .iter()
            .flat_map(ViewElement::referenced_uids)
            .collect();
        for kind in ["aux", "stock", "alias"] {
            let Some(uid) = view.elements.iter().map(ViewElement::get_uid).find(|uid| {
                let sent = as_the_web_app_sends_it(&project);
                !joined.contains(uid)
                    && sent["elements"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["uid"] == *uid && e["type"] == kind)
            }) else {
                continue;
            };
            let before = saved(&project);
            for edited in both_ways(&project, |elements| {
                let element = elements.iter_mut().find(|e| e["uid"] == uid).unwrap();
                element["x"] = (element["x"].as_f64().unwrap() + 10.0).into();
            }) {
                let after = saved(&edited);
                let differ: Vec<(&String, &String)> =
                    before.iter().zip(&after).filter(|(a, b)| a != b).collect();
                assert_eq!(
                    (before.len(), differ.len()),
                    (after.len(), 1),
                    "{path}: {kind}"
                );
                // One field of its record, its x.
                let (was, is) = (differ[0].0.split(','), differ[0].1.split(','));
                assert_eq!(was.clone().count(), is.clone().count());
                let moved = was.zip(is).filter(|(a, b)| a != b).count();
                assert_eq!(moved, 1, "{path}: {kind}: {differ:?}");
            }
        }
    }
}

/// The titles of the views a saved file holds, and each view's records less
/// the uids, which are numbered afresh in every save.
fn sections(lines: &[String]) -> Vec<(String, Vec<String>)> {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let sketch = lines.iter().position(|line| line.starts_with(r"\\\---///"));
    for line in &lines[sketch.expect("a sketch")..] {
        if let Some(title) = line.strip_prefix('*') {
            sections.push((title.to_string(), Vec::new()));
        } else if let Some((_, records)) = sections.last_mut()
            && let Some((kind @ ("10" | "11" | "12" | "$"), rest)) = line.split_once(',')
            && let Some((_, record)) = rest.split_once(',')
        {
            records.push(format!("{kind},{record}"));
        }
    }
    sections
}

#[test]
fn a_deleted_elements_records_go_and_the_others_stay() {
    for path in FILES {
        let project = open(path);
        let view = drawn(&project);
        let joined = |uid: i32| -> Vec<i32> {
            view.elements
                .iter()
                .filter(|e| matches!(e, ViewElement::Link(_)))
                .filter(|e| e.referenced_uids().contains(&uid))
                .map(ViewElement::get_uid)
                .collect()
        };
        // An auxiliary with an arrow, which goes with it.
        let (uid, name, links) = view
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Aux(_)))
            .map(|e| (e.get_uid(), e.get_name().unwrap(), joined(e.get_uid())))
            .find(|(uid, _, links)| {
                !links.is_empty()
                    && !view.elements.iter().any(
                        |e| matches!(e, ViewElement::Alias(alias) if alias.alias_of_uid == *uid),
                    )
            })
            .expect("an auxiliary with an arrow");
        let before = sections(&saved(&project));
        for edited in both_ways(&project, |elements| {
            elements.retain(|e| e["uid"] != uid && !links.iter().any(|link| e["uid"] == *link));
        }) {
            let kept = drawn(&edited).sketch_compat.as_ref().expect("kept");
            assert!(kept.links.iter().all(|link| !links.contains(&link.uid)));
            assert_eq!(
                kept.links.len() + links.len(),
                view.sketch_compat.as_ref().unwrap().links.len(),
                "{path}: only the deleted arrows' fields go"
            );
            // Everything else is written as it was.
            let mut expected = before.clone();
            for (_, records) in &mut expected {
                records.retain(|record| {
                    let drawn_as = record.split(',').nth(1).unwrap().replace(' ', "_");
                    !drawn_as.eq_ignore_ascii_case(&name.replace(' ', "_"))
                });
            }
            assert_eq!(sections(&saved(&edited)), expected, "{path}: {name}");
        }
    }
}

/// The web app draws each view's marker as a group, which a person may
/// delete. Its elements then belong to the view before it, or to one of their
/// own where it was the first, and stay where they are drawn.
#[test]
fn deleting_a_views_marker_leaves_the_other_views_where_they_were() {
    for path in FILES {
        let project = open(path);
        let markers: Vec<i32> = drawn(&project)
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Group(group) if group.is_mdl_view_marker))
            .map(ViewElement::get_uid)
            .collect();
        assert!(markers.len() > 1, "{path} has several views");
        let before = sections(&saved(&project));
        for (nth, marker) in markers.iter().enumerate() {
            for edited in both_ways(&project, |elements| {
                elements.retain(|e| e["uid"] != *marker);
            }) {
                let after = sections(&saved(&edited));
                if nth == 0 {
                    // Only the first view's title went with its marker.
                    assert_eq!(after[0], ("View 1".to_string(), before[0].1.clone()));
                    assert_eq!(after[1..], before[1..], "{path}");
                } else {
                    assert_eq!(after.len(), before.len() - 1);
                    assert_eq!(after[..nth - 1], before[..nth - 1], "{path}");
                    assert_eq!(after[nth..], before[nth + 1..], "{path}");
                    let joined = &after[nth - 1].1;
                    assert!(joined.starts_with(&before[nth - 1].1), "{path}");
                    assert_eq!(joined.len(), before[nth - 1].1.len() + before[nth].1.len());
                }
            }
        }
    }
}

/// What a host does say stands: a view that names its own title and an
/// element of another kind under a deleted one's uid take nothing.
#[test]
fn an_edit_that_says_something_is_not_overruled() {
    let project = open(FILES[0]);
    let mut view = as_the_web_app_sends_it(&project);
    view["name"] = "Mine".into();
    let elements = view["elements"].as_array_mut().unwrap();
    let aux = elements.iter_mut().find(|e| e["type"] == "aux").unwrap();
    let uid = aux["uid"].as_i64().unwrap() as i32;
    aux["type"] = "stock".into();
    let mut edited = project.clone();
    land(
        &mut edited,
        "upsertView",
        serde_json::json!({ "index": 0, "view": view }),
    );
    let view = drawn(&edited);
    assert_eq!(view.name.as_deref(), Some("Mine"));
    let Some(ViewElement::Stock(stock)) = view.elements.iter().find(|e| e.get_uid() == uid) else {
        panic!("a stock is drawn");
    };
    assert!(stock.compat.is_none());
}
