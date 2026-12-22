// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The equations of a Vensim file taken apart without being changed: where each
//! entry is written, its definition, its units and its note, so that a part of one
//! can be replaced and every other byte stays.

use std::ops::Range;

use simlin_base::canonicalize;

use super::lexer::{RawLexer, RawToken};
use super::reader::{PieceKind, pieces};

/// Where an entry is: in the macro with this name, or none, and after the banner of this
/// group. Where a variable is written says which group it is in.
pub(super) type Place = (Option<String>, String);

/// What an entry defines, names as the engine compares them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Defines {
    Dimension(String),
    Variable(String),
    /// A macro's name and parameters, which its body follows.
    Macro,
    Group,
}

/// What an entry is of, wherever it is: a macro's body is its own.
pub(super) type Key = (Option<String>, Defines);

pub(super) struct Entry {
    pub place: Place,
    pub defines: Defines,
    /// What a variable's name is followed by on the left of an equation: its
    /// subscripts, and those it excepts.
    pub subscripts: String,
    /// From its first word to its bar.
    pub at: Range<usize>,
    /// The equation, or what else is before the first `~`.
    pub definition: Range<usize>,
    /// The text of the units and of the note, or where it would be; None for an
    /// entry that has no `~` for it.
    pub units: Option<Range<usize>>,
    pub note: Option<Range<usize>>,
}

pub(super) struct Source<'a> {
    pub text: &'a str,
    pub entries: Vec<Entry>,
    /// Where the equations end, at the marker before the sketch.
    pub end: usize,
}

impl<'a> Source<'a> {
    /// None for a text that is not read as a Vensim file is.
    pub fn read(text: &'a str) -> Option<Source<'a>> {
        let mut entries = Vec::new();
        let (mut in_macro, mut group, mut end) = (None::<String>, String::new(), text.len());
        for piece in pieces(text)? {
            let bar = piece.at.end - usize::from(text[piece.at.clone()].ends_with('|'));
            let (first, second) = (piece.tildes.first().copied(), piece.tildes.get(1).copied());
            // A line that goes on can end an equation, with nothing after it.
            let definition = trimmed(text, piece.at.start..first.unwrap_or(bar));
            let own = text[definition.clone()].trim_end_matches(['\\', ' ', '\t', '\r', '\n']);
            let definition = definition.start..definition.start + own.len();
            let (defines, subscripts) = match piece.kind {
                PieceKind::Entry => left_hand_side(&text[definition.clone()])?,
                // The writer does not write a name of a group with all its marks.
                PieceKind::Group(name) => {
                    group = name
                        .to_lowercase()
                        .replace(|c: char| !c.is_alphanumeric(), "_");
                    (Defines::Group, String::new())
                }
                PieceKind::Macro(name) => {
                    in_macro = Some(canonicalize(&name).into_owned());
                    (Defines::Macro, String::new())
                }
                PieceKind::EndOfMacro => {
                    in_macro = None;
                    continue;
                }
                PieceKind::End => {
                    end = piece.at.start;
                    break;
                }
            };
            let place = match &in_macro {
                Some(name) => (Some(name.clone()), String::new()),
                None => (None, group.clone()),
            };
            entries.push(Entry {
                place,
                defines,
                subscripts,
                definition,
                units: first.map(|at| trimmed(text, at + 1..second.unwrap_or(bar))),
                note: second.map(|at| {
                    let note = trimmed(text, at + 1..bar);
                    match supplementary(&text[note.clone()]) {
                        Some(flag) => trimmed(text, note.start..note.start + flag),
                        None => note,
                    }
                }),
                at: piece.at,
            });
        }
        Some(Source { text, entries, end })
    }

    /// The text of an entry's units or note.
    pub fn field(&self, at: &Option<Range<usize>>) -> &'a str {
        at.clone().map_or("", |at| &self.text[at])
    }
}

/// An entry as the writer writes it.
#[derive(Clone)]
pub(super) struct Written {
    pub place: Place,
    pub defines: Defines,
    pub subscripts: String,
    pub definition: String,
    pub units: String,
    pub note: String,
}

