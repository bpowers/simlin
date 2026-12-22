// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The edits that bring a Vensim file to an edited project ([`edits`]).
//!
//! Three texts: the file, what the writer makes of the project that the file holds,
//! and what it makes of the edited one. Where the last two are alike the file keeps
//! its bytes, where they differ it takes the edit, and what only the file has stays,
//! a comment or a graph or the range of a unit.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use simlin_base::canonicalize;

use super::settings::PostEquationParser;
use super::sketch_into;
use super::source::{Defines, Key, Place, Source, Written, left_hand_side, reworded, words};
use super::writer::ExportWarning;
use crate::edits::Edit;

/// What a sketch ends with, and the settings follow.
const SKETCH_END: &str = "///---\\\\\\";

/// What the writer makes of a project, and its entries.
pub(super) struct Text {
    pub text: String,
    pub entries: Vec<Written>,
}

impl Text {
    pub fn of(text: String) -> Option<Text> {
        let entries = Written::all(&text)?;
        Some(Text { text, entries })
    }

    /// The sketch, and the settings after it.
    fn rest(&self) -> (&str, &str) {
        let from = self.text.find("\\\\\\---///").unwrap_or(self.text.len());
        let rest = &self.text[from..];
        rest.split_at(rest.find(SKETCH_END).unwrap_or(rest.len()))
    }

    /// Whether the two say the same of a model, and draw the same where `is_drawn`. The
    /// order of the dimensions is not compared, since the reader puts one that is another
    /// name for a dimension elsewhere.
    pub fn says(&self, other: &Text, is_drawn: bool) -> bool {
        let sorted = |text: &Text| {
            let mut all: Vec<Written> = text.entries.clone();
            all.sort_by(|a, b| (&a.place, &a.defines).cmp(&(&b.place, &b.defines)));
            all
        };
        (!is_drawn || self.draws_as(other))
            && self.rest().1 == other.rest().1
            && sorted(self) == sorted(other)
    }

    pub fn draws_as(&self, other: &Text) -> bool {
        sketch_into::draws_as(self.rest().0, other.rest().0)
    }
}

/// Whether the sketch of a file is of a version that the reader passes over, which stays
/// as it is.
pub(super) fn has_unread_sketch(file: &Source<'_>) -> bool {
    let is = |line: &str, version: &str| line.starts_with(version);
    let mut lines = file.text[file.end..].lines();
    let first =
        lines.find(|line| is(line, "V") && line[1..].starts_with(|c: char| c.is_ascii_digit()));
    first.is_some_and(|line| !is(line, "V300") && !is(line, "V364"))
}

/// The edits of `file` that are between `was`, what the writer makes of it, and `is`, and
/// what is to be said of them; None where there is no telling how to make them. An
/// equation that is another now keeps the file's words around the edit, or is written
/// `wholly` as the writer has it.
pub(super) fn edits(
    file: &Source<'_>,
    was: &Text,
    is: &Text,
    wholly: bool,
) -> Option<(Vec<Edit>, Vec<ExportWarning>)> {
    let mut merge = Merge::new(file, is, wholly);
    merge.entries(&was.entries, &is.entries)?;
    merge.settings(&was.text, &is.text)?;
    let ((sketch_was, _), (sketch, settings)) = (was.rest(), is.rest());
    let rest = &file.text[file.end..];
    if sketch != sketch_was && !has_unread_sketch(file) {
        if let views @ [_, ..] = &sketch_into::views(rest)[..] {
            let edits = sketch_into::edits(rest, views, sketch_was, sketch)?;
            let of_file = |(at, new): Edit| (file.end + at.start..file.end + at.end, new);
            merge.edits.extend(edits.into_iter().map(of_file));
        } else {
            let (end, new) = match rest.find(SKETCH_END) {
                Some(end) => (end, sketch.to_string()),
                None => (rest.len(), ["\n", sketch, settings].concat()),
            };
            merge.edits.push((file.end..file.end + end, new));
        }
    }
    Some((merge.edits, merge.said))
}

