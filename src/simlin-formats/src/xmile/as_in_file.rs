// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the reader does not keep of the names in an XMILE file, given back to what
//! the writer makes of a project: the letters in which a dimension and its elements
//! are written, the number of each ghost, and where the features are listed that a
//! file uses.
//!
//! The number is a ghost's only name: the ends of an arrow give it, and so may what
//! this program does not know. The reader numbers what it reads anew.

use std::collections::{BTreeMap, HashMap, HashSet};

use simlin_base::canonicalize;
use simlin_base::datamodel::canonical_model_name;

use super::merge::{Edited, in_quotes};
use super::source::Source;
use crate::edits::{Edit, paired, with_edits};

/// `was` and `is`, what the writer makes of the project that `file` holds and of
/// the one that is written into it, with the file's names. None when either is not
/// well formed.
pub(super) fn as_in_file(
    file: &Source<'_>,
    was: &str,
    is: &str,
    edited: &Edited<'_>,
) -> Option<(String, String)> {
    let (was, is) = (Source::read(was)?, Source::read(is)?);
    let spelled = spelled(file);
    let mut edits = (respelled(&was, &spelled), respelled(&is, &spelled));
    let of_header =
        |source: &Source<'_>, tag| source.child(source.child(Source::ROOT, "header")?, tag);
    if of_header(file, "smile").is_some() {
        edits.0.extend(as_smile(&was));
        edits.1.extend(as_smile(&is));
    }

    let uid = |source: &Source<'_>, e: usize| source.value(e, "uid").map(|uid| uid.into_owned());
    let taken: HashSet<String> = file.all().filter_map(|e| uid(file, e)).collect();
    let mut free = (1..).map(|n: usize| n.to_string());
    let mut fresh = || free.find(|n| !taken.contains(n)).unwrap_or_default();
    let (of_file, of_was, of_is) = (views(file), views(&was), views(&is));
    for (key, &now) in &of_is {
        let mut numbers: Vec<String> = Vec::new();
        let mut before: [Vec<(String, String)>; 2] = Default::default();
        if let (Some(&then), Some(&original)) = (of_was.get(key), of_file.get(key)) {
            let (ours, theirs) = (ghosts(&was, then), ghosts(file, original));
            let theirs = theirs.into_iter();
            numbers = theirs
                .map(|e| uid(file, e).unwrap_or_else(&mut fresh))
                .collect();
            renumber(&was, then, &ours, &numbers, &mut edits.0);
            let renames = edited.renames.get(&key.0);
            before = known_by(&was, &ours, &|of| {
                renames.map_or(of.to_string(), |renames| renames.follow(of))
            });
        }
        // One that stands where it stood is itself; then they are in order.
        let ours = ghosts(&is, now);
        let (fellows, _) = paired(before, known_by(&is, &ours, &str::to_string));
        let number = |fellow: Option<usize>| {
            let number = fellow.and_then(|n| numbers.get(n).cloned());
            number.unwrap_or_else(&mut fresh)
        };
        let numbers: Vec<String> = fellows.into_iter().map(number).collect();
        renumber(&is, now, &ours, &numbers, &mut edits.1);
    }
    Some((with_edits(was.text, edits.0), with_edits(is.text, edits.1)))
}

/// The edits that list the features the writer lists in an `<options>` (XMILE 1.0
/// section 2.2.1) as Stella does, in attributes of a `<smile>`. A macro is in none
/// of its files' lists (`test/conveyors/depreciate.stmx`); that it lists a queue as
/// it does a conveyor is unverified.
fn as_smile(source: &Source<'_>) -> Vec<Edit> {
    let Some(header) = source.child(Source::ROOT, "header") else {
        return Vec::new();
    };
    let options = source.child(header, "options");
    let features = options.into_iter().flat_map(|e| source.children(e));
    let mut smile = "<smile".to_string();
    for feature in features.filter(|&e| source.tag(e) != "uses_macros") {
        let most = source.value(feature, "maximum_dimensions");
        let tag = source.tag(feature);
        smile.push_str(&format!(" {tag}=\"{}\"", most.unwrap_or_default()));
    }
    let end = source.inner(header).end;
    let place = options.map_or(end..end, |e| source.outer(e));
    vec![(place, smile + "/>")]
}

