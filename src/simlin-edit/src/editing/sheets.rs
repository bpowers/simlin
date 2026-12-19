// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The sheets of a diagram read from a Vensim file.
//!
//! A Vensim sketch may have several views, each a sheet of its own, which one
//! diagram holds one below another. An element is on the sheet whose marker is
//! the last before it in the diagram's list (`mdl::sketch_segments`), and a
//! save writes it there. An arrow names its ends by where they are on its own
//! sheet, so one on another sheet than its ends cannot be saved.
//!
//! An edit appends what it adds, which would put it on the last sheet whatever
//! it was drawn beside, so everything that makes an edited diagram of a stored
//! one calls [`put_on_sheets`]. A tool's edit, which is laid out, draws a ghost
//! for an arrow that would run between two sheets (`simlin_layout`); one a
//! person draws so is theirs, and the writer says it cannot save it.

use std::collections::HashMap;

use simlin_base::datamodel::{StockFlow, ViewElement, view_element::Group};

/// The sheet of each element of a diagram, by uid; one of a diagram that has
/// no sheets says nothing of any.
#[derive(Default)]
pub struct Sheets(HashMap<i32, usize>);

impl Sheets {
    /// The sheets of `next`, an edit of `stored`: an element `stored` holds
    /// stays on its own, and a new one is on the sheet of what it is joined to,
    /// or else on the one it is drawn on. Where it is joined to elements of
    /// several, the one it is drawn on decides, and then the first.
    pub fn of<'a>(
        next: impl Iterator<Item = &'a ViewElement> + Clone,
        stored: &StockFlow,
    ) -> Sheets {
        // Sheet 0 is what comes before the first marker; each marker's follows.
        let markers: HashMap<i32, usize> = next
            .clone()
            .filter(|element| marker(element).is_some())
            .zip(1..)
            .map(|(element, sheet)| (element.get_uid(), sheet))
            .collect();
        if markers.is_empty() {
            return Sheets::default();
        }
        let mut sheet_of: HashMap<i32, usize> = HashMap::new();
        let mut current = 0;
        for element in &stored.elements {
            // A sheet whose marker the edit deletes joins the one before it.
            if marker(element).is_some() {
                current = markers.get(&element.get_uid()).copied().unwrap_or(current);
            }
            sheet_of.insert(element.get_uid(), current);
        }
        sheet_of.extend(&markers);
        if next.clone().any(|e| !sheet_of.contains_key(&e.get_uid())) {
            place_new(next, &mut sheet_of);
        }
        Sheets(sheet_of)
    }

    /// Whether one sheet draws both elements, as an arrow between them needs.
    /// Every two elements of a diagram with no sheets are together.
    pub fn together(&self, a: i32, b: i32) -> bool {
        self.0.is_empty()
            || matches!((self.0.get(&a), self.0.get(&b)), (Some(a), Some(b)) if a == b)
    }

    /// Puts a new element on the sheet of another.
    pub fn put_beside(&mut self, uid: i32, other: i32) {
        if let Some(&sheet) = self.0.get(&other) {
            self.0.insert(uid, sheet);
        }
    }
}

/// Puts each element of `next`, an edit of `stored`, on its sheet
/// ([`Sheets::of`]), keeping the order of the elements of each.
pub fn put_on_sheets(next: &mut StockFlow, stored: &StockFlow) {
    let Sheets(sheet_of) = Sheets::of(next.elements.iter(), stored);
    if sheet_of.is_empty() {
        return;
    }
    let key = |element: &ViewElement| (sheet_of[&element.get_uid()], marker(element).is_none());
    if !next.elements.iter().map(key).is_sorted() {
        next.elements.sort_by_cached_key(key);
    }
}

fn marker(element: &ViewElement) -> Option<&Group> {
    match element {
        ViewElement::Group(group) if group.is_mdl_view_marker => Some(group),
        _ => None,
    }
}

