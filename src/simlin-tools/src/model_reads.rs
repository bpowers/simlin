// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What each variable of a model reads, and what reads it.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use simlin_base::datamodel;
use simlin_engine::loops::{LinkPolarity, ModelLink, links_of};
use simlin_engine::simulation::Compilation;

use super::runs::Run;

/// One read of a model, as [`model_reads`] reports it: `to` reads `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelRead {
    pub(crate) from: String,
    pub(crate) to: String,
    /// Whether `to` reads `from` only when the model starts: in a stock's
    /// initial value, in an initial-only equation, or as an `INIT` argument.
    /// Such a read sets where `to` starts and never moves it afterwards, so
    /// it is no causal link and no part of a feedback loop.
    pub(crate) start_only: bool,
    /// Whether `from` is a table `to` looks up (`LOOKUP(from, x)`) and never
    /// reads as a value: the table shapes `to` and is no causal link.
    pub(crate) table: bool,
    /// The stock's or flow's option `to` reads `from` in, when every read of
    /// the pair is in one (a conveyor's transit time, a leak's fraction):
    /// the engine reads it in the special-stock build, outside `to`'s
    /// equation.
    pub(crate) option: Option<datamodel::StockOption>,
    /// Whether every read of the pair is in a text that is no equation yet: the
    /// name is written there, and the equation may read it once it is one.
    pub(crate) unchecked: bool,
}

/// What each variable of a model reads: the one owner of "what does this
/// variable read, and what reads it", for the agent tools' variable records,
/// the `readers` and `reads` citations and the validation battery's reach.
///
/// The loops' graph answers a different question: it holds only what moves a
/// variable from step to step, so a constant a stock starts from, or one read
/// inside `INIT`, has no link out of it. A model still depends on both, and
/// "nothing reads this constant" is false of them.
///
/// What a variable's texts name, a stock's flows and what a module is connected
/// to are the compiler's to say (`simulation::reads`), and with them here is what
/// a stock's or a flow's options name. A name the model
/// does not have (an equation's misspelling, a flow a stock lists that is gone)
/// is the reader's error, which its diagnostics report, not a read of anything.
///
/// A pair is `start_only`, a `table`, of an option or `unchecked` when every
/// read of it is. Sorted by reader, then by what is read.
pub(crate) fn model_reads(
    project: &datamodel::Project,
    model: &datamodel::Model,
) -> Vec<ModelRead> {
    let reads = simlin_engine::simulation::reads(project, &model.name).unwrap_or_default();
    let dimensions = simlin_base::dimensions::DimensionsContext::from(&project.dimensions[..]);
    let mut pairs: BTreeMap<(String, String), ModelRead> = BTreeMap::new();
    let mut note = |read: ModelRead| {
        let is_there = reads.contains_key(&read.from);
        if !is_there {
            return;
        }
        pairs
            .entry((read.to.clone(), read.from.clone()))
            .and_modify(|all| {
                all.start_only &= read.start_only;
                all.table &= read.table;
                all.option = all.option.filter(|o| read.option == Some(*o));
                all.unchecked &= read.unchecked;
            })
            .or_insert(read);
    };
    for var in &model.variables {
        let to = simlin_base::canonicalize(var.get_ident()).into_owned();
        let read = |from: &str| ModelRead {
            from: from.to_string(),
            to: to.clone(),
            start_only: false,
            table: false,
            option: None,
            unchecked: false,
        };
        for (role, text) in var.expression_texts() {
            if let datamodel::ExpressionRole::Option(option) = role {
                for from in names_of_option(&dimensions, text) {
                    note(ModelRead {
                        option: Some(option),
                        ..read(&from)
                    });
                }
            }
        }
        let Some(of) = reads.get(&to) else { continue };
        for r in &of.reads {
            note(ModelRead {
                start_only: r.at_start,
                table: r.is_table,
                unchecked: r.is_garbled,
                ..read(&r.name)
            });
        }
    }
    pairs.into_values().collect()
}

/// The names of variables that the expression of an option has: a read through a
/// module instance is a read of the instance, and a name alone in a subscript's
/// brackets is a read only when no dimension has an element of that name.
fn names_of_option(
    dimensions: &simlin_base::dimensions::DimensionsContext,
    text: &str,
) -> Vec<String> {
    let references = simlin_edit::patch::text_references(text).unwrap_or_default();
    let names = references.into_iter().filter_map(|(site, reference)| {
        let name = reference.as_str();
        let head = name.split('\u{00B7}').next().unwrap_or(name);
        let element = simlin_base::common::CanonicalElementName::from_raw(head);
        let is_element = site == simlin_edit::patch::Site::Index
            && dimensions.is_element_of_any_dimension(&element);
        (!is_element).then(|| head.to_string())
    });
    names.collect()
}

/// The polarity of each causal link of a model, by what is read and its reader, a
/// module as one variable.
pub(crate) type Polarities = Arc<HashMap<(String, String), LinkPolarity>>;

/// The polarities of a model's links. They are what its `current` run shows, and
/// where the run moved nothing by a link what the equation makes of the values it
/// had; with no current run they are what `Compilation::links` says. A read that is no
/// causal link has none: one made only when the model starts, or of a table.
pub(crate) fn polarities(
    project: &datamodel::Project,
    model: &datamodel::Model,
    current: Option<&Run>,
) -> Polarities {
    let made = current.and_then(|run| Some((run, &run.made.as_ref()?.1)));
    let Some((run, history)) = made else {
        return by_link(Compilation::new(project, &model.name).links(project));
    };
    let of_run = || by_link(links_of(history).map_or_else(|_| Vec::new(), |of| of.links));
    run.polarities.get_or_init(of_run).clone()
}

fn by_link(links: Vec<ModelLink>) -> Polarities {
    let head = |name: &str| name.split('\u{b7}').next().unwrap_or(name).to_string();
    let mut all: HashMap<(String, String), LinkPolarity> = HashMap::new();
    for link in links {
        let polarity = all.entry((head(&link.from), head(&link.to)));
        let polarity = polarity.or_insert(link.polarity);
        if *polarity != link.polarity {
            *polarity = LinkPolarity::Unknown;
        }
    }
    Arc::new(all)
}

/// The variables of a model whose reads no reader can know: an expression
/// text of theirs that is no equation. Sorted. A claim that a variable has no
/// reader, or no other, cannot hold over such a model.
pub(crate) fn model_unread_equations(model: &datamodel::Model) -> Vec<String> {
    let is_unread = |v: &&datamodel::Variable| {
        let texts = v.expression_texts();
        let mut texts = texts.iter();
        texts.any(|(_, text)| simlin_edit::patch::text_references(text).is_none())
    };
    let unread = model.variables.iter().filter(is_unread);
    let mut unread: Vec<String> = unread
        .map(|v| simlin_base::canonicalize(v.get_ident()).into_owned())
        .collect();
    unread.sort();
    unread
}

#[cfg(test)]
#[path = "model_reads_tests.rs"]
mod model_reads_tests;
