// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An edited model written into the XMILE file it was opened from.
//!
//! Three texts are walked side by side: the file, what the writer makes of the
//! model as the file holds it (`was`), and what it makes of the edited model
//! (`is`). Where `was` and `is` say the same, nobody edited it and the file
//! keeps its bytes. Where they differ, the file takes what `is` says, in the
//! place where it said the other. What only the file has is something this
//! program does not know, and stays; so nothing here lists what is not known.
//!
//! The walk knows of an element's meaning how to tell it from its siblings
//! ([`identity`]) and the few places where parts say something only together.
//! It need not be right about a file, since the caller reads the result back
//! (`save_into`).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;

use quick_xml::escape::partial_escape;
use simlin_base::canonicalize;
use simlin_base::common::CanonicalElementName;
use simlin_base::datamodel::{Project, canonical_model_name};

use super::as_in_file::as_in_file;
use super::source::{Source, local};
use super::{XML_NS_ISEE, XML_NS_SIMLIN, mentions};
use crate::renames::{Renames, names_that_differ};

/// What a merge is made with.
pub(super) struct Edited<'a> {
    /// The project that the file holds, and the one that is written into it.
    pub before: &'a Project,
    pub after: &'a Project,
    /// Each model's, by its canonical name.
    pub renames: &'a HashMap<String, Renames>,
}

/// `file` with every edit between `was` and `is` made in it, and what is to be
/// said of it; None when they cannot be made there.
pub(super) fn merged(
    file: &str,
    was: &str,
    is: &str,
    edited: &Edited<'_>,
) -> Option<(String, Vec<String>)> {
    let file = Source::read(file)?;
    let (was, is) = as_in_file(&file, was, is, edited)?;
    let (was, is) = (Source::read(&was)?, Source::read(&is)?);
    let (edits, said) = mentions::follow(&file, edited);
    let mut merge = Merge {
        file: &file,
        was: &was,
        is: &is,
        renames: edited.renames,
        model: None,
        edits,
        prefixes: HashMap::new(),
        step: step(&file),
        crlf: file.text.contains("\r\n"),
        refused: false,
    };
    merge.element(Source::ROOT, Some(Source::ROOT), Source::ROOT);
    (!merge.refused).then(|| (with_edits(file.text, merge.edits), said))
}

/// A place in a text and what stands there instead.
pub(super) type Edit = (Range<usize>, String);

/// `text` with its edits made. One inside a place that another takes away goes
/// with it.
pub(super) fn with_edits(text: &str, mut edits: Vec<Edit>) -> String {
    // What is put before a place comes before what the place itself becomes,
    // and what is put in one place stays in the order it was put there.
    edits.sort_by_key(|(at, _)| (at.start, at.end));
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, new) in edits {
        if at.start < done {
            continue;
        }
        out.push_str(&text[done..at.start]);
        out.push_str(&new);
        done = at.end;
    }
    out.push_str(&text[done..]);
    out
}

