// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Names. Every identifier in a project becomes a [`Sym`], a dense integer.
//!
//! A spelling is put in its canonical form the first time it is seen and never
//! again: the table is keyed by the text as written, so `Birth Rate` and
//! `birth_rate` are two keys with one `Sym`. The first `Sym`s are the builtin
//! functions, in the order of [`Function::ALL`], so what a call is of is found
//! by a compare.

use std::fmt::Write;
use std::hash::{BuildHasherDefault, Hasher};

use crate::function::Function;

/// A name. Two are equal when their canonical spellings are.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Sym(pub u32);

/// Between a module's name and a name inside it, in a canonical name.
pub const PATH: char = '\u{b7}';
/// A period written inside quotes, which is a part of the name and not a path.
const QUOTED_PERIOD: char = '\u{2024}';

/// The names of a project.
#[derive(Clone, Debug)]
pub struct Names {
    /// Open addressing by the hash of a spelling. There is always an empty
    /// slot, so a search ends.
    slots: Vec<Slot>,
    used: usize,
    /// Every spelling seen, one after another.
    text: String,
    /// Where in `text` each symbol's canonical spelling is.
    spans: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Default, Debug)]
struct Slot {
    hash: u32,
    /// One more than the symbol; 0 where the slot is empty.
    sym: u32,
    /// Where in `Names::text` the spelling is.
    at: u32,
    len: u32,
}

/// A map keyed by small integers, which need mixing and no protection from
/// whoever chose them.
pub type Map<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Mix>>;

const MIX: u64 = 0xf1357aea2e62a9c5;

/// The hasher of [`Map`]: FxHash's step for each integer.
#[derive(Default)]
pub struct Mix(u64);

impl Hasher for Mix {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.write_u64(b as u64));
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(MIX);
    }
    fn finish(&self) -> u64 {
        // The map takes its place from the low bits, and the multiplication
        // leaves its best in the high ones.
        self.0.rotate_left(26)
    }
}

/// The hash of a spelling: FxHash over eight bytes at a time.
fn hash(bytes: &[u8]) -> u32 {
    let mut h = bytes.len() as u64;
    let (chunks, rest) = bytes.as_chunks::<8>();
    for c in chunks {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*c)).wrapping_mul(MIX);
    }
    for &b in rest {
        h = (h.rotate_left(5) ^ b as u64).wrapping_mul(MIX);
    }
    (h ^ (h >> 32)) as u32
}

impl Default for Names {
    /// Holds the names of the builtin functions, each its place in
    /// [`Function::ALL`].
    fn default() -> Self {
        let mut names = Names {
            slots: vec![Slot::default(); 1024],
            used: 0,
            text: String::new(),
            spans: Vec::new(),
        };
        for f in Function::ALL {
            names.sym(f.name());
        }
        names
    }
}

impl Names {
    /// A symbol's canonical spelling.
    pub fn str(&self, s: Sym) -> &str {
        let (start, end) = self.spans[s.0 as usize];
        &self.text[start as usize..end as usize]
    }

    /// The symbol a spelling names.
    pub fn sym(&mut self, raw: &str) -> Sym {
        let h = hash(raw.as_bytes());
        if let Some(sym) = self.find(raw, h) {
            return sym;
        }
        let canonical = canonicalize(raw);
        let (sym, at) = if canonical == raw {
            let at = self.push(raw);
            self.spans.push((at, at + raw.len() as u32));
            (Sym(self.spans.len() as u32 - 1), at)
        } else {
            let sym = self.of_canonical(&canonical);
            (sym, self.push(raw))
        };
        self.insert(Slot {
            hash: h,
            sym: sym.0 + 1,
            at,
            len: raw.len() as u32,
        });
        sym
    }

    /// The symbol of a name in its canonical form, which is one that
    /// `canonicalize` need not leave as it is: the canonical form of `"a.b"`
    /// has a mark of its own for the period.
    fn of_canonical(&mut self, canonical: &str) -> Sym {
        let h = hash(canonical.as_bytes());
        if let Some(sym) = self.find(canonical, h) {
            return sym;
        }
        let at = self.push(canonical);
        self.spans.push((at, at + canonical.len() as u32));
        let sym = Sym(self.spans.len() as u32 - 1);
        self.insert(Slot {
            hash: h,
            sym: sym.0 + 1,
            at,
            len: canonical.len() as u32,
        });
        sym
    }

    /// The symbol a spelling names, if anything has that name.
    pub fn get(&self, raw: &str) -> Option<Sym> {
        self.find(raw, hash(raw.as_bytes())).or_else(|| {
            let canonical = canonicalize(raw);
            self.find(&canonical, hash(canonical.as_bytes()))
        })
    }

    fn push(&mut self, s: &str) -> u32 {
        let at = self.text.len() as u32;
        self.text.push_str(s);
        at
    }

    fn find(&self, spelling: &str, h: u32) -> Option<Sym> {
        let mask = self.slots.len() - 1;
        let mut i = h as usize & mask;
        loop {
            let s = self.slots[i];
            if s.sym == 0 {
                return None;
            }
            if s.hash == h && &self.text[s.at as usize..(s.at + s.len) as usize] == spelling {
                return Some(Sym(s.sym - 1));
            }
            i = (i + 1) & mask;
        }
    }

    fn insert(&mut self, slot: Slot) {
        if self.used * 2 >= self.slots.len() {
            let bigger = vec![Slot::default(); self.slots.len() * 2];
            let old = std::mem::replace(&mut self.slots, bigger);
            old.into_iter()
                .filter(|s| s.sym != 0)
                .for_each(|s| self.place(s));
        }
        self.used += 1;
        self.place(slot);
    }

