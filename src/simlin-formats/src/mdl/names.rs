// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The names in a Vensim file, made those that an edited project has.
//!
//! A name is changed wherever the file has it, before anything else is: in the
//! equations, on the sketch, and in what this program does not keep, what a slider
//! sets, what a graph on the sketch or one of the custom graphs after it shows, and
//! the variable that Vensim has chosen. So an equation that is otherwise as it was
//! keeps all its other words.
//!
//! A variable that is deleted leaves its name where only Vensim reads it, and the save
//! warns of it, since what a graph should show without it is for a person to say.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use simlin_base::canonicalize;

use super::source::{Defines, Source, Written, words};
use super::view::elements::{parse_element_line, split_field};
use super::view::types::{IoObject, VensimElement};
use super::writer::ExportWarning;
use crate::edits::{Edit, with_edits};
use crate::renames::{LeftBehind, Renames, only};

/// By a name before, canonical, how it is written now.
type Spelled = HashMap<String, String>;

pub(super) struct Names {
    /// The variables of the model, which is under no name, and of each macro.
    variables: HashMap<Option<String>, Spelled>,
    /// The dimensions and their elements, which are all the macros' too.
    subscripts: Spelled,
    /// The variables of the model that are no more.
    deleted: HashSet<String>,
}

impl Names {
    /// The names that are other ones, or spelled otherwise, in what the writer makes of
    /// the project now than in what it makes of the file.
    pub fn between(was: &[Written], is: &[Written], renames: &HashMap<String, Renames>) -> Names {
        let mut names = Names {
            variables: HashMap::new(),
            subscripts: HashMap::new(),
            deleted: HashSet::new(),
        };
        let spelled = |all: &[Written]| -> BTreeMap<(Option<String>, String), String> {
            let variable = |e: &Written| match &e.defines {
                Defines::Variable(name) => {
                    Some(((e.place.0.clone(), name.clone()), e.name()?.to_string()))
                }
                _ => None,
            };
            all.iter().filter_map(variable).collect()
        };
        let now = spelled(is);
        for ((place, name), before) in spelled(was) {
            let renames = renames.get(place.as_deref().unwrap_or("main"));
            let new = renames.map_or(name.clone(), |renames| renames.follow(&name));
            if let Some(spelled) = now.get(&(place.clone(), new)).filter(|now| **now != before) {
                let names = names.variables.entry(place).or_default();
                names.insert(name, spelled.clone());
            }
        }
        if let Some(renames) = renames.get("main") {
            names.deleted.clone_from(&renames.deleted);
        }
        names.subscripts = subscripts(was, is);
        names
    }

    /// The text of a file with its names made these, and what is to be said of those that
    /// are left.
    pub fn in_file(&self, file: &Source<'_>) -> (String, Vec<ExportWarning>) {
        let (mut edits, said) = self.after_equations(file.text, file.end);
        let none = Spelled::new();
        for e in file.entries.iter().filter(|e| e.defines != Defines::Group) {
            let variables = self.variables.get(&e.place.0).unwrap_or(&none);
            if variables.is_empty() && self.subscripts.is_empty() {
                continue;
            }
            let start = e.definition.start;
            let mut depth = i32::from(matches!(e.defines, Defines::Dimension(_)));
            for (at, says) in words(&file.text[e.definition.clone()]).unwrap_or_default() {
                match says.as_str() {
                    "LBracket" => depth += 1,
                    "RBracket" => depth -= 1,
                    _ => {}
                }
                let variable = variables.get(&says).filter(|_| depth == 0);
                if let Some(new) = variable.or(self.subscripts.get(&says)) {
                    edits.push((start + at.start..start + at.end, new.clone()));
                }
            }
        }
        (with_edits(file.text, edits), said)
    }