fn ghosts(source: &Source<'_>, view: usize) -> Vec<usize> {
    let all = source.children(view);
    all.filter(|&e| source.tag(e) == "alias").collect()
}

/// What each ghost is of and where it is drawn, and what it is of.
fn known_by(
    source: &Source<'_>,
    ghosts: &[usize],
    follow: &dyn Fn(&str) -> String,
) -> [Vec<(String, String)>; 2] {
    let of = |&e: &usize| {
        let of = source.child(e, "of").map(|of| source.text_of(of));
        follow(&canonicalize(&of.unwrap_or_default()))
    };
    let at = |e: usize| ["x", "y"].map(|axis| source.value(e, axis).unwrap_or_default());
    let placed = ghosts.iter().map(|e| (of(e), at(*e).join(" ")));
    let named = ghosts.iter().map(|e| (of(e), String::new()));
    [placed.collect(), named.collect()]
}

/// Gives the ghosts of a view, and the ends of arrows that name them, their
/// numbers.
fn renumber(
    source: &Source<'_>,
    view: usize,
    ghosts: &[usize],
    numbers: &[String],
    edits: &mut Vec<Edit>,
) {
    let place = |e: usize| source.attribute(e, "uid").map(|(_, at)| at);
    let numbered = ghosts.iter().zip(numbers);
    let numbers: HashMap<&str, &String> = numbered
        .filter_map(|(&e, number)| Some((&source.text[place(e)?], number)))
        .collect();
    let ends = source
        .children(view)
        .filter(|&e| source.tag(e) == "connector");
    let ends = ends.flat_map(|e| ["from", "to"].map(|end| source.child(e, end)));
    let ends = ends.flatten().filter_map(|end| source.child(end, "alias"));
    for at in ghosts.iter().copied().chain(ends).filter_map(place) {
        if let Some(number) = numbers.get(&source.text[at.clone()]) {
            edits.push((at, number.to_string()));
        }
    }
}

/// How the dimensions (true) and their elements (false) are written in a file, by
/// their canonical names.
fn spelled(file: &Source<'_>) -> HashMap<(bool, String), String> {
    let mut spelled = HashMap::new();
    if let Some(dimensions) = file.child(Source::ROOT, "dimensions") {
        for e in dimensions + 1..file.next(dimensions) {
            if let (tag @ ("dim" | "elem"), Some(name)) = (file.tag(e), file.value(e, "name")) {
                let key = (tag == "dim", canonicalize(&name).into_owned());
                spelled.entry(key).or_insert_with(|| name.into_owned());
            }
        }
    }
    spelled
}

/// The edits that spell the dimensions and elements a text of the writer's names.
fn respelled(source: &Source<'_>, spelled: &HashMap<(bool, String), String>) -> Vec<Edit> {
    let mut edits = Vec::new();
    for e in source.all() {
        let attribute = match source.tag(e) {
            "dim" | "elem" => "name",
            "element" => "subscript",
            _ => continue,
        };
        let Some((_, at)) = source.attribute(e, attribute) else {
            continue;
        };
        let names = source.decoded(at.clone());
        let spell = |name: &str| {
            let key = (source.tag(e) == "dim", canonicalize(name).into_owned());
            spelled.get(&key).cloned().unwrap_or(name.to_string())
        };
        let new: Vec<String> = names.split(',').map(spell).collect();
        edits.push((at, in_quotes(&new.join(","), '"')));
    }
    edits
}

/// The stock-and-flow views of a file, by the canonical name of the model each
/// is in and its place among those of the model.
fn views(source: &Source<'_>) -> BTreeMap<(String, usize), usize> {
    let mut found = BTreeMap::new();
    for model in source.children(Source::ROOT) {
        if source.tag(model) != "model" {
            continue;
        }
        let name = source.value(model, "name").unwrap_or_default();
        let name = canonical_model_name(&name).into_owned();
        let Some(views) = source.child(model, "views") else {
            continue;
        };
        let read = |&e: &usize| {
            let kind = source.value(e, "type");
            source.tag(e) == "view" && kind.is_none_or(|kind| kind.trim() == "stock_flow")
        };
        let all = source.children(views).filter(read).enumerate();
        found.extend(all.map(|(nth, view)| ((name.clone(), nth), view)));
    }
    found
}
