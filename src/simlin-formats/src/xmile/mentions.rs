// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Where a part of an XMILE file that this program does not read names a
//! variable: what a graph on an interface page plots, what a slider sets.
//!
//! A variable that is renamed is renamed there too. One that is deleted leaves
//! its name behind, and so does an element of a dimension that has another name or
//! none, since what a page should show without it is for a person to say. What
//! Stella makes of such a name is unverified, so the save warns of it.

use std::collections::{BTreeMap, HashMap, HashSet};

use simlin_base::canonicalize;
use simlin_base::datamodel::{DimensionElements, Model, Project, Variable, canonical_model_name};

use super::merge::{Edit, Edited, in_quotes, lead};
use super::source::Source;
use super::unread::noun;
use crate::import_losses::{count, join_words};
use crate::renames::Renames;
use crate::written_names::reference;

/// The attributes that name a variable, by the element each is on: what a
/// graph, a table or an input is of, what Stella saves besides, and how long a
/// run takes to show.
const MENTIONS: &[(&str, &str)] = &[
    ("entity", "name"),
    ("extra_collection_variable", "name"),
    ("sim_specs", "sim_duration"),
];

/// What renames change where `file` names a variable that this program does not
/// read there, and what is to be said of the names that are left.
pub(super) fn follow(file: &Source<'_>, edited: &Edited<'_>) -> (Vec<Edit>, Vec<String>) {
    let Edited {
        before,
        after,
        renames,
    } = edited;
    let now = elements(after);
    let gone: HashSet<String> = elements(before).difference(&now).cloned().collect();
    let mut edits = Vec::new();
    // For each variable that is gone, how many things of each kind name it.
    let mut left: BTreeMap<String, BTreeMap<(String, String), usize>> = BTreeMap::new();
    let instances = instances(before);
    let root = canonical_model_name(before.default_model_name()).into_owned();
    // The model that the walk is in, what holds things in it (a view, the
    // variables), and the thing that it is in there, or the element itself where
    // nothing holds it; each with where it ends.
    let mut model = (root.clone(), 0);
    let mut place = (0, 0);
    let mut thing = (0, 0);
    for e in file.all() {
        let (tag, end) = (file.tag(e), file.next(e));
        if matches!(tag, "model" | "macro") {
            let name = file.value(e, "name").unwrap_or_default();
            model = (canonical_model_name(&name).into_owned(), end);
        }
        if e >= thing.1 {
            thing = (e, if e < place.1 { end } else { e });
        }
        if matches!(tag, "view" | "variables") && e >= place.1 {
            (place, thing) = ((e, end), (e, e));
        }
        for (_, attribute) in MENTIONS.iter().filter(|(on, _)| *on == tag) {
            let Some((_, at)) = file.attribute(e, attribute) else {
                continue;
            };
            let model = if e < model.1 { &model.0 } else { &root };
            match renamed(&file.decoded(at.clone()), model, &instances, renames, &gone) {
                Mention::Same => {}
                Mention::Renamed(name) => {
                    let quote = file.text[..at.start].chars().next_back();
                    edits.push((at, in_quotes(&name, quote.unwrap_or('"'))));
                }
                // The list of a group's variables, which it is no more in.
                Mention::Deleted(_) if file.tag(thing.0) == "group" => {
                    let whole = file.outer(e);
                    edits.push((whole.start - lead(file, e).len()..whole.end, String::new()));
                }
                Mention::Deleted(gone) => {
                    let kind = match file.tag(thing.0) {
                        "sim_specs" => ("run setting".to_string(), "run settings".to_string()),
                        tag => noun(tag, false),
                    };
                    *left.entry(gone).or_default().entry(kind).or_default() += 1;
                }
            }
        }
    }
    let said = left.into_iter().map(|(name, kinds)| {
        let verb = match kinds.values().sum() {
            1 => "names",
            _ => "name",
        };
        let kinds: Vec<String> = kinds
            .into_iter()
            .map(|((one, many), n)| count(n, &one, &many))
            .collect();
        let kinds = join_words(&kinds);
        format!("the model has no '{name}' any more, and {kinds} in the file still {verb} it")
    });
    (edits, said.collect())
}

/// The canonical name of every element of a dimension.
fn elements(project: &Project) -> HashSet<String> {
    let dimensions = project.dimensions.iter();
    let named = dimensions.filter_map(|dimension| match &dimension.elements {
        DimensionElements::Named(names) => Some(names),
        DimensionElements::Indexed(_) => None,
    });
    let names = named.flatten().map(|name| canonicalize(name).into_owned());
    names.collect()
}

/// The model of each instance of a module, by the canonical names of the model
/// it is in and of itself.
fn instances(project: &Project) -> HashMap<(String, String), String> {
    let named = |name: &str| canonical_model_name(name).into_owned();
    let of_model = |model: &'_ Model| {
        let modules = model
            .variables
            .iter()
            .filter_map(|variable| match variable {
                Variable::Module(module) => Some(module),
                _ => None,
            });
        let key = |ident: &str| (named(&model.name), canonicalize(ident).into_owned());
        let all = modules.map(|m| (key(&m.ident), named(&m.model_name)));
        all.collect::<Vec<_>>()
    };
    project.models.iter().flat_map(of_model).collect()
}

/// What became of a name.
enum Mention {
    Same,
    Renamed(String),
    /// The variable it names is gone, or the element of one, by its canonical name.
    Deleted(String),
}

/// What became of `text`, the name of a variable of `model`, or a path to one
/// through instances of modules, with the elements that it is of, if any.
fn renamed(
    text: &str,
    model: &str,
    instances: &HashMap<(String, String), String>,
    renames: &HashMap<String, Renames>,
    gone: &HashSet<String>,
) -> Mention {
    let (path, elements) = text.split_at(text.find('[').unwrap_or(text.len()));
    let of = elements.trim_matches(['[', ']']).split(',');
    if let Some(gone) = of.map(canonicalize).find(|name| gone.contains(&**name)) {
        return Mention::Deleted(gone.into_owned());
    }
    let mut model = model.to_string();
    let mut changed = false;
    let mut names = Vec::new();
    for name in parts(path) {
        let canonical = canonicalize(name).into_owned();
        let renames = renames.get(&model);
        if renames.is_some_and(|r| r.deleted.contains(&canonical)) {
            return Mention::Deleted(canonical);
        }
        match renames.and_then(|r| r.renamed.get(&canonical)) {
            Some(new) if name.contains(' ') => names.push(new.clone()),
            Some(new) => names.push(reference(new)),
            None => names.push(name.to_string()),
        }
        changed |= names.last().is_some_and(|new| new != name);
        if let Some(of) = instances.get(&(model.clone(), canonical)) {
            model = of.clone();
        }
    }
    if !changed {
        return Mention::Same;
    }
    Mention::Renamed(names.join(".") + elements)
}

/// The names of a path, which the periods outside quotes part.
fn parts(path: &str) -> Vec<&str> {
    let mut quoted = false;
    let ends = |c: char| {
        quoted ^= c == '"';
        c == '.' && !quoted
    };
    path.split(ends).collect()
}