    /// What is changed in `text` after its equations, which end at `from`, and what is to
    /// be said of the names that are left there.
    fn after_equations(&self, text: &str, from: usize) -> (Vec<Edit>, Vec<ExportWarning>) {
        let mut edits = Vec::new();
        let mut left = LeftBehind::default();
        let variables = self.variables.get(&None);
        let kind = |one: &str, many: &str| Some((one.to_string(), many.to_string()));
        // What the line after a record of the sketch is of, where that is its text.
        let mut of_record: Option<Option<(String, String)>> = None;
        let mut graph = "";
        let mut in_graph: Vec<String> = Vec::new();
        for line in text[from..].split_inclusive('\n') {
            let start = line.as_ptr() as usize - text.as_ptr() as usize;
            let line = line.trim_end_matches(['\r', '\n']);
            let shows = [":VAR ", ":X-AXIS "];
            let (named, kind) = if let Some(kind) = of_record.take() {
                // What a comment says is said as it was.
                if kind.is_none() {
                    continue;
                }
                (split_field(line).0, kind)
            } else if let Some(name) = shows.iter().find_map(|k| line.strip_prefix(k)) {
                let name = name.split('|').next().unwrap_or(name);
                (name, kind("custom graph", "custom graphs"))
            } else if let Some(name) = line.strip_prefix("5:") {
                (name, None)
            } else {
                if line.starts_with(":GRAPH ") || line.starts_with(":TABLE ") {
                    (graph, in_graph) = (line, Vec::new());
                }
                match parse_element_line(line) {
                    Ok(Some((VensimElement::Comment(comment), true))) => {
                        of_record = Some(match comment.io_object() {
                            Some(IoObject::Slider) => kind("slider", "sliders"),
                            Some(IoObject::Tool) => kind("graph or table", "graphs and tables"),
                            _ => None,
                        });
                        continue;
                    }
                    // The third field of its record.
                    Ok(Some((VensimElement::Variable(_), _))) => {
                        let name = line
                            .splitn(3, ',')
                            .nth(2)
                            .map_or("", |rest| split_field(rest).0);
                        (name, None)
                    }
                    _ => continue,
                }
            };
            let of = &named[..named.find('[').unwrap_or(named.len())];
            let name = canonicalize(of).into_owned();
            if let Some(new) = variables.and_then(|names| names.get(&name)) {
                let start = start + (named.as_ptr() as usize - line.as_ptr() as usize);
                let at = start + of.len() - of.trim_start().len();
                edits.push((at..at + of.trim().len(), new.clone()));
            } else if let Some(kind) = kind
                && self.deleted.contains(&name)
            {
                // A graph that shows it twice is one graph.
                if graph.is_empty() || kind.0 != "custom graph" || !in_graph.contains(&name) {
                    left.add(name.clone(), kind);
                }
                in_graph.push(name);
            }
        }
        let said = left.told().into_iter().map(ExportWarning::new);
        (edits, said.collect())
    }
}

/// The dimensions and the elements that have another name, or are spelled otherwise, in
/// `is` than in `was`: one that is gone, where one that is new is in its place. A dimension
/// is by the elements in it, and an element by its place in each dimension that had it.
fn subscripts(was: &[Written], is: &[Written]) -> Spelled {
    let dimensions = |all: &[Written]| -> Vec<Dimension> {
        let is_one = |e: &&Written| matches!(e.defines, Defines::Dimension(_));
        let of = |e: &Written| {
            let mut names = e.elements()?;
            let own = e.name()?.to_string();
            names.insert(0, (canonicalize(&own).into_owned(), own));
            Some(names)
        };
        all.iter().filter(is_one).filter_map(of).collect()
    };
    let (was, is) = (dimensions(was), dimensions(is));
    let names = |all: &[Dimension]| -> HashSet<String> {
        all.iter().flatten().map(|(name, _)| name.clone()).collect()
    };
    let (all_was, all_is) = (names(&was), names(&is));
    let mut pairs = BTreeSet::new();
    for before in &was {
        // The one of its name, or that has its elements under a new name.
        let own = |now: &&Dimension| now[0].0 == before[0].0;
        let same = |now: &&Dimension| {
            let elements =
                |all: &Dimension| all[1..].iter().map(|e| e.0.clone()).collect::<Vec<_>>();
            !all_was.contains(&now[0].0) && elements(now) == elements(before)
        };
        let now = is.iter().find(own).or_else(|| is.iter().find(same));
        for ((name, spelled), (new, other)) in before.iter().zip(now.into_iter().flatten()) {
            let is_new = !all_is.contains(name) && !all_was.contains(new);
            if (name == new && spelled != other) || is_new {
                pairs.insert((name, other));
            }
        }
    }
    let pairs = only(pairs.into_iter()).into_iter();
    let pairs = pairs.filter_map(|(name, new)| Some((name.clone(), new?.clone())));
    pairs.collect()
}

/// The name of a dimension and those of its elements, canonical and as they are spelled.
type Dimension = Vec<(String, String)>;
