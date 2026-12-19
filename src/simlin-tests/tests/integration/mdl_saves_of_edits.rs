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
/// own where it was the first, and stay where they are drawn. Two of the files
/// have more than two views: one between others, and several after one.
#[test]
fn deleting_a_views_marker_leaves_the_other_views_where_they_were() {
    let of_more_views = [
        "../../test/metasd/scientific-revolution/scirev7.mdl",
        "../../test/test-models/tests/vector_select/test_vector_select.mdl",
    ];
    for path in FILES.iter().chain(&of_more_views) {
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

/// One of a saved sketch's views: its title, each variable drawn on it with
/// where, and its arrows by the names at their ends.
#[derive(Clone, Debug, PartialEq)]
struct Sheet {
    title: String,
    drawn: Vec<(String, i32, i32)>,
    arrows: Vec<(String, String)>,
}

/// The sheets of a saved file. An arrow's end that is no record of its own
/// sheet is named `?`.
fn sheets(lines: &[String]) -> Vec<Sheet> {
    let sketch = lines.iter().position(|line| line.starts_with(r"\\\---///"));
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut names: Vec<std::collections::HashMap<String, String>> = Vec::new();
    let mut ends: Vec<Vec<(String, String)>> = Vec::new();
    for line in &lines[sketch.expect("a sketch")..] {
        if let Some(title) = line.strip_prefix('*') {
            sheets.push(Sheet {
                title: title.to_string(),
                drawn: Vec::new(),
                arrows: Vec::new(),
            });
            names.push(Default::default());
            ends.push(Vec::new());
            continue;
        }
        let Some((kind, rest)) = line.split_once(',') else {
            continue;
        };
        let Some((uid, rest)) = rest.split_once(',') else {
            continue;
        };
        match kind {
            "10" | "11" | "12" => {
                let (name, rest) = match rest.strip_prefix('"') {
                    Some(quoted) => quoted.split_once("\",").expect("a quoted name ends"),
                    None => rest.split_once(',').expect("a record names something"),
                };
                let at: Vec<i32> = rest
                    .split(',')
                    .take(2)
                    .map(|n| n.parse().unwrap())
                    .collect();
                if kind == "10" {
                    sheets
                        .last_mut()
                        .unwrap()
                        .drawn
                        .push((name.to_string(), at[0], at[1]));
                }
                names
                    .last_mut()
                    .unwrap()
                    .insert(uid.to_string(), name.to_string());
            }
            // A pipe is as wide as field 7 says; an arrow is not.
            "1" if rest.split(',').nth(4) != Some("22") => {
                let mut fields = rest.split(',').map(str::to_string);
                let end = (fields.next().unwrap(), fields.next().unwrap());
                ends.last_mut().unwrap().push(end);
            }
            _ => {}
        }
    }
    for ((sheet, names), ends) in sheets.iter_mut().zip(&names).zip(ends) {
        let name = |uid: &String| names.get(uid).cloned().unwrap_or("?".to_string());
        sheet.arrows = ends.iter().map(|(a, b)| (name(a), name(b))).collect();
    }
    sheets
}

/// An auxiliary drawn on each sheet of `project`, by its uid, name and place.
fn one_of_each_sheet(project: &datamodel::Project) -> Vec<Option<(i32, String, f64, f64)>> {
    simlin_formats::mdl::sketch_segments(drawn(project))
        .iter()
        .map(|(_, elements)| {
            elements.iter().find_map(|element| match element {
                ViewElement::Aux(aux) => Some((aux.uid, aux.name.clone(), aux.x, aux.y)),
                _ => None,
            })
        })
        .collect()
}

const ADDED: &str = "zz added";

/// `project` with one variable upserted by a tool.
fn as_a_tool_edits_it(
    project: &datamodel::Project,
    variable: serde_json::Value,
) -> datamodel::Project {
    let mut tool = project.clone();
    let before = drawn(&tool).clone();
    let patch: json::ProjectPatch = serde_json::from_value(serde_json::json!({
        "models": [{
            "name": project.models[0].name,
            "ops": [{ "type": "upsertAux", "payload": variable }]
        }]
    }))
    .expect("a patch");
    let patch: simlin_base::project_patch::ProjectPatch = patch.into();
    apply_patch(&mut tool, patch.clone()).expect("the patch lands");
    let name = tool.models[0].name.clone();
    let laid_out = simlin_layout::incremental_layout(&before, &tool, &name, &patch.models[0], None)
        .expect("the edit is laid out");
    tool.models[0].views[0] = View::StockFlow(laid_out);
    tool
}

/// `project` with a variable that reads `source` added to it, by each way an
/// edit adds one: the web app, which draws the variable and then the arrow and
/// sends the whole view each time; a native host, which sends the two elements
/// at once and has the variable made of the first; and a tool, whose edit is of the model alone and is then laid out
/// (`simlin_layout::incremental_layout`, as `edit_model` and `diagram_sync`
/// call it).
fn added(
    project: &datamodel::Project,
    (from, source, x, y): &(i32, String, f64, f64),
) -> [(&'static str, datamodel::Project); 3] {
    let source = simlin_base::common::canonicalize(source);
    let equation = simlin_base::ast::print_ident(&source);
    let variable = serde_json::json!({ "aux": { "name": ADDED, "equation": equation } });
    let uid = drawn(project)
        .elements
        .iter()
        .map(ViewElement::get_uid)
        .max()
        .unwrap()
        + 1;
    let element = serde_json::json!({
        "type": "aux", "uid": uid, "name": ADDED, "x": x + 30.0, "y": y + 20.0,
        "labelSide": "bottom"
    });
    let arrow = serde_json::json!({
        "type": "link", "uid": uid + 1, "fromUid": from, "toUid": uid
    });

    let mut web = project.clone();
    land(&mut web, "upsertAux", variable.clone());
    for new in [&element, &arrow] {
        let mut view = as_the_web_app_sends_it(&web);
        view["elements"].as_array_mut().unwrap().push(new.clone());
        land(
            &mut web,
            "upsertView",
            serde_json::json!({ "index": 0, "view": view }),
        );
    }

    let mut native = project.clone();
    land(
        &mut native,
        "editView",
        serde_json::json!({ "index": 0, "upsert": [element, arrow], "remove": [] }),
    );
    land(&mut native, "upsertAux", variable.clone());

    let tool = as_a_tool_edits_it(project, variable);

    [("web", web), ("native", native), ("tool", tool)]
}

/// Adds a variable reading one on each sheet of the file at `path`, by each way
/// an edit adds one, and holds the save to it: the variable and its arrow are on
/// that sheet, inside it, and every other record is what it was.
fn additions_land_on_their_sheet(
    path: &str,
    project: &datamodel::Project,
    most_sheets: usize,
) -> usize {
    let before = sheets(&saved(project));
    let mut checked = 0;
    for (nth, source) in one_of_each_sheet(project).iter().enumerate() {
        let Some(source) = source else { continue };
        if checked >= most_sheets {
            break;
        }
        checked += 1;
        for (way, edited) in added(project, source) {
            let at = format!("{path}: '{}' on sheet {nth}, {way}", source.1);
            let mut after = sheets(&saved(&edited));
            assert_eq!(after.len(), before.len(), "{at}");
            let sheet = &mut after[nth];
            let place = sheet.drawn.iter().position(|(name, ..)| name == ADDED);
            let (_, x, y) = sheet
                .drawn
                .remove(place.unwrap_or_else(|| panic!("{at}: it is not on the sheet")));
            // On the sheet: among what it already draws, or just outside. (Its
            // coordinates may be negative; Vensim's own are in
            // `test_vector_select.mdl`.)
            let away = |at: i32, of: fn(&(String, i32, i32)) -> i32| -> i32 {
                let least = sheet.drawn.iter().map(of).min().unwrap();
                let most = sheet.drawn.iter().map(of).max().unwrap();
                (least - at).max(at - most).max(0)
            };
            let outside = away(x, |drawn| drawn.1).max(away(y, |drawn| drawn.2));
            assert!(outside < 150, "{at}: it is off the sheet, at {x}, {y}");
            let arrow = sheet.arrows.iter().position(|(_, to)| to == ADDED);
            let (from, _) = sheet
                .arrows
                .remove(arrow.unwrap_or_else(|| panic!("{at}: its arrow is not on the sheet")));
            let same = |a: &str, b: &str| {
                simlin_base::common::canonicalize(a) == simlin_base::common::canonicalize(b)
            };
            assert!(
                same(&from, &source.1),
                "{at}: its arrow comes from '{from}'"
            );
            assert_eq!(after, before, "{at}");
        }
    }
    checked
}

#[test]
fn a_variable_added_beside_another_is_on_its_sheet_with_its_arrow() {
    for path in FILES {
        assert_eq!(
            additions_land_on_their_sheet(path, &open(path), usize::MAX),
            2,
            "{path}"
        );
    }
}

#[test]
#[ignore = "edits and saves every corpus file of several views; run under the gates profile"]
fn a_variable_added_to_any_corpus_file_is_on_its_sheet_with_its_arrow() {
    for (path, project) in files_of_several_views() {
        // C-LEARN has 125 sheets; the first of them that draw a variable say
        // as much as all.
        additions_land_on_their_sheet(&path, &project, 4);
    }
}

/// Every corpus file of several views, opened.
fn files_of_several_views() -> Vec<(String, datamodel::Project)> {
    let files: Vec<_> = crate::test_helpers::corpus()
        .into_iter()
        .map(|path| format!("../../{path}"))
        .filter(|path| path.ends_with(".mdl"))
        .filter_map(|path| {
            let bytes = std::fs::read(&path).expect("the file reads");
            let project = simlin_formats::open_vensim(&String::from_utf8_lossy(&bytes)).ok()?;
            let several = !project.models[0].views.is_empty()
                && simlin_formats::mdl::sketch_segments(drawn(&project)).len() > 1;
            several.then_some((path, project))
        })
        .collect();
    assert!(files.len() >= 16, "only {} files", files.len());
    files
}

/// Has a tool join two sheets of `project`, by a new variable that reads one on
/// each and by an old one that comes to read one on another sheet, and holds
/// the save to it: every arrow is there, from a ghost where its source is drawn
/// on another sheet.
fn an_edit_that_joins_two_sheets_keeps_its_arrows(path: &str, project: &datamodel::Project) {
    let before = sheets(&saved(project));
    let each: Vec<_> = one_of_each_sheet(project).into_iter().flatten().collect();
    let canonical = |name: &str| simlin_base::common::canonicalize(name).into_owned();
    for pair in each.windows(2).take(4) {
        let [(_, one, ..), (_, other, ..)] = pair else {
            unreachable!("a window of two");
        };
        let name = |of: &str| simlin_base::ast::print_ident(&canonical(of));
        let edits = [
            (
                ADDED,
                format!("{} + {}", name(one), name(other)),
                vec![one, other],
            ),
            (one, format!("{} * 2", name(other)), vec![other]),
        ];
        for (variable, equation, reads) in edits {
            let at = format!("{path}: '{variable}' = {equation}");
            let edited = as_a_tool_edits_it(
                project,
                serde_json::json!({ "aux": { "name": variable, "equation": equation } }),
            );
            let (text, warnings) =
                simlin_formats::to_mdl_with_warnings(&edited).expect("the project saves");
            let lost: Vec<_> = warnings
                .iter()
                .filter(|w| w.message.contains("arrow"))
                .collect();
            assert!(lost.is_empty(), "{at}: {lost:?}");
            let lines: Vec<String> = text.lines().map(str::to_string).collect();
            let after = sheets(&lines);
            let arrows: Vec<(String, String)> = after
                .iter()
                .flat_map(|sheet| &sheet.arrows)
                .map(|(from, to)| (canonical(from), canonical(to)))
                .collect();
            for read in reads {
                let arrow = (canonical(read), canonical(variable));
                assert!(arrows.contains(&arrow), "{at}: no arrow from '{read}'");
            }
            // What an edit adds takes nothing away. One that has a variable
            // read something else may: a ghost it alone read goes.
            if variable == ADDED {
                for (was, is) in before.iter().zip(&after) {
                    let kept = was.drawn.iter().all(|drawn| is.drawn.contains(drawn));
                    assert!(kept, "{at}");
                }
            }
        }
    }
}

#[test]
fn a_tool_joins_two_sheets_with_a_ghost() {
    for path in FILES {
        an_edit_that_joins_two_sheets_keeps_its_arrows(path, &open(path));
    }
}

#[test]
#[ignore = "edits and saves every corpus file of several views; run under the gates profile"]
fn a_tool_joins_two_sheets_of_any_corpus_file_with_a_ghost() {
    for (path, project) in files_of_several_views() {
        if simlin_formats::to_mdl(&project).is_ok() {
            an_edit_that_joins_two_sheets_keeps_its_arrows(&path, &project);
        }
    }
}

/// An arrow a person draws from one sheet to another is not on either, and no
/// other arrow is written for it: the save says which it leaves out.
#[test]
fn an_arrow_drawn_between_two_sheets_is_left_out_and_said() {
    for path in FILES {
        let project = open(path);
        let each: Vec<_> = one_of_each_sheet(&project).into_iter().flatten().collect();
        let (from, to) = (&each[0], &each[1]);
        let uid = 1_000_000;
        for edited in both_ways(&project, |elements| {
            elements.push(serde_json::json!({
                "type": "link", "uid": uid, "fromUid": from.0, "toUid": to.0
            }));
        }) {
            assert_eq!(saved(&edited), saved(&project), "{path}");
            let (_, warnings) = simlin_formats::to_mdl_with_warnings(&edited).unwrap();
            let shown = |name: &str| name.replace("\\n", " ").replace('_', " ");
            let said = format!("the arrow from '{}' to '{}'", shown(&from.1), shown(&to.1));
            let of_it: Vec<_> = warnings
                .iter()
                .filter(|w| w.message.starts_with(&said))
                .collect();
            assert_eq!(of_it.len(), 1, "{path}: {warnings:?}");
        }
    }
}