/// What tells an element from its siblings: its tag, and what it is called or
/// what it joins, names as the engine compares them. `follow` is what became of
/// a name before the edit.
fn identity(source: &Source, e: usize, follow: &dyn Fn(&str) -> String) -> (String, String) {
    let tag = source.tag(e);
    let name = |text: &str| follow(&canonicalize(text));
    let value = |attribute: &str| source.value(e, attribute);
    let id = match tag {
        // A view of another kind is one that is not read.
        "view" => {
            let kind = value("type").unwrap_or("stock_flow".into());
            let kind = kind.trim().to_string();
            let name = value("name").unwrap_or_default();
            return (tag.to_string(), format!("{kind} {name}"));
        }
        "model" => canonical_model_name(&value("name").unwrap_or_default()).into_owned(),
        "element" => {
            let subscript = value("subscript").unwrap_or_default();
            CanonicalElementName::from_subscript(&subscript)
                .as_str()
                .to_string()
        }
        "connector" => {
            let end = |side: &str| {
                let end = source.child(e, side)?;
                Some(match source.child(end, "alias") {
                    Some(alias) => format!("#{}", source.value(alias, "uid").unwrap_or_default()),
                    None => name(&source.text_of(end)),
                })
            };
            format!("{:?} {:?}", end("from"), end("to"))
        }
        "alias" if source.attribute(e, "uid").is_some() => value("uid").unwrap_or_default().into(),
        "inflow" | "outflow" | "var" | "parm" | "alias" => name(&source.text_of(e)),
        // One a tool gave a name has no other fellow for it.
        "gf" => String::new(),
        // The module's own name before the input's may be left out, and so may
        // the period before a name of the root model.
        "connect" | "connect2" => {
            let end = |side| name(value(side).unwrap_or_default().trim_start_matches('.'));
            let to = end("to");
            let input = to.rsplit('\u{b7}').next().unwrap_or_default();
            format!("{input} {}", end("from"))
        }
        _ => {
            let called = ["name", "module", "target", "from", "to", "binding"];
            let called = called.iter().filter_map(|attribute| value(attribute));
            called.map(|text| name(&text) + " ").collect()
        }
    };
    (tag.to_string(), id)
}

/// The elements that take each other's place in a list whose order says
/// something, so that one which is called otherwise than the one it stands
/// where is that one, changed.
const KNOWN_BY_PLACE: &[&str] = &["dim", "elem", "element", "connect"];

/// Lists that `was` and `is` hold in an order of the writer's own, so theirs
/// says nothing about the file's.
const IN_NO_ORDER: &[&str] = &["xmile", "model", "variables"];

struct Merge<'a> {
    file: &'a Source<'a>,
    was: &'a Source<'a>,
    is: &'a Source<'a>,
    renames: &'a HashMap<String, Renames>,
    /// The canonical name of the model the walk is in.
    model: Option<String>,
    edits: Vec<Edit>,
    /// The prefix the file has for each of the writer's own.
    prefixes: HashMap<String, String>,
    /// How much further in the file writes what is in an element.
    step: String,
    /// Whether the file ends its lines as Windows does.
    crlf: bool,
    /// Whether an edit cannot be made in the file.
    refused: bool,
}

