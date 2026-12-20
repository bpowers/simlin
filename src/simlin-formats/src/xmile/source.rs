// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An XML text taken apart without being changed: where each element, its tags
//! and its attributes are written, so that a part of it can be replaced and
//! every other byte stays.

use std::borrow::Cow;
use std::ops::Range;

use quick_xml::events::Event;
use quick_xml::events::attributes::Attribute;
use quick_xml::name::QName;
use quick_xml::{Reader, XmlVersion};

/// A text and the elements it holds, in the order they start. An element is
/// known by its place in that order.
pub(super) struct Source<'a> {
    pub text: &'a str,
    elements: Vec<Element>,
}

struct Element {
    start_tag: Range<usize>,
    /// None for an element that is one tag, `<a/>`.
    end_tag: Option<Range<usize>>,
    /// The first element after it that is not inside it.
    next: usize,
}

impl<'a> Source<'a> {
    /// None for a text that is not one well-formed element with what may
    /// stand around it. It is taken apart by the parser the XMILE reader reads
    /// with, and without recursion.
    pub fn read(text: &'a str) -> Option<Source<'a>> {
        // The parser does not count a byte-order mark.
        let mark = text.len() - text.trim_start_matches('\u{feff}').len();
        let mut reader = Reader::from_str(&text[mark..]);
        let mut elements: Vec<Element> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        loop {
            let from = mark + reader.buffer_position() as usize;
            let event = reader.read_event().ok()?;
            let tag = from..mark + reader.buffer_position() as usize;
            match event {
                Event::Start(_) | Event::Empty(_) => {
                    if open.is_empty() && !elements.is_empty() {
                        return None;
                    }
                    let next = elements.len() + 1;
                    if matches!(event, Event::Start(_)) {
                        open.push(next - 1);
                    }
                    elements.push(Element {
                        start_tag: tag,
                        end_tag: None,
                        next,
                    });
                }
                Event::End(_) => {
                    let next = elements.len();
                    let element = &mut elements[open.pop()?];
                    element.end_tag = Some(tag);
                    element.next = next;
                }
                Event::Eof => break,
                _ => {}
            }
        }
        (open.is_empty() && !elements.is_empty()).then_some(Source { text, elements })
    }

    pub const ROOT: usize = 0;

    /// Every element, in the order they start.
    pub fn all(&self) -> Range<usize> {
        0..self.elements.len()
    }

    /// Whether `e` is one tag, `<a/>`.
    pub fn is_one_tag(&self, e: usize) -> bool {
        self.elements[e].end_tag.is_none()
    }

    pub fn start_tag(&self, e: usize) -> Range<usize> {
        self.elements[e].start_tag.clone()
    }

    /// From the start of an element's first tag to the end of its last.
    pub fn outer(&self, e: usize) -> Range<usize> {
        let Element {
            start_tag, end_tag, ..
        } = &self.elements[e];
        start_tag.start..end_tag.as_ref().unwrap_or(start_tag).end
    }

    /// What is between an element's tags.
    pub fn inner(&self, e: usize) -> Range<usize> {
        let Element {
            start_tag, end_tag, ..
        } = &self.elements[e];
        start_tag.end..end_tag.as_ref().map_or(start_tag.end, |tag| tag.start)
    }

    /// The element as it is written.
    pub fn written(&self, e: usize) -> &'a str {
        &self.text[self.outer(e)]
    }

    /// The first element after `e` that is not inside it.
    pub fn next(&self, e: usize) -> usize {
        self.elements[e].next
    }

    pub fn children(&self, e: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.elements[e].next;
        let first = (e + 1 < end).then_some(e + 1);
        std::iter::successors(first, move |&child| {
            Some(self.elements[child].next).filter(|&next| next < end)
        })
    }

    /// The first child of `e` with a tag of this name, whatever its prefix.
    pub fn child(&self, e: usize, name: &str) -> Option<usize> {
        self.children(e).find(|&child| self.tag(child) == name)
    }

    /// Where the name in an element's tags is, with its prefix.
    fn name(&self, e: usize) -> Range<usize> {
        let Range { start, end } = self.start_tag(e);
        let rest = &self.text[start + 1..end];
        let length = rest.find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>');
        start + 1..start + 1 + length.unwrap_or(rest.len())
    }

    /// An element's name as it is written, with its prefix.
    pub fn full_tag(&self, e: usize) -> &'a str {
        &self.text[self.name(e)]
    }

    /// An element's name without its prefix, which is all the reader reads of
    /// it.
    pub fn tag(&self, e: usize) -> &'a str {
        local(self.full_tag(e))
    }

    /// Where the names and the values of an element's attributes are. A piece
    /// that is no attribute ends them.
    pub fn attributes(&self, e: usize) -> Vec<(Range<usize>, Range<usize>)> {
        let Range { end, .. } = self.start_tag(e);
        let mut found = Vec::new();
        let mut at = self.name(e).end;
        while let Some(equals) = self.text[at..end].find('=') {
            let name = &self.text[at..at + equals];
            let start = at + name.len() - name.trim_start().len();
            let name = start..start + name.trim().len();
            let after = &self.text[at + equals + 1..end];
            let quoted = after.trim_start();
            let Some(quote) = quoted.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                break;
            };
            let from = end - quoted.len() + 1;
            let Some(length) = self.text[from..end].find(quote) else {
                break;
            };
            found.push((name, from..from + length));
            at = from + length + 1;
        }
        found
    }

    /// Where an attribute is, whatever its prefix: its name and its value.
    pub fn attribute(&self, e: usize, name: &str) -> Option<(Range<usize>, Range<usize>)> {
        let mut all = self.attributes(e).into_iter();
        all.find(|(found, _)| local(&self.text[found.clone()]) == name)
    }

    /// What an attribute says.
    pub fn value(&self, e: usize, name: &str) -> Option<Cow<'a, str>> {
        self.attribute(e, name)
            .map(|(_, value)| self.decoded(value))
    }

    /// What the attribute value written at a place says; one that does not
    /// unescape is taken as it is.
    pub fn decoded(&self, value: Range<usize>) -> Cow<'a, str> {
        let raw = &self.text[value];
        let attribute = Attribute {
            key: QName(""),
            value: Cow::Borrowed(raw),
        };
        let normal = attribute.normalized_value(XmlVersion::default());
        normal.unwrap_or(Cow::Borrowed(raw))
    }

    /// The text directly in an element, less any comment and what is inside its
    /// children.
    pub fn text_of(&self, e: usize) -> String {
        let mut reader = Reader::from_str(&self.text[self.inner(e)]);
        let mut depth = 0;
        let mut text = String::new();
        while let Ok(event) = reader.read_event() {
            match event {
                Event::Eof => break,
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                _ if depth > 0 => {}
                Event::Text(piece) => text.push_str(&piece),
                Event::CData(piece) => text.push_str(&piece),
                Event::GeneralRef(reference) => match reference.resolve_char_ref() {
                    Ok(Some(c)) => text.push(c),
                    _ => {
                        let name: &str = &reference;
                        match quick_xml::escape::resolve_predefined_entity(name) {
                            Some(c) => text.push_str(c),
                            None => text.push_str(&format!("&{name};")),
                        }
                    }
                },
                _ => {}
            }
        }
        text
    }
}

/// A name without its prefix.
pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}
