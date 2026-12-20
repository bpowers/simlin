// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which variables an edited project has under another name than its file does.
//!
//! A save into a file is given the project and the file and no list of the edits
//! made between, so a rename is told from what it leaves: one name gone, another
//! come, and all around them the same.
//!
//! So it is a guess, and it bears on what only the file knows of the variable: a
//! graph that plots it, a range for its slider. What the project knows is written
//! either way, and read back, so a wrong guess never changes the model. It costs
//! this:
//! - a variable taken for another renamed keeps the other's unread parts, and a
//!   graph of the other shows it, with nothing said;
//! - a rename that is not seen is a variable deleted and one made. The unread
//!   parts go, and the save says what still names the old one.
//!
//! The first is the worse, so where the signs disagree it is no rename.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::mem::discriminant;

use simlin_base::canonicalize;
use simlin_base::datamodel::{Model, Project, Variable, View, ViewElement, canonical_model_name};
use simlin_base::lexer::{Lexer, Token};

/// The variables of one model that are not under the same name before and after.
/// Names are canonical.
#[derive(Default)]
pub(crate) struct Renames {
    /// A variable's name before, and its name after as the project spells it.
    pub renamed: HashMap<String, String>,
    /// The variables that are gone.
    pub deleted: HashSet<String>,
}

impl Renames {
    /// The canonical name after an edit of the variable with this canonical name
    /// before it.
    pub fn follow(&self, name: &str) -> String {
        let renamed = self.renamed.get(name).map(|name| canonicalize(name));
        renamed.map_or_else(|| name.to_string(), |name| name.into_owned())
    }
}

/// The renames of each model that both projects have, by its canonical name.
pub(crate) fn renames(before: &Project, after: &Project) -> HashMap<String, Renames> {
    let named = |m: &Model| canonical_model_name(&m.name).into_owned();
    let after: HashMap<String, &Model> = after.models.iter().map(|m| (named(m), m)).collect();
    let both = before.models.iter().filter_map(|m| {
        let name = named(m);
        let renames = of_model(m, after.get(&name)?);
        Some((name, renames))
    });
    both.collect()
}

type Variables<'a> = BTreeMap<String, &'a Variable>;

fn variables(model: &Model) -> Variables<'_> {
    let named = |v| (canonicalize(Variable::get_ident(v)).into_owned(), v);
    model.variables.iter().map(named).collect()
}

fn of_model(before: &Model, after: &Model) -> Renames {
    let (was, is) = (variables(before), variables(after));
    let mut found = Found {
        gone: was.iter().filter(|(n, _)| !is.contains_key(*n)).collect(),
        come: is.iter().filter(|(n, _)| !was.contains_key(*n)).collect(),
        renamed: BTreeMap::new(),
    };
    found.by_use(&was, &is);
    found.by_definition(before, after);
    let spelled = |name: String| is[&name].get_ident().to_string();
    Renames {
        deleted: found.gone.into_keys().cloned().collect(),
        renamed: found
            .renamed
            .into_iter()
            .map(|(from, to)| (from, spelled(to)))
            .collect(),
    }
}

struct Found<'a> {
    /// The variables that have no fellow yet.
    gone: BTreeMap<&'a String, &'a &'a Variable>,
    come: BTreeMap<&'a String, &'a &'a Variable>,
    renamed: BTreeMap<String, String>,
}