impl Merge<'_> {
    /// Makes the edits between `was` and `is` in the file's element `to`.
    fn element(&mut self, to: usize, was: Option<usize>, is: usize) {
        let tag = self.is.tag(is);
        if matches!(tag, "model" | "macro") {
            let name = self.is.value(is, "name").unwrap_or_default();
            self.model = Some(canonical_model_name(&name).into_owned());
        }
        self.attributes(to, was, is);
        if self.is.children(is).next().is_none() {
            let text = |source: &Source<'_>, e: Option<usize>| {
                let e = e.filter(|&e| source.children(e).next().is_none());
                let text = e.map(|e| source.text_of(e));
                // What holds nothing has the end of a line between its tags.
                text.filter(|text| !text.trim().is_empty())
                    .unwrap_or_default()
            };
            let (before, now) = (text(self.was, was), text(self.is, Some(is)));
            if now != before {
                self.set_text(to, &before, &now);
            }
        }
        self.children(to, was, is);
        if let Some(twin) = self.twin(to) {
            self.attributes(twin, was, is);
        }
        // What Stella says of the kind of equation that a variable has, a sum of what
        // is drawn into it or a delay, is of the one it had.
        if let ("stock" | "flow" | "aux", Some(was)) = (tag, was)
            && !same_but_for_names(&equations(self.was, was), &equations(self.is, is))
        {
            self.remove_children(to, &["summing", "delay_aux"]);
        }
        // Older versions of Stella write what each variable reads beside them, which
        // they make from the equations.
        if tag == "variables"
            && was.is_none_or(|was| equations(self.was, was) != equations(self.is, is))
        {
            self.remove_children(to, &["dependencies"]);
        }
    }

    fn remove_children(&mut self, of: usize, tags: &[&str]) {
        let file = self.file;
        let all = file.children(of).filter(|&e| tags.contains(&file.tag(e)));
        all.for_each(|e| self.remove(e));
    }

    /// The `<connect2>` that Stella writes after a `<connect>`, which says the
    /// same but for the period before a name of the root model.
    fn twin(&self, connect: usize) -> Option<usize> {
        let next = self.file.next(connect);
        let id = |e| identity(self.file, e, &str::to_string).1;
        let is_twin = self.file.tag(connect) == "connect"
            && self.file.all().contains(&next)
            && self.file.tag(next) == "connect2"
            && id(next) == id(connect);
        is_twin.then_some(next)
    }

    fn attributes(&mut self, to: usize, was: Option<usize>, is: usize) {
        let named = |source: &Source<'_>, e: usize| -> Vec<(String, String)> {
            let all = source.attributes(e).into_iter();
            all.map(|(name, value)| {
                let name = source.text[name].to_string();
                (name, source.decoded(value).into_owned())
            })
            .collect()
        };
        let before = was.map(|was| named(self.was, was)).unwrap_or_default();
        let now = named(self.is, is);
        for (name, value) in &now {
            let was = before.iter().find(|(n, _)| n == name).map(|(_, v)| v);
            if was != Some(value) {
                let value = match was {
                    Some(was) if matches!(&name[..], "x" | "y") => {
                        self.corner(to, name, was, value)
                    }
                    _ if self.file.tag(to) == "connect2" => {
                        value.trim_start_matches('.').to_string()
                    }
                    _ => value.clone(),
                };
                self.set_attribute(to, name, &value);
            }
        }
        for (name, _) in &before {
            if !now.iter().any(|(n, _)| n == name)
                && let Some((name, value)) = self.file.attribute(to, local(name))
            {
                let before = self.file.text[..name.start].trim_end().len();
                self.edits.push((before..value.end + 1, String::new()));
            }
        }
    }

    /// Where an element is put along one axis, as the file says it. "The x and y
    /// attributes refer to the top left corner" of an object that is given a
    /// width and a height (XMILE 1.0 section 5.1.2), and the writer gives a
    /// stock's centre and no size, so a stock the file gives a size keeps it.
    fn corner(&self, to: usize, axis: &str, was: &str, now: &str) -> String {
        let of_file = |name| self.file.value(to, name)?.trim().parse::<f64>().ok();
        let size = if axis == "x" { "width" } else { "height" };
        let (Some(at), Some(size)) = (of_file(axis), of_file(size)) else {
            return now.to_string();
        };
        let (Ok(was), Ok(now)) = (was.parse::<f64>(), now.parse::<f64>()) else {
            return now.to_string();
        };
        let half = size / 2.0;
        if at + half != was {
            return now.to_string();
        }
        let corner = now - half;
        let near = [corner, corner.next_up(), corner.next_down()];
        // The one that is read back as the place it is.
        let exact = near.into_iter().find(|corner| corner + half == now);
        exact.unwrap_or(corner).to_string()
    }

    fn set_attribute(&mut self, to: usize, name: &str, value: &str) {
        if let Some((_, at)) = self.file.attribute(to, local(name)) {
            let quote = self.file.text[..at.start].chars().next_back();
            self.edits
                .push((at, in_quotes(value, quote.unwrap_or('"'))));
            return;
        }
        let name = self.prefixed(name, false);
        let at = self.end_of_attributes(to);
        self.edits
            .push((at..at, format!(" {name}=\"{}\"", in_quotes(value, '"'))));
    }

    /// Where one more attribute of an element goes.
    fn end_of_attributes(&self, e: usize) -> usize {
        let tag = self.file.start_tag(e);
        let ends = if self.file.is_one_tag(e) { "/>" } else { ">" };
        let before = &self.file.text[tag.start..tag.end - ends.len()];
        tag.start + before.trim_end().len()
    }

    /// Puts other text in an element, which was read to hold `was`. The space the
    /// reader leaves out around it stays, and so does a comment, after the text.
    /// Between the points of a table is what the file has there.
    fn set_text(&mut self, to: usize, was: &str, text: &str) {
        let separator = match self.file.tag(to) {
            "xpts" | "ypts" => self.file.value(to, "sep").filter(|sep| !sep.is_empty()),
            _ => None,
        };
        let text = separator.map_or(Cow::Borrowed(text), |sep| text.replace(',', &sep).into());
        let text = &*text;
        let mut inner = self.file.inner(to);
        let old = &self.file.text[inner.clone()];
        if old.trim() != old && was.trim() == was {
            let start = inner.start + old.len() - old.trim_start().len();
            inner = start..start + old.trim().len();
        }
        let old = &self.file.text[inner.clone()];
        let as_data = old.contains("<![CDATA[") && !text.contains("]]>");
        let mut new = if as_data {
            format!("<![CDATA[{}]]>", self.with_line_ends(text))
        } else {
            self.with_line_ends(&partial_escape(text))
        };
        if self.file.is_one_tag(to) {
            self.open(to, new);
            return;
        }
        let mut rest = old;
        while let Some(start) = rest.find("<!--") {
            let end = rest[start..]
                .find("-->")
                .map_or(rest.len(), |n| start + n + 3);
            new.push_str(&rest[start..end]);
            rest = &rest[end..];
        }
        self.edits.push((inner, new));
    }

    /// A text with the file's ends of lines, which the parser reads as one.
    fn with_line_ends(&self, text: &str) -> String {
        match self.crlf {
            true => text.replace('\n', "\r\n"),
            false => text.to_string(),
        }
    }

    /// Makes the one tag of an element two, with this between them.
    fn open(&mut self, e: usize, inside: String) {
        let end = self.file.start_tag(e).end;
        let tag = self.file.full_tag(e);
        self.edits
            .push((self.end_of_attributes(e)..end, format!(">{inside}</{tag}>")));
    }

    /// Makes the edits between the children of `was` and `is` in those of the
    /// file's element `to`.
    fn children(&mut self, to: usize, was: Option<usize>, is: usize) {
        let of_was: Vec<usize> = was.map_or(Vec::new(), |was| self.was.children(was).collect());
        let of_is: Vec<usize> = self.is.children(is).collect();
        let of_file: Vec<usize> = self.file.children(to).collect();
        let (fellows, taken) = self.fellows(&of_was, &of_is);

        let mut by_identity: HashMap<_, VecDeque<usize>> = HashMap::new();
        for &e in &of_file {
            let id = identity(self.file, e, &|name| self.follow(name));
            by_identity.entry(id).or_default().push_back(e);
        }
        let mut in_file = |id| by_identity.get_mut(&id).and_then(VecDeque::pop_front);
        let known: Vec<Option<usize>> = of_was
            .iter()
            .map(|&e| in_file(identity(self.was, e, &|name| self.follow(name))))
            .collect();
        let here: Vec<Option<usize>> = std::iter::zip(&fellows, &of_is)
            .map(|(fellow, &e)| match fellow {
                Some(fellow) => known[*fellow],
                None => in_file(identity(self.is, e, &str::to_string)),
            })
            .collect();

        for (e, _) in known.iter().zip(&taken).filter(|(_, taken)| !**taken) {
            if let Some(e) = e {
                self.remove(*e);
            }
        }

        let lead = self.lead_of_children(to, &of_file);
        // What is new before the first child the file has, and each child of `is`
        // the file has, with where and what is new after it.
        let mut first = String::new();
        let mut kept: Vec<(usize, usize, String)> = Vec::new();
        for ((&child, fellow), here) in std::iter::zip(&of_is, &fellows).zip(here) {
            let fellow = fellow.map(|at| of_was[at]);
            let same = fellow.is_some_and(|f| self.was.written(f) == self.is.written(child));
            match here {
                Some(e) => {
                    // A pipe's bends are one thing, of which the reader leaves out
                    // those that turn nothing.
                    if !same && self.is.tag(child) == "pts" {
                        let of_e: Vec<usize> = self.file.children(e).collect();
                        let is_one_line = self.lead_of_children(e, &of_e).is_empty();
                        let lead = if is_one_line { "" } else { &lead };
                        let new = self.rendered(child, lead);
                        self.edits.push((self.file.outer(e), new));
                    } else if !same {
                        self.element(e, fellow, child);
                    }
                    kept.push((child, e, String::new()));
                }
                // The file leaves out what it need not say.
                None if same => {}
                // A model of STELLA 10's draft of XMILE holds its variables
                // itself.
                None if self.is.tag(child) == "variables" && self.holds_variables(to) => {
                    self.children(to, fellow, child);
                }
                // A macro that the file writes as one expression, which another tool
                // would go on reading beside what the edit made of it.
                None if self.is.tag(child) == "variables" && self.is.tag(is) == "macro" => {
                    self.refused = true;
                }
                None => {
                    let new = self.rendered(child, &lead);
                    match kept.last_mut() {
                        Some((.., after)) => *after += &format!("{lead}{new}"),
                        None => first += &format!("{new}{lead}"),
                    }
                }
            }
        }

        if !first.is_empty() {
            match (kept.first(), of_file.last()) {
                (Some((_, e, _)), _) => {
                    let at = self.file.outer(*e).start;
                    self.edits.push((at..at, first));
                }
                (None, Some(&last)) => {
                    let at = self.file.outer(last).end;
                    let new = first.strip_suffix(&lead).unwrap_or(&first);
                    self.edits.push((at..at, format!("{lead}{new}")));
                }
                (None, None) => {
                    let end = self::lead(self.file, to);
                    let new = first.strip_suffix(&lead).unwrap_or(&first);
                    let inside = format!("{lead}{new}{end}");
                    if self.file.is_one_tag(to) {
                        self.open(to, inside);
                    } else {
                        self.edits.push((self.file.inner(to), inside));
                    }
                }
            }
        }
        // The lists whose order is another than it was, by the tag they are of; a
        // view is one list, drawn in order. Each place such a list has in the
        // file takes what is in that place of `is`.
        let parent = self.is.tag(is);
        let list = |child: usize| match parent {
            "view" => "",
            _ => self.is.tag(child),
        };
        let mut lists: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (fellow, &child) in fellows.iter().zip(&of_is) {
            if let Some(fellow) = fellow {
                lists.entry(list(child)).or_default().push(*fellow);
            }
        }
        lists.retain(|_, was| !IN_NO_ORDER.contains(&parent) && !was.is_sorted());
        let mut moved: BTreeMap<&str, Vec<(Range<usize>, String)>> = BTreeMap::new();
        for (child, e, after) in kept {
            let place = self.file.outer(e);
            if lists.contains_key(list(child)) {
                moved.entry(list(child)).or_default().push((place, after));
            } else if !after.is_empty() {
                self.edits.push((place.end..place.end, after));
            }
        }
        for all in moved.into_values() {
            let (mut places, after): (Vec<_>, Vec<_>) = all.into_iter().unzip();
            let texts = self.edited(&places);
            places.sort_by_key(|place| place.start);
            let new = texts
                .into_iter()
                .zip(after)
                .map(|(text, after)| text + &after);
            self.edits.extend(places.into_iter().zip(new));
        }
    }

    /// For each child of `is`, the place in `was` of the one that it was, and for
    /// each of `was` whether it is still there.
    fn fellows(&self, was: &[usize], is: &[usize]) -> (Vec<Option<usize>>, Vec<bool>) {
        // One that nothing changed is itself, among others that are called the
        // same; then they are who they are called, in order.
        let follow = |name: &str| self.follow(name);
        let keys = |source: &Source<'_>, all: &[usize], follow: &dyn Fn(&str) -> String| {
            let written = all
                .iter()
                .map(|&e| (String::new(), source.written(e).to_string()));
            let called = all.iter().map(|&e| identity(source, e, follow));
            [written.collect(), called.collect()]
        };
        let (mut fellows, mut taken) = paired(
            keys(self.was, was, &follow),
            keys(self.is, is, &str::to_string),
        );
        for at in 0..is.len() {
            let tag = self.is.tag(is[at]);
            if fellows[at].is_some() || !KNOWN_BY_PLACE.contains(&tag) {
                continue;
            }
            let place = match at.checked_sub(1) {
                None => Some(0),
                Some(before) => fellows[before].map(|before| before + 1),
            };
            if let Some(place) = place.filter(|&p| p < was.len() && !taken[p])
                && self.was.tag(was[place]) == tag
            {
                fellows[at] = Some(place);
                taken[place] = true;
            }
        }
        (fellows, taken)
    }

    /// The name after the edit of a variable of the model the walk is in.
    fn follow(&self, name: &str) -> String {
        let renames = self.model.as_ref().and_then(|m| self.renames.get(m));
        renames.map_or_else(|| name.to_string(), |r| r.follow(name))
    }

    fn holds_variables(&self, model: usize) -> bool {
        let held = |&e: &usize| ["stock", "flow", "aux", "module"].contains(&self.file.tag(e));
        self.file.children(model).any(|e| held(&e))
    }

    /// Takes an element out of the file, with the line it began.
    fn remove(&mut self, e: usize) {
        if let Some(twin) = self.twin(e) {
            self.remove(twin);
        }
        let Range { start, end } = self.file.outer(e);
        self.edits
            .push((start - lead(self.file, e).len()..end, String::new()));
    }

    /// The lead of what is new in an element, which is that of what it has.
    fn lead_of_children(&self, e: usize, children: &[usize]) -> String {
        match children.first() {
            Some(&child) => lead(self.file, child),
            None => match &lead(self.file, e)[..] {
                "" => String::new(),
                lead => format!("{lead}{}", self.step),
            },
        }
    }

    /// An element of `is` as the file writes one that stands `lead` in.
    fn rendered(&mut self, e: usize, lead: &str) -> String {
        let tag = self.prefixed(self.is.full_tag(e), true);
        let mut out = format!("<{tag}");
        for (name, value) in self.is.attributes(e) {
            let name = self.prefixed(&self.is.text[name], false);
            let value = in_quotes(&self.is.decoded(value), '"');
            out.push_str(&format!(" {name}=\"{value}\""));
        }
        let children: Vec<usize> = self.is.children(e).collect();
        let text = self.is.text_of(e);
        if !children.is_empty() {
            out.push('>');
            let inner = match lead {
                "" => String::new(),
                lead => format!("{lead}{}", self.step),
            };
            for child in children {
                out.push_str(&inner);
                out.push_str(&self.rendered(child, &inner));
            }
            out.push_str(&format!("{lead}</{tag}>"));
        } else if text.trim().is_empty() {
            out.push_str("/>");
        } else {
            let text = self.with_line_ends(&partial_escape(text));
            out.push_str(&format!(">{text}</{tag}>"));
        }
        out
    }

    /// The parts of the file at some places, of which none is in another, with
    /// their edits made, which are then done.
    fn edited(&mut self, places: &[Range<usize>]) -> Vec<String> {
        self.edits.sort_by_key(|(at, _)| (at.start, at.end));
        let mut done = vec![false; self.edits.len()];
        let mut texts = Vec::with_capacity(places.len());
        for place in places {
            let first = self.edits.partition_point(|(at, _)| at.start < place.start);
            let of_place = self.edits[first..].iter().enumerate();
            let of_place = of_place.take_while(|(_, (at, _))| at.end <= place.end);
            let mut edits = Vec::new();
            for (n, (at, new)) in of_place {
                done[first + n] = true;
                edits.push((at.start - place.start..at.end - place.start, new.clone()));
            }
            texts.push(with_edits(&self.file.text[place.clone()], edits));
        }
        let mut done = done.into_iter();
        self.edits.retain(|_| !done.next().unwrap_or_default());
        texts
    }

    /// One of the writer's names with the prefix the file has for its namespace,
    /// which is declared if the file has none.
    fn prefixed(&mut self, name: &str, is_tag: bool) -> String {
        let Some((ours, name)) = name.split_once(':') else {
            // The file's own elements may have one.
            let root = self.file.full_tag(Source::ROOT).split_once(':');
            return match root {
                Some((prefix, _)) if is_tag => format!("{prefix}:{name}"),
                _ => name.to_string(),
            };
        };
        if let Some(prefix) = self.prefixes.get(ours) {
            return format!("{prefix}:{name}");
        }
        let uri = match ours {
            "isee" => XML_NS_ISEE,
            _ => XML_NS_SIMLIN,
        };
        let file = self.file;
        let declared: Vec<(&str, String)> = file
            .attributes(Source::ROOT)
            .into_iter()
            .filter_map(|(name, value)| {
                let prefix = file.text[name].strip_prefix("xmlns:")?;
                Some((prefix, file.decoded(value).into_owned()))
            })
            .collect();
        let known = declared
            .iter()
            .find(|(prefix, _)| *prefix == ours)
            .or_else(|| declared.iter().find(|(_, of)| of == uri));
        let prefix = match known {
            Some((prefix, _)) => prefix.to_string(),
            None => {
                let at = self.end_of_attributes(Source::ROOT);
                self.edits
                    .push((at..at, format!(" xmlns:{ours}=\"{uri}\"")));
                ours.to_string()
            }
        };
        self.prefixes.insert(ours.to_string(), prefix.clone());
        format!("{prefix}:{name}")
    }
}