/// Two entries are the same where the reader reads the same: a name is one in any case, and
/// an edit can spell an element as the file does not.
impl PartialEq for Written {
    fn eq(&self, other: &Written) -> bool {
        let of = |e: &Written| {
            let words = words(&e.definition)?.into_iter().map(|word| word.1);
            Some(words.collect::<Vec<_>>())
        };
        let (own, others) = (
            (&self.place, &self.defines, &self.subscripts),
            (&other.place, &other.defines, &other.subscripts),
        );
        (own, &self.units, &self.note) == (others, &other.units, &other.note)
            && (self.definition == other.definition
                || of(self).is_some_and(|words| Some(words) == of(other)))
    }
}

impl Written {
    pub fn all(text: &str) -> Option<Vec<Written>> {
        let source = Source::read(text)?;
        let of = |e: &Entry| Written {
            place: e.place.clone(),
            defines: e.defines.clone(),
            subscripts: e.subscripts.clone(),
            definition: text[e.definition.clone()].to_string(),
            units: source.field(&e.units).to_string(),
            note: source.field(&e.note).to_string(),
        };
        Some(source.entries.iter().map(of).collect())
    }

    pub fn text(&self) -> String {
        let (definition, units, note) = (&self.definition, &self.units, &self.note);
        format!("{definition}\n\t~\t{units}\n\t~\t{note}\n\t|")
    }

    /// The first word, which is the name of what is defined.
    pub fn name(&self) -> Option<&str> {
        let (at, _) = each_word(&self.definition).next()??;
        Some(&self.definition[at])
    }

    /// The elements of a dimension, canonical and as they are spelled.
    pub fn elements(&self) -> Option<Vec<(String, String)>> {
        let names = words(&self.definition)?.into_iter().skip(1);
        let names = names.take_while(|(_, says)| says != "MapArrow");
        let names = names.filter(|(_, says)| says != "Colon" && says != "Comma");
        let spelled = |(at, says): Word| (says, self.definition[at].to_string());
        Some(names.map(spelled).collect())
    }
}

/// What an entry defines, and the subscripts it does it for.
pub(super) fn left_hand_side(definition: &str) -> Option<(Defines, String)> {
    let mut words = Vec::new();
    for word in each_word(definition) {
        let (_, says) = word?;
        if ["Eq", "DataEquals", "LParen"].contains(&&*says) {
            break;
        }
        words.push(says);
    }
    let (name, before) = words.split_first()?;
    if before
        .first()
        .is_some_and(|says| says == "Colon" || says == "Equiv")
    {
        return Some((Defines::Dimension(name.clone()), String::new()));
    }
    let end = before
        .iter()
        .rposition(|says| says == "RBracket")
        .map_or(0, |n| n + 1);
    Some((Defines::Variable(name.clone()), before[..end].join(" ")))
}

/// Where in a note the `~` is that `:SUPPLEMENTARY` follows, which says that nothing
/// uses the variable.
fn supplementary(note: &str) -> Option<usize> {
    let at = note.rfind('~')?;
    let flag = note[at + 1..].trim().to_ascii_uppercase();
    [":SUP", ":SUPPLEMENTARY"].contains(&&*flag).then_some(at)
}

/// The place of a part of `text` less the space around it, and of nothing, on the line
/// that it begins on.
fn trimmed(text: &str, at: Range<usize>) -> Range<usize> {
    let part = &text[at.clone()];
    if part.trim().is_empty() {
        let start = at.end - part.trim_start_matches([' ', '\t']).len();
        return start..start;
    }
    let start = at.start + part.len() - part.trim_start().len();
    start..start + part.trim().len()
}

/// A word of an equation: where it is and what it says to the reader, a name in any case,
/// a number however it is written.
type Word = (Range<usize>, String);

/// The words of an equation. None for a text that is not one.
pub(super) fn words(text: &str) -> Option<Vec<Word>> {
    each_word(text).collect()
}

/// The words of an equation one by one, for who needs only the first: a table can have
/// thousands of numbers after them.
fn each_word(text: &str) -> impl Iterator<Item = Option<Word>> + '_ {
    let word = |(start, token, end): (usize, RawToken<'_>, usize)| {
        let says = match &token {
            RawToken::Newline => return None,
            RawToken::Symbol(name) => canonical(name),
            RawToken::Number(number) => match number.parse::<f64>() {
                Ok(number) => number.to_string(),
                Err(_) => number.to_string(),
            },
            token => format!("{token:?}"),
        };
        Some((start..end, says))
    };
    RawLexer::new(text).filter_map(move |token| match token {
        Ok(token) => word(token).map(Some),
        Err(_) => Some(None),
    })
}