/// The edits of the dimensions alone; None where they are as they were. What an equation of
/// the file says is another thing once they are edited.
pub(super) fn edits_of_dimensions(file: &Source<'_>, was: &Text, is: &Text) -> Option<Vec<Edit>> {
    let of = |text: &Text| -> Vec<Written> {
        let is_one = |e: &&Written| matches!(e.defines, Defines::Dimension(_));
        text.entries.iter().filter(is_one).cloned().collect()
    };
    let mut merge = Merge::new(file, is, false);
    merge.entries(&of(was), &of(is))?;
    Some(merge.edits).filter(|edits| !edits.is_empty())
}

struct Merge<'a> {
    file: &'a Source<'a>,
    wholly: bool,
    /// The elements of each dimension as they are now.
    dimensions: HashMap<String, Vec<String>>,
    edits: Vec<Edit>,
    said: Vec<ExportWarning>,
}

/// The entries of each thing in the file, in what the writer makes of it, and in what it
/// makes of the project.
type Entries = BTreeMap<Key, [Vec<usize>; 3]>;

impl<'a> Merge<'a> {
    fn new(file: &'a Source<'a>, is: &Text, wholly: bool) -> Merge<'a> {
        let elements = |e: &Written| match &e.defines {
            Defines::Dimension(name) => {
                let elements = e.elements()?.into_iter().map(|(_, spelled)| spelled);
                Some((name.clone(), elements.collect()))
            }
            _ => None,
        };
        Merge {
            file,
            wholly,
            dimensions: is.entries.iter().filter_map(elements).collect(),
            edits: Vec::new(),
            said: Vec::new(),
        }
    }

    fn entries(&mut self, was: &[Written], is: &[Written]) -> Option<()> {
        let mut all: Entries = BTreeMap::new();
        let mut add = |place: &Place, defines: &Defines, of: usize, n: usize| {
            all.entry((place.0.clone(), defines.clone())).or_default()[of].push(n);
        };
        for (n, e) in self.file.entries.iter().enumerate() {
            add(&e.place, &e.defines, 0, n);
        }
        for (of, entries) in [(1, was), (2, is)] {
            for (n, e) in entries.iter().enumerate() {
                add(&e.place, &e.defines, of, n);
            }
        }
        let texts = |all: &[Written], at: &[usize]| -> Vec<Written> {
            at.iter().map(|&n| all[n].clone()).collect()
        };
        // In the order the writer writes them, so that what is new in one place is too.
        let mut in_order: Vec<_> = all.iter().collect();
        in_order.sort_by_key(|(_, of)| of[2].first().copied().unwrap_or(usize::MAX));
        // The rates that the reader made flows of, which the file has in their stocks: once
        // one is another it is an entry of its own, and its stock names it.
        let mut own_now: Vec<&str> = Vec::new();
        for ((_, defines), [file, was_at, is_at]) in &all {
            if let (Defines::Variable(name), [], [_, ..]) = (defines, &file[..], &was_at[..])
                && texts(was, was_at) != texts(is, is_at)
            {
                own_now.push(name);
            }
        }
        // The dimensions that have other elements now: a list of numbers over one, say, is
        // another where the writer has an equation for each.
        let differs = |(_, [_, was_at, is_at]): &(&Key, &[Vec<usize>; 3])| {
            texts(was, was_at) != texts(is, is_at)
        };
        let dimensions: Vec<&str> = all
            .iter()
            .filter(differs)
            .filter_map(|(key, _)| match &key.1 {
                Defines::Dimension(name) => Some(&**name),
                _ => None,
            })
            .collect();
        for (key, [file, was_at, is_at]) in in_order {
            let (mut was, now) = (texts(was, was_at), texts(is, is_at));
            let names_one = |e: &&mut Written| {
                let words = words(&e.definition).unwrap_or_default();
                words.iter().any(|(_, says)| own_now.contains(&&**says))
            };
            for e in was
                .iter_mut()
                .filter(names_one)
                .filter(|_| !file.is_empty())
            {
                e.definition.clear();
            }
            // So is a dimension that is another name of one, or has it for a part.
            let is_over_one = file.iter().any(|&n| {
                let e = &self.file.entries[n];
                let text = &self.file.text[e.definition.clone()];
                match key.1 {
                    Defines::Dimension(_) => words(text)
                        .unwrap_or_default()
                        .iter()
                        .skip(1)
                        .any(|(_, says)| dimensions.contains(&&**says)),
                    _ => {
                        e.subscripts
                            .split(' ')
                            .any(|name| dimensions.contains(&name))
                            && !self.is_one_to_one(file, &was)
                    }
                }
            });
            match (&file[..], &is_at[..]) {
                _ if was == now && (now.is_empty() || !is_over_one) => {}
                // No edit of a host is of a group, whose name the reader has with a number
                // where a variable has that name, or of what a macro is given.
                _ if key.1 == Defines::Group => {}
                _ if key.1 == Defines::Macro => return None,
                (file, []) => file.iter().for_each(|&n| self.remove(n)),
                ([], [first, ..]) => self.insert(*first, is, &now, &all),
                (file, _) if is_over_one => self.replace(file, &now),
                (file, _) => self.entry(file, &was, &now),
            }
        }
        Some(())
    }

    /// Whether the entries of a variable are of the same elements as those of the writer.
    fn is_one_to_one(&self, file: &[usize], written: &[Written]) -> bool {
        let mut own: Vec<_> = file
            .iter()
            .map(|&n| &self.file.entries[n].subscripts)
            .collect();
        let mut others: Vec<_> = written.iter().map(|e| &e.subscripts).collect();
        own.sort_unstable();
        others.sort_unstable();
        own == others
    }

    /// Entries with one for each number of a list, as a file can have them too.
    fn by_element(&self, all: &[Written]) -> Vec<Written> {
        let mut each = Vec::new();
        for e in all {
            match self.numbers(e) {
                Some(numbers) => each.extend(numbers),
                None => each.push(e.clone()),
            }
        }
        each
    }

    fn numbers(&self, e: &Written) -> Option<Vec<Written>> {
        let (left, list) = e.definition.split_once('=')?;
        let (name, subscripts) = left.trim().strip_suffix(']')?.split_once('[')?;
        let list = list.trim().trim_end_matches(';').split([',', ';']);
        let list: Vec<&str> = list.map(str::trim).collect();
        let is_number = |text: &&str| text.parse::<f64>().is_ok();
        let mut elements = vec![String::new()];
        for name in subscripts.split(',').map(str::trim) {
            let own = self.dimensions.get(&*canonicalize(name));
            let own = own.map_or(vec![name.to_string()], Clone::clone);
            let with = |before: &String| {
                let before = before.clone();
                own.iter()
                    .map(move |own| format!("{before},{own}"))
                    .collect::<Vec<_>>()
            };
            elements = elements.iter().flat_map(with).collect();
        }
        if list.len() < 2 || elements.len() != list.len() || !list.iter().all(is_number) {
            return None;
        }
        let one = |(element, number): (&String, &&str)| {
            let definition = format!("{name}[{}] = {number}", &element[1..]);
            let subscripts = left_hand_side(&definition)?.1;
            Some(Written {
                subscripts,
                definition,
                ..e.clone()
            })
        };
        elements.iter().zip(&list).map(one).collect()
    }

    /// An array that the file reads from other files has their numbers for its own once an
    /// equation of it is another.
    fn warn_of_data(&mut self, n: usize) {
        let text = &self.file.text[self.file.entries[n].definition.clone()];
        if text.to_ascii_uppercase().contains("GET DIRECT") {
            let name = words(text).and_then(|words| Some(words.first()?.0.clone()));
            self.said.push(ExportWarning::new(format!(
                "'{}' was read from other files, and has the numbers that were there in its own \
                 equation now",
                &text[name.unwrap_or_default()]
            )));
        }
    }

    /// Puts what the writer makes of a variable in the place of all that the file has of
    /// it, but for what no model keeps, the range of its unit and whether it is used.
    fn replace(&mut self, file: &[usize], now: &[Written]) {
        file.iter().for_each(|&n| self.warn_of_data(n));
        let mut now = now.to_vec();
        let entries = &self.file.entries;
        let range = |&n: &usize| unit_of(self.file.field(&entries[n].units)).1;
        if let (Some(last), Some(range)) = (
            now.last_mut(),
            file.iter().map(range).find(|range| !range.is_empty()),
        ) {
            last.units = format!("{} {range}", last.units).trim().to_string();
        }
        self.edits.push((entries[file[0]].at.clone(), joined(&now)));
        file[1..].iter().for_each(|&n| self.remove(n));
    }

    /// Makes the edits between `was` and `now`, the entries of one variable or dimension,
    /// in those of the file: in each its own, or in the place of them all where they are
    /// not of the same elements.
    fn entry(&mut self, file: &[usize], was: &[Written], all_now: &[Written]) {
        let now = all_now;
        let single = file.len() == 1 && now.len() == 1;
        let is_one_to_one = single || self.is_one_to_one(file, now);
        let (was, now) = match is_one_to_one {
            true => (was.to_vec(), now.to_vec()),
            false => (self.by_element(was), self.by_element(now)),
        };
        let own = |e: &Written| {
            let is_own = |n: &&usize| self.file.entries[**n].subscripts == e.subscripts;
            file.iter().find(is_own).copied()
        };
        let before = |e: &Written| {
            let same = was.iter().find(|w| w.subscripts == e.subscripts);
            let same = same.filter(|_| own(e).is_some());
            let same = same.or(was.first().filter(|_| single && was.len() == 1));
            let text = same.map(|w| &*w.definition).filter(|_| !self.wholly);
            text.filter(|text| !text.is_empty())
        };
        // Those that are as they were can be together in the file, as in `x[Rest] = 0`.
        let is_as_it_was = |e: &Written| {
            let same =
                |w: &Written| (&w.subscripts, &w.definition) == (&e.subscripts, &e.definition);
            !is_one_to_one && was.iter().any(same)
        };
        let others: Vec<_> = now
            .iter()
            .filter(|e| !is_as_it_was(e) && before(e) != Some(&*e.definition))
            .map(|e| (own(e), before(e), e))
            .collect();
        let is_kept = |w: &Written| now.iter().any(|e| e.subscripts == w.subscripts);
        let is_each_own = || others.iter().all(|other| other.0.is_some());
        if !is_one_to_one && !(is_each_own() && was.iter().all(is_kept)) {
            return self.replace(file, all_now);
        }
        let mut edits = Vec::new();
        for (own, before, e) in others {
            let n = own.unwrap_or(file[0]);
            let at = self.file.entries[n].definition.clone();
            let new = reworded(&self.file.text[at.clone()], before, &e.definition);
            edits.push((n, at, new));
        }
        for (n, at, new) in edits {
            self.warn_of_data(n);
            self.edits.push((at, new));
        }

        // The units and the note of a variable are those of the last entry that has any,
        // by the reader's rule, and others can say the same unit.
        let has = |n: &&usize| {
            let e = &self.file.entries[**n];
            !self.file.field(&e.units).is_empty() || !self.file.field(&e.note).is_empty()
        };
        let carrier = file.iter().rev().find(has).or(file.last()).copied();
        let of = |all: &[Written], field: fn(&Written) -> &String| {
            let mut all = all.iter().rev().map(field);
            all.find(|text| !text.is_empty())
                .cloned()
                .unwrap_or_default()
        };
        let (units_were, units) = (of(&was, |e| &e.units), of(&now, |e| &e.units));
        let (note_was, note) = (of(&was, |e| &e.note), of(&now, |e| &e.note));
        for &n in file {
            let is_carrier = Some(n) == carrier;
            let own = unit_of(self.file.field(&self.file.entries[n].units)).0;
            let has_unit = is_carrier || (!own.is_empty() && own == units_were);
            let units = Some(&*units).filter(|units| has_unit && *units != units_were);
            let note = Some(&*note).filter(|note| is_carrier && *note != note_was);
            self.set_fields(n, units, note);
        }
    }

    /// Gives an entry units and a note, each where it is another now. A range that the
    /// file gives with the unit stays.
    fn set_fields(&mut self, n: usize, units: Option<&str>, note: Option<&str>) {
        if units.is_none() && note.is_none() {
            return;
        }
        let e = &self.file.entries[n];
        let end = self.file.text[..e.at.end].trim_end_matches('|').len();
        let field = |text: Option<&str>| format!("\n\t~\t{}", text.unwrap_or_default());
        let Some(at) = &e.units else {
            let new = format!("{}{}\n\t", field(units), field(note));
            self.edits.push((end..end, new));
            return;
        };
        if let Some(units) = units {
            let range = unit_of(&self.file.text[at.clone()]).1;
            let new = format!("{} {range}", unit_of(units).0);
            self.edits.push((at.clone(), new.trim().to_string()));
        }
        if let Some(note) = note {
            let new = match &e.note {
                Some(at) => (at.clone(), note.to_string()),
                None => (end..end, field(Some(note)) + "\n\t"),
            };
            self.edits.push(new);
        }
    }

    /// Takes an entry out of the file, and the space before it.
    fn remove(&mut self, n: usize) {
        self.edits.push((self.with_space(n), String::new()));
    }

    fn with_space(&self, n: usize) -> Range<usize> {
        let (at, text) = (self.file.entries[n].at.clone(), self.file.text);
        match text[..at.start].trim_end().len() {
            // The first of a file has the space after it.
            0 => 0..text.len() - text[at.end..].trim_start().len(),
            start => start..at.end,
        }
    }

    /// Puts in what the file has nothing of, `is[at]` and what is of one thing with it, in
    /// its group and after what it follows there in what the writer writes.
    fn insert(&mut self, at: usize, is: &[Written], new: &[Written], all: &Entries) {
        let (place, entries) = (&is[at].place, &self.file.entries);
        // Only a variable is in a group.
        let is_variable = matches!(is[at].defines, Defines::Variable(_));
        let after = is[..at].iter().rev().find_map(|e| {
            let n = *all.get(&(e.place.0.clone(), e.defines.clone()))?[0].last()?;
            let in_place = entries[n].place == *place && e.place == *place;
            ((!is_variable && e.place.0 == place.0) || in_place).then_some(entries[n].at.end)
        });
        let new = joined(new);
        // The first of a group is after its banner.
        let banner = entries.iter().find(|e| is_variable && e.place == *place);
        let banner = banner
            .filter(|e| e.defines == Defines::Group)
            .map(|e| e.at.end);
        let first = entries.iter().position(|e| e.place.0.is_none());
        let first = banner.or(first.map(|n| self.with_space(n).start));
        let (at, new) = match after.or(first) {
            Some(0) => (0, format!("{new}\n\n")),
            Some(at) => (at, format!("\n\n{new}")),
            None => (self.file.end, format!("{new}\n\n")),
        };
        self.edits.push((at..at, new));
    }

    /// Makes the edits between the settings of `was` and `is`: the integration method, and
    /// the times a graph shows, where they were those of the run. No host edits another.
    fn settings(&mut self, was: &str, is: &str) -> Option<()> {
        let lines =
            |text: &str, from: usize| PostEquationParser::new(&text[from..]).setting_lines(text);
        let (text, file) = (self.file.text, lines(self.file.text, self.file.end));
        let (lines_were, lines_are) = (lines(was, 0), lines(is, 0));
        if lines_were.len() != lines_are.len() {
            return None;
        }
        for ((code, was_at), (_, is_at)) in lines_were.into_iter().zip(lines_are) {
            let (was, is) = (&was[was_at], &is[is_at]);
            if was == is {
                continue;
            }
            let mut of_file = file
                .iter()
                .filter(|(c, _)| *c == code)
                .map(|(_, at)| at.clone());
            match code {
                15 => {
                    let at = of_file.next_back()?;
                    let mut fields: Vec<&str> = text[at.clone()].split(',').collect();
                    *fields.get_mut(3)? = is.split(',').nth(3)?;
                    self.edits.push((at, fields.join(",")));
                }
                24..=26 => {
                    let own = of_file.filter(|at| text[at.clone()].trim() == was);
                    self.edits.extend(own.map(|at| (at, is.to_string())));
                }
                _ => return None,
            }
        }
        Some(())
    }
}

/// What the writer makes of one variable: the units and the note are of the last entry.
fn joined(all: &[Written]) -> String {
    let text = |(n, e): (usize, &Written)| match n + 1 == all.len() {
        true => e.text(),
        false => format!("{}\n\t~~|\n", e.definition),
    };
    all.iter().enumerate().map(text).collect()
}

/// A unit, and the range that the file gives with it, `[0,10]`, which no model keeps.
fn unit_of(text: &str) -> (&str, &str) {
    let (unit, range) = text.split_at(text.find('[').unwrap_or(text.len()));
    (unit.trim(), range.trim())
}