/// For each of `is` the place in `was` of the one with its key, and for each of
/// `was` whether it is one's: by the first keys, then those left by the second. Of
/// several with one key the first is the first's.
pub(super) fn paired<K: Hash + Eq>(
    was: [Vec<K>; 2],
    is: [Vec<K>; 2],
) -> (Vec<Option<usize>>, Vec<bool>) {
    let mut fellows = vec![None; is[0].len()];
    let mut taken = vec![false; was[0].len()];
    for (was, is) in was.into_iter().zip(is) {
        let mut free: HashMap<K, VecDeque<usize>> = HashMap::new();
        for (at, key) in was.into_iter().enumerate().filter(|(at, _)| !taken[*at]) {
            free.entry(key).or_default().push_back(at);
        }
        for (fellow, key) in fellows.iter_mut().zip(is).filter(|(f, _)| f.is_none()) {
            *fellow = free.get_mut(&key).and_then(VecDeque::pop_front);
            if let Some(at) = fellow {
                taken[*at] = true;
            }
        }
    }
    (fellows, taken)
}

/// The equations in an element of the writer's.
fn equations(source: &Source<'_>, e: usize) -> Vec<String> {
    let all = (e..source.next(e)).filter(|&e| source.tag(e) == "eqn");
    all.map(|e| source.text_of(e)).collect()
}