/// Gives each of `elements` that `sheet_of` leaves out its sheet.
fn place_new<'a>(
    elements: impl Iterator<Item = &'a ViewElement> + Clone,
    sheet_of: &mut HashMap<i32, usize>,
) {
    let extents = extents(elements.clone(), sheet_of);
    let mut joined: HashMap<i32, Vec<i32>> = HashMap::new();
    let mut join = |a: i32, b: i32| {
        joined.entry(a).or_default().push(b);
        joined.entry(b).or_default().push(a);
    };
    for element in elements.clone() {
        match element {
            ViewElement::Link(link) => join(link.from_uid, link.to_uid),
            // What a ghost stands for may be on any sheet.
            ViewElement::Alias(_) => {}
            _ => {
                for uid in element.referenced_uids() {
                    join(element.get_uid(), uid);
                }
            }
        }
    }

    let mut waiting: Vec<&ViewElement> = elements
        .clone()
        .filter(|e| !matches!(e, ViewElement::Link(_)) && !sheet_of.contains_key(&e.get_uid()))
        .collect();
    while !waiting.is_empty() {
        let neighbors = |element: &ViewElement| -> Vec<usize> {
            let uids = joined.get(&element.get_uid()).into_iter().flatten();
            uids.filter_map(|uid| sheet_of.get(uid).copied()).collect()
        };
        // Whatever is joined to an element with a sheet, before anything that
        // only its place can decide.
        let at = waiting
            .iter()
            .position(|element| !neighbors(element).is_empty())
            .unwrap_or(0);
        let element = waiting.remove(at);
        let neighbors = neighbors(element);
        let drawn_on = nearest(&extents, center(element));
        let sheet = if neighbors.is_empty() || neighbors.contains(&drawn_on) {
            drawn_on
        } else {
            neighbors[0]
        };
        sheet_of.insert(element.get_uid(), sheet);
    }
    // An arrow is on its reader's sheet. Where its other end is on another, no
    // sheet can hold it, and the writer says so.
    for element in elements {
        if let ViewElement::Link(link) = element
            && !sheet_of.contains_key(&link.uid)
        {
            let ends = [link.to_uid, link.from_uid];
            let sheet = ends.iter().find_map(|uid| sheet_of.get(uid).copied());
            sheet_of.insert(link.uid, sheet.unwrap_or(0));
        }
    }
}

/// A sheet's left, top, right and bottom.
type Extent = (f64, f64, f64, f64);

/// Where each sheet that has anything on it is drawn: its marker's box and its
/// elements.
fn extents<'a>(
    elements: impl Iterator<Item = &'a ViewElement>,
    sheet_of: &HashMap<i32, usize>,
) -> HashMap<usize, Extent> {
    let mut extents: HashMap<usize, Extent> = HashMap::new();
    for element in elements {
        let Some(&sheet) = sheet_of.get(&element.get_uid()) else {
            continue;
        };
        let Some((x, y)) = center(element) else {
            continue;
        };
        let (dx, dy) = marker(element).map_or((0.0, 0.0), |m| (m.width / 2.0, m.height / 2.0));
        let grown = extents.entry(sheet).or_insert((x, y, x, y));
        *grown = (
            grown.0.min(x - dx),
            grown.1.min(y - dy),
            grown.2.max(x + dx),
            grown.3.max(y + dy),
        );
    }
    extents
}

/// The sheet `point` is in, or nearest to; the first of several.
fn nearest(extents: &HashMap<usize, Extent>, point: Option<(f64, f64)>) -> usize {
    let (x, y) = point.unwrap_or_default();
    let away = |&(left, top, right, bottom): &Extent| {
        (left - x).max(x - right).max(0.0) + (top - y).max(y - bottom).max(0.0)
    };
    extents
        .iter()
        .min_by(|(a, one), (b, other)| away(one).total_cmp(&away(other)).then(a.cmp(b)))
        .map_or(0, |(sheet, _)| *sheet)
}

fn center(element: &ViewElement) -> Option<(f64, f64)> {
    match element {
        ViewElement::Aux(e) => Some((e.x, e.y)),
        ViewElement::Stock(e) => Some((e.x, e.y)),
        ViewElement::Flow(e) => Some((e.x, e.y)),
        ViewElement::Module(e) => Some((e.x, e.y)),
        ViewElement::Alias(e) => Some((e.x, e.y)),
        ViewElement::Cloud(e) => Some((e.x, e.y)),
        ViewElement::Group(e) => Some((e.x, e.y)),
        ViewElement::Link(_) => None,
    }
}

#[cfg(test)]
#[path = "sheets_tests.rs"]
mod sheets_tests;