/// A name as the engine compares it. The reader keeps no space at the ends of one that
/// is in quotes.
fn canonical(name: &str) -> String {
    let quoted = name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'));
    match quoted.filter(|name| name.trim() != *name) {
        Some(name) => canonicalize(&format!("\"{}\"", name.trim())).into_owned(),
        None => canonicalize(name).into_owned(),
    }
}

/// `text`, an equation of the file, with the words that are others between `was` and `is`
/// changed in it: those from the first that is another to the last. The rest is as `text`
/// has it, its spaces and lines too. `was` is what the writer makes of `text`; where that
/// has the place in other words, or is not given, `text` itself is held to `is`.
///
/// What is defined is as `text` has it, up to its `=`, where `is` defines the same: the
/// writer has no words for a `:RAW:` there, or for a `:=`. Vensim uses "an empty equation to
/// denote raw data or a := equation to indicate the way in which they are derived"
/// (vensim.com/documentation/ref_variable_types.html); whether a number alone can follow a
/// `:=`, and what Vensim makes of an equation after `:RAW:`, is unverified. Without `was`,
/// they go.
pub(super) fn reworded(text: &str, was: Option<&str>, is: &str) -> String {
    let all = [Some(text), was, Some(is)].map(|of| of.and_then(sides));
    match all {
        [Some((left, ours)), Some((_, was)), Some((defines, now))]
            if left_hand_side(left) == left_hand_side(defines) =>
        {
            [left, &reworded_words(ours, Some(was), now)].concat()
        }
        _ => reworded_words(text, was, is),
    }
}

/// An equation parted after its `=` or `:=`; None for what has none, a dimension or a table.
fn sides(text: &str) -> Option<(&str, &str)> {
    let mut words = each_word(text).map_while(|word| word);
    let (at, _) = words.find(|(_, says)| says == "Eq" || says == "DataEquals")?;
    Some(text.split_at(at.end))
}

fn reworded_words(text: &str, was: Option<&str>, is: &str) -> String {
    let (Some(ours), Some(now)) = (words(text), words(is)) else {
        return is.to_string();
    };
    let differing = |a: &[Word], b: &[Word]| {
        let first = alike(a.iter(), b.iter());
        let last = alike(a[first..].iter().rev(), b[first..].iter().rev());
        (first..a.len() - last, first..b.len() - last)
    };
    let of_writer = was.and_then(words).and_then(|was| {
        let (at, new) = differing(&was, &now);
        // The words around the place are the same too, or what is in it goes on in `text`.
        let is_same = ours.len() == was.len() && alike(ours.iter(), was.iter()) == was.len();
        let after = was.len() - at.end;
        if is_same || alike(ours.iter(), was.iter()) > at.end {
            Some((at, new))
        } else if alike(ours.iter().rev(), was.iter().rev()) > was.len() - at.start {
            Some((ours.len() - after - at.len()..ours.len() - after, new))
        } else {
            None
        }
    });
    let (at, new) = of_writer.unwrap_or_else(|| differing(&ours, &now));
    let end = |words: &[Word], n: usize| n.checked_sub(1).map_or(0, |n| words[n].0.end);
    // The space before a word that is another stays; one that comes or goes has its own.
    let (from, to) = match at.is_empty() || new.is_empty() {
        true => (end(&ours, at.start), end(&now, new.start)),
        false => (ours[at.start].0.start, now[new.start].0.start),
    };
    let new = &is[to..end(&now, new.end).max(to)];
    [&text[..from], new, &text[end(&ours, at.end).max(from)..]].concat()
}