/// Whether some equations are others only in the names in them.
fn same_but_for_names(was: &[String], is: &[String]) -> bool {
    let same = |(was, is): (&String, &String)| was == is || names_that_differ(was, is).is_some();
    was.len() == is.len() && was.iter().zip(is).all(same)
}

/// The end of the line before an element and how far in it stands; empty when
/// something else stands before it on its line.
pub(super) fn lead(file: &Source<'_>, e: usize) -> String {
    let before = &file.text[..file.outer(e).start];
    let blank = &before[before.trim_end_matches([' ', '\t']).len()..];
    let line = &before[..before.len() - blank.len()];
    for end in ["\r\n", "\n"] {
        if line.ends_with(end) {
            return format!("{end}{blank}");
        }
    }
    String::new()
}

/// How much further in than its parent the file writes an element.
fn step(file: &Source<'_>) -> String {
    let Some(first) = file.children(Source::ROOT).next() else {
        return String::new();
    };
    let before = &file.text[..file.outer(first).start];
    before[before.trim_end_matches([' ', '\t']).len()..].to_string()
}

/// A text as the value of an attribute between two of `quote`.
pub(super) fn in_quotes(text: &str, quote: char) -> String {
    let escaped = partial_escape(text).into_owned();
    match quote {
        '\'' => escaped.replace('\'', "&apos;"),
        _ => escaped.replace('"', "&quot;"),
    }
}