    fn place(&mut self, slot: Slot) {
        let mask = self.slots.len() - 1;
        let mut i = slot.hash as usize & mask;
        while self.slots[i].sym != 0 {
            i = (i + 1) & mask;
        }
        self.slots[i] = slot;
    }
}

/// The canonical form of a name as written: trimmed, in lower case, each run of
/// space (a written `\n` included) one underscore, and a period outside quotes
/// [`PATH`].
///
/// A host that looks a name up in the results has to spell it as this does, and
/// simlin-base has the same function for that.
pub fn canonicalize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.trim();
    while !rest.is_empty() {
        // The next part of it that is in quotes, or that is not. A quote that
        // is never closed is a character.
        let closing = rest.strip_prefix('"').and_then(|inside| {
            let mut quotes = inside.match_indices('"').map(|(at, _)| at);
            let closes = quotes.find(|&at| !inside[..at].ends_with('\\'));
            closes.or_else(|| inside.strip_suffix('"').map(str::len))
        });
        let (part, end) = match closing {
            Some(n) => (&rest[1..n + 1], n + 2),
            None => {
                let end = rest.find('"').filter(|&at| at > 0);
                let end = end.unwrap_or(rest.len());
                (&rest[..end], end)
            }
        };
        canonicalize_part(part, closing.is_some(), &mut out);
        rest = &rest[end..];
    }
    out
}

fn canonicalize_part(part: &str, quoted: bool, out: &mut String) {
    let start = out.len();
    let escapes = part.contains('\\').then(|| part.replace("\\\\", "\\"));
    let part = escapes.as_deref().unwrap_or(part);
    let mut chars = part.chars().peekable();
    let mut in_space = false;
    while let Some(c) = chars.next() {
        let written_break = c == '\\' && matches!(chars.peek(), Some('n' | 'r'));
        if written_break {
            chars.next();
        }
        let is_space = written_break || matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{a0}');
        match c {
            _ if is_space && in_space => {}
            _ if is_space => out.push('_'),
            '.' => out.push(if quoted { QUOTED_PERIOD } else { PATH }),
            c => out.push(c.to_ascii_lowercase()),
        }
        in_space = is_space;
    }
    // The small form of a letter can depend on those beside it.
    if !part.is_ascii() {
        let small = out[start..].to_lowercase();
        out.truncate(start);
        out.push_str(&small);
    }
}

/// What the name of every variable that nobody wrote starts with. No name a
/// person can write does.
pub const HIDDEN: char = '$';

/// A name for the `n`th variable that is made on the way to `parent`'s value,
/// `what` being what it is for.
pub fn hidden(parent: &str, what: &str, n: usize) -> String {
    let mut s = String::with_capacity(parent.len() + what.len() + 8);
    write!(s, "{HIDDEN}{parent}{PATH}{n}{PATH}{what}").expect("writing to a string does not fail");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_share_a_symbol() {
        let mut n = Names::default();
        let a = n.sym("Birth Rate");
        for other in [
            "birth_rate",
            "\"Birth  Rate\"",
            "birth\\nrate",
            " BIRTH\u{a0}RATE ",
        ] {
            assert_eq!(a, n.sym(other), "{other}");
        }
        assert_eq!(n.str(a), "birth_rate");
        assert_eq!(n.get("Birth\tRate"), Some(a));
        assert_eq!(n.get("deaths"), None);
    }

    #[test]
    fn periods_are_paths_outside_quotes() {
        for (written, canonical) in [
            ("Hares.Area", "hares\u{b7}area"),
            ("\"v1.5 rate\"", "v1\u{2024}5_rate"),
            ("a.\"b c\".d", "a\u{b7}b_c\u{b7}d"),
            ("\"never closed", "\"never_closed"),
            ("a\"b", "a\"b"),
            ("a\\\\b", "a\\b"),
            ("\u{c9}t\u{e9}", "\u{e9}t\u{e9}"),
        ] {
            assert_eq!(canonicalize(written), canonical);
        }
        // Found by its canonical form too, though that is not how it could be
        // written.
        let mut n = Names::default();
        let a = n.sym("\"v1.5 rate\"");
        assert_eq!(n.sym("v1\u{2024}5_rate"), a);
        assert_eq!(n.sym("\"V1.5 Rate\""), a);
    }

    #[test]
    fn many_names_survive_growth() {
        let mut n = Names::default();
        let syms: Vec<Sym> = (0..5000).map(|i| n.sym(&format!("Var {i}"))).collect();
        for (i, s) in syms.iter().enumerate() {
            assert_eq!(n.sym(&format!("var_{i}")), *s);
        }
    }

    #[test]
    fn the_first_names_are_the_functions() {
        let mut n = Names::default();
        for f in Function::ALL {
            let s = n.sym(&f.name().to_uppercase());
            assert_eq!(Function::from_sym(s), Some(*f));
        }
        let s = n.sym("not a function");
        assert_eq!(Function::from_sym(s), None);
    }

    #[test]
    fn a_map_keyed_by_a_pair_finds_it() {
        let mut m: Map<(u8, usize), u32> = Map::default();
        (0..=255u8).for_each(|i| _ = m.insert((i, usize::from(i) * 3), u32::from(i)));
        assert!((0..=255u8).all(|i| m[&(i, usize::from(i) * 3)] == u32::from(i)));
        let mut by_text: Map<&str, u32> = Map::default();
        by_text.insert("a", 1);
        assert_eq!((by_text.get("a"), by_text.get("b")), (Some(&1), None));
    }
}