impl Found<'_> {
    fn pair(&mut self, from: &str, to: &str) {
        let (from, to) = (from.to_string(), to.to_string());
        if let (Some(was), Some(is)) = (self.gone.get(&from), self.come.get(&to))
            && discriminant(**was) == discriminant(**is)
        {
            self.gone.remove(&from);
            self.come.remove(&to);
            self.renamed.insert(from, to);
        }
    }

    /// One that equations read where they read the other, with nothing else in
    /// them changed, and that they agree on: a variable that two have taken the
    /// place of, or one that has taken the place of two, was not renamed.
    fn by_use(&mut self, was: &Variables, is: &Variables) {
        let mut pairs = BTreeSet::new();
        for (name, was) in was {
            let Some(is) = is.get(name) else { continue };
            let (was, is) = (was.expression_texts(), is.expression_texts());
            if was.len() != is.len() {
                continue;
            }
            for ((_, was), (_, is)) in was.iter().zip(&is) {
                pairs.extend(names_that_differ(was, is).into_iter().flatten());
            }
        }
        pairs.retain(|(from, to)| self.gone.contains_key(from) && self.come.contains_key(to));
        let of_one = only(pairs.iter().map(|(from, to)| (to, from)));
        for (from, to) in only(pairs.iter().map(|(from, to)| (from, to))) {
            if let Some(to) = to
                && of_one[to].is_some()
            {
                self.pair(from, to);
            }
        }
    }

    /// The only one that is defined as the only other was: of those in one place, by
    /// what they compute, then of all, unless a view draws both, in two places. The
    /// place alone says nothing, since the layout may give a new variable that of a
    /// deleted one.
    fn by_definition(&mut self, before: &Model, after: &Model) {
        let (was, is) = (places(before), places(after));
        for by_place in [true, false] {
            let known_by = |name: &str, variable: &Variable, places: &Places| {
                let place = places.get(name).filter(|_| by_place).copied();
                if place.is_some() {
                    let computes = match variable {
                        Variable::Module(module) => module.model_name.clone(),
                        _ => format!("{:?}", variable.expression_texts()),
                    };
                    return (place, computes);
                }
                let mut variable = variable.clone();
                variable.set_ident(String::new());
                (place, format!("{variable:?}"))
            };
            let all = |all: &BTreeMap<&String, &&Variable>, places| {
                only(
                    all.iter()
                        .map(|(n, v)| (known_by(n, v, places), n.to_string())),
                )
            };
            let come = all(&self.come, &is);
            for (known_by, from) in all(&self.gone, &was) {
                if let (Some(from), Some(Some(to))) = (from, come.get(&known_by))
                    && (by_place || !(was.contains_key(&from) && is.contains_key(to)))
                {
                    self.pair(&from, to);
                }
            }
        }
    }
}

/// What each key has, None where several do.
fn only<K: Hash + Eq, V>(all: impl Iterator<Item = (K, V)>) -> HashMap<K, Option<V>> {
    let mut only = HashMap::new();
    for (key, value) in all {
        let place = only.entry(key);
        place.and_modify(|v| *v = None).or_insert(Some(value));
    }
    only
}

/// Where each variable that a view draws is first drawn, by its canonical name.
type Places = HashMap<String, (u64, u64)>;

fn places(model: &Model) -> Places {
    let mut places = Places::new();
    for View::StockFlow(view) in &model.views {
        for element in view.elements.iter() {
            let (name, x, y) = match element {
                ViewElement::Aux(e) => (&e.name, e.x, e.y),
                ViewElement::Stock(e) => (&e.name, e.x, e.y),
                ViewElement::Flow(e) => (&e.name, e.x, e.y),
                ViewElement::Module(e) => (&e.name, e.x, e.y),
                ViewElement::Link(_)
                | ViewElement::Alias(_)
                | ViewElement::Cloud(_)
                | ViewElement::Group(_) => continue,
            };
            let place = places.entry(canonicalize(name).into_owned());
            place.or_insert((x.to_bits(), y.to_bits()));
        }
    }
    places
}

/// The names at each place where two equations have other names, None when they
/// differ in anything else.
pub(crate) fn names_that_differ(was: &str, is: &str) -> Option<Vec<(String, String)>> {
    let read = |text| Lexer::new(text).collect::<Result<Vec<_>, _>>().ok();
    let (was, is) = (read(was)?, read(is)?);
    if was.len() != is.len() {
        return None;
    }
    let mut differ = Vec::new();
    for ((_, was, _), (_, is, _)) in was.iter().zip(&is) {
        if was == is {
            continue;
        }
        let (Token::Ident(was), Token::Ident(is)) = (was, is) else {
            return None;
        };
        let (was, is) = (canonicalize(was), canonicalize(is));
        differ.push((was.into_owned(), is.into_owned()));
    }
    Some(differ)
}