/// How many words are the same from the first on.
fn alike<'a>(a: impl Iterator<Item = &'a Word>, b: impl Iterator<Item = &'a Word>) -> usize {
    a.zip(b).take_while(|(a, b)| a.1 == b.1).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_equation_keeps_its_layout_around_what_is_other() {
        for (text, was, is, expected) in [
            // A number, however the file writes it, in the middle and at an end.
            (
                "x  =\n\t1e3 * a",
                "x = 1000 * a",
                "x = 5 * a",
                "x  =\n\t5 * a",
            ),
            (
                "x = .5*A  + B",
                "x = 0.5 * a + b",
                "x = 0.5 * a - b",
                "x = .5*A  - B",
            ),
            // More at an end, in the middle, and less.
            ("x=a  *b", "x = a * b", "x = a * b * 2", "x=a  *b * 2"),
            (
                "x=\n\ta  *b",
                "x = a * b",
                "x = a * c * b",
                "x=\n\ta  * c *b",
            ),
            ("x=\n\t(a  *b)", "x = (a * b)", "x = (a)", "x=\n\t(a)"),
            // What the writer has in other words, before the edit and after it.
            (
                "x= :NA: +\\\n\t\ta -b",
                "x = -6.490371073168535e+32 + a - b",
                "x = -6.490371073168535e+32 + a - 7",
                "x= :NA: +\\\n\t\ta -7",
            ),
            (
                "S=INTEG(a*b,  7)",
                "S = INTEG(s net flow, 7)",
                "S = INTEG(s net flow, 8)",
                "S=INTEG(a*b,  8)",
            ),
            (
                "x=a  * :NA:",
                "x = a * -6.490371073168535e+32",
                "x = b * -6.490371073168535e+32",
                "x=b  * :NA:",
            ),
            // A name that the writer has without the file's subscripts.
            (
                "x=INTEG(a[D],0)",
                "x = INTEG(a, 0)",
                "x = INTEG(b[D], 0)",
                "x=INTEG(b[D],0)",
            ),
            // What the writer has no word for on the left.
            (
                "X :RAW: := a*2 {c}",
                "X = a * 2",
                "X = 7",
                "X :RAW: := 7 {c}",
            ),
            ("x[A]:=a", "x[A] = a", "x[a] = b", "x[A]:=b"),
            ("X =", "X = ", "X = 7", "X = 7"),
            // On both sides of it.
            (
                "x= a+:NA: + b",
                "x = a + -6.490371073168535e+32 + b",
                "x = c + -6.490371073168535e+32 + d",
                "x= c + -6.490371073168535e+32 + d",
            ),
            ("x=a  *b", "x = a * b", "x = a * b", "x=a  *b"),
        ] {
            assert_eq!(reworded(text, Some(was), is), expected, "{text}");
        }
    }

    #[test]
    fn an_entry_is_taken_apart_where_it_is_written() {
        let text = "{UTF-8}\n:MACRO: M(a, b)\nM = a\n\t~\t\n\t~\t|\n:END OF MACRO:\n\
                    D: one, two ~~|\n***\n.G\n***~ note |\n\
                    \"a|b\"[one] = 1 ~~|\n x[D]:EXCEPT:[two]={c} 2 ~ Dmnl [0,1] ~ a ~ b ~ :SUP |\n\
                    y=3|\n\\\\\\---/// Sketch\n";
        let source = Source::read(text).expect("it reads");
        let variable = |name: &str| Defines::Variable(name.to_string());
        let expected = [
            (
                Some("m"),
                "",
                Defines::Macro,
                "",
                ":MACRO: M(a, b)",
                None,
                None,
            ),
            (
                Some("m"),
                "",
                variable("m"),
                "",
                "M = a",
                Some(""),
                Some(""),
            ),
            (
                None,
                "",
                Defines::Dimension("d".to_string()),
                "",
                "D: one, two",
                Some(""),
                Some(""),
            ),
            (
                None,
                "g",
                Defines::Group,
                "",
                "***\n.G\n***~ note",
                None,
                None,
            ),
            (
                None,
                "g",
                variable("a|b"),
                "LBracket one RBracket",
                "\"a|b\"[one] = 1",
                Some(""),
                Some(""),
            ),
            (
                None,
                "g",
                variable("x"),
                "LBracket d RBracket Except LBracket two RBracket",
                "x[D]:EXCEPT:[two]={c} 2",
                Some("Dmnl [0,1]"),
                Some("a ~ b"),
            ),
            (None, "g", variable("y"), "", "y=3", None, None),
        ];
        assert_eq!(source.entries.len(), expected.len());
        for (e, expected) in source.entries.iter().zip(expected) {
            let field = |at: &Option<Range<usize>>| at.clone().map(|at| &text[at]);
            let found = (
                e.place.0.as_deref(),
                &*e.place.1,
                e.defines.clone(),
                &*e.subscripts,
                &text[e.definition.clone()],
                field(&e.units),
                field(&e.note),
            );
            assert_eq!(found, expected);
        }
        assert_eq!(&text[source.end..], "\\\\\\---/// Sketch\n");
    }
}
