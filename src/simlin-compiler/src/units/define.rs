// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the names of units mean in a project, and texts of units by them.
//!
//! All of a project's units share one set of names: those it declares, the
//! built-in ones that it does not claim for itself, and any other name, which is
//! a base unit of its own (XMILE 1.0 section 3.3.6).

use super::algebra::{ANY, DIMENSIONLESS, TOO_MANY, UnitId, Units};
use crate::finding::FindingKind;
use crate::project::UnitDefinition;
use simlin_base::names::{Map, Names, Sym};
use simlin_base::parse::{Span, number_length};

/// The spellings of each built-in unit, and then those so short that a model may
/// well mean something else by them: XMILE's units of time (section 3.3.6), and
/// the synonyms that Vensim writes into every model.
const BUILT_IN: [(&str, &str); 14] = [
    ("$ dollar dollars", "$s"),
    ("person people persons", ""),
    ("unit units", ""),
    ("nanosecond nanoseconds", "ns"),
    ("microsecond microseconds", "us"),
    ("millisecond milliseconds", "ms"),
    ("second seconds", "s"),
    ("minute minutes", "min"),
    ("hour hours", "hr"),
    ("day days", ""),
    ("week weeks", "wk"),
    ("month months", "mo"),
    ("quarter quarters", "qtr"),
    ("year years yr yrs", ""),
];
/// The units of time that XMILE has a `per_` unit for, as `per_week` is 1/week.
const PER: [&str; 8] = [
    "second", "minute", "hour", "day", "week", "month", "quarter", "year",
];
/// The names of no unit at all. The first three are XMILE's; the other two are
/// this program's own, and no source for them is known.
const NONE: [&str; 5] = ["dmnl", "dimensionless", "unitless", "nil", "fraction"];

/// Definitions and brackets that are nested more deeply than this are nobody's
/// units.
const DEEPEST: u32 = 64;

#[derive(Clone, Copy, Debug)]
enum Means {
    Base,
    Same(Sym),
    /// 1 over another.
    Per(Sym),
    /// What the equation of one of the project's declarations says.
    Equal(usize),
    Found(UnitId),
}

/// Why a text is not units, and where in it.
pub type Wrong = (Span, &'static str);

/// The units of a project.
#[derive(Clone, Debug)]
pub struct Definitions {
    pub names: Names,
    pub units: Units,
    /// The units of time.
    pub time: UnitId,
    /// What is wrong with a declaration, one sentence for each that is.
    pub errors: Vec<(FindingKind, String)>,
    means: Map<Sym, Means>,
    equations: Vec<String>,
    depth: u32,
}

impl Definitions {
    /// `time` is the units of time, if the project says.
    pub fn new(declared: &[UnitDefinition], time: Option<&str>) -> Definitions {
        let equation = |d: &UnitDefinition| d.equation.clone().unwrap_or_default();
        let mut d = Definitions {
            names: Names::default(),
            units: Units::default(),
            time: DIMENSIONLESS,
            errors: Vec::new(),
            means: Map::default(),
            equations: declared.iter().map(equation).collect(),
            depth: 0,
        };
        let all = || declared.iter().enumerate();
        let stand: Vec<bool> = all().map(|(i, unit)| d.declare(i, unit)).collect();
        d.add_built_in();
        for (i, unit) in all().filter(|(i, unit)| stand[*i] && unit.equation.is_some()) {
            d.settle(i, unit);
        }
        // What cannot be read is a unit by that name.
        let time = time.unwrap_or_default();
        d.time = match d.read(time) {
            Ok(Some(unit)) => unit,
            Ok(None) => d.base("time"),
            Err(_) => d.base(time),
        };
        d
    }

    fn base(&mut self, name: &str) -> UnitId {
        let name = self.names.sym(name);
        self.units.base(name)
    }

    /// Files a declaration under its name and its aliases, and says whether its
    /// name now means what it says. To say a thing twice is fine, and common:
    /// Vensim writes its list of synonyms twice over.
    fn declare(&mut self, i: usize, unit: &UnitDefinition) -> bool {
        let name = self.names.sym(&unit.name);
        let means = unit
            .equation
            .as_ref()
            .map_or(Means::Base, |_| Means::Equal(i));
        let said = &unit.name;
        let wrong = match (self.means.get(&name), means) {
            (Some(&Means::Same(other)), _) if other != name => {
                let other = self.names.str(other);
                Some(format!(
                    "unit '{said}' is already another name of '{other}'"
                ))
            }
            (Some(Means::Base), Means::Equal(_)) | (Some(Means::Equal(_)), Means::Base) => Some(
                format!("unit '{said}' is declared both as a base unit and with an equation"),
            ),
            // Two equations for one unit are compared when they are worked out.
            (Some(Means::Equal(_)), _) => None,
            _ => {
                self.means.insert(name, means);
                None
            }
        };
        let stands = wrong.is_none();
        self.errors
            .extend(wrong.map(|wrong| (FindingKind::DuplicateUnit, wrong)));
        for alias in &unit.aliases {
            let sym = self.names.sym(alias);
            let wrong = match self.means.get(&sym) {
                Some(&Means::Same(other)) if other != name => {
                    let (one, two) = (self.names.str(other), self.names.str(name));
                    format!("'{alias}' is given as another name of both '{one}' and '{two}'")
                }
                Some(Means::Equal(_)) if sym != name => format!(
                    "'{alias}', another name of '{said}', is a unit with an equation of its own"
                ),
                _ => {
                    if sym != name {
                        self.means.insert(sym, Means::Same(name));
                    }
                    continue;
                }
            };
            self.errors.push((FindingKind::DuplicateUnit, wrong));
        }
        stands
    }

    /// Adds the built-in units. A model that declares any full spelling of one
    /// has declared that unit, and the rest are names of the model's. One that
    /// declares `s` most likely does not mean seconds, and takes that name alone.
    fn add_built_in(&mut self) {
        for (full, short) in BUILT_IN {
            let full: Vec<Sym> = full.split(' ').map(|n| self.names.sym(n)).collect();
            let claimed = full.iter().copied().find(|n| self.means.contains_key(n));
            // `Dollar` that is equal to `$`, as Vensim's own list comes out,
            // leaves `$` the unit.
            let equal = claimed.and_then(|n| match self.means[&n] {
                Means::Equal(i) => self.names.get(&self.equations[i]),
                _ => None,
            });
            let equal = equal.filter(|n| full.contains(n));
            let unit = equal.or(claimed).unwrap_or(full[0]);
            self.means.entry(unit).or_insert(Means::Base);
            let short = short.split_whitespace().map(|n| self.names.sym(n));
            for name in full.into_iter().chain(short.collect::<Vec<_>>()) {
                self.means.entry(name).or_insert(Means::Same(unit));
            }
        }
        for time in PER {
            let (name, of) = (self.names.sym(&format!("per_{time}")), self.names.sym(time));
            self.means.entry(name).or_insert(Means::Per(of));
        }
    }

    /// Works out the equation of a declaration, and holds it to what the name
    /// has come to mean.
    fn settle(&mut self, i: usize, unit: &UnitDefinition) {
        let name = self.names.sym(&unit.name);
        let meant = self.unit(name);
        let said = &unit.name;
        let text = self.equations[i].clone();
        match self.read(&text) {
            Err((_, why)) => {
                let wrong = format!("{why} (in the declaration of unit '{said}': '{text}')");
                self.errors.push((FindingKind::UnitText, wrong));
            }
            Ok(Some(own)) if own != meant => {
                let [meant, own] = [meant, own].map(|u| self.units.show(u, &self.names));
                let wrong =
                    format!("unit '{said}' is declared more than once, as '{meant}' and '{own}'");
                self.errors.push((FindingKind::DuplicateUnit, wrong));
            }
            Ok(_) => {}
        }
    }

    /// The unit a name means. A definition is worked out when it is first
    /// wanted, so their order says nothing; one that leads back to itself, which
    /// XMILE forbids, ends there at a base unit.
    pub fn unit(&mut self, name: Sym) -> UnitId {
        let means = self.means.insert(name, Means::Base);
        if let Some(Means::Found(unit)) = means {
            self.means.insert(name, Means::Found(unit));
            return unit;
        }
        self.depth += 1;
        let found = match means {
            _ if self.depth > DEEPEST => None,
            Some(Means::Same(other)) if other != name => Some(self.unit(other)),
            Some(Means::Per(other)) => {
                let unit = self.unit(other);
                Some(self.units.power(unit, -1))
            }
            Some(Means::Equal(i)) => {
                let text = self.equations[i].clone();
                self.read(&text).ok().flatten()
            }
            _ => NONE
                .contains(&self.names.str(name))
                .then_some(DIMENSIONLESS),
        };
        self.depth -= 1;
        let unit = found.unwrap_or_else(|| self.units.base(name));
        self.means.insert(name, Means::Found(unit));
        unit
    }

    /// Reads a text of units; none for a blank one, which says nothing.
    pub fn read(&mut self, text: &str) -> Result<Option<UnitId>, Wrong> {
        let mut r = Reader { text, at: 0 };
        if r.peek().is_none() {
            return Ok(None);
        }
        let unit = self.product(&mut r)?;
        match r.peek() {
            None => Ok(Some(unit)),
            Some('+' | '-') => r.wrong("units can only be multiplied and divided"),
            Some(_) => r.wrong("a `*` or `/` belongs between two units"),
        }
    }

    fn product(&mut self, r: &mut Reader) -> Result<UnitId, Wrong> {
        let mut unit = self.factor(r)?;
        while let Some(op @ ('*' | '/')) = r.peek() {
            r.at += 1;
            let by = self.factor(r)?;
            unit = self.units.times(unit, by, if op == '*' { 1 } else { -1 });
            if unit == ANY {
                return r.wrong(TOO_MANY);
            }
        }
        Ok(unit)
    }

    fn factor(&mut self, r: &mut Reader) -> Result<UnitId, Wrong> {
        let unit = match r.peek() {
            Some('(') => {
                self.depth += 1;
                let unit = if self.depth > DEEPEST {
                    r.wrong("this is nested too deeply")
                } else {
                    r.at += 1;
                    self.product(r)
                };
                self.depth -= 1;
                let unit = unit?;
                r.close()?;
                unit
            }
            Some('0'..='9' | '.') => {
                let (number, end) = r.number();
                if number != Some(1.0) {
                    return r
                        .wrong("the only number units can have is 1, unless it is an exponent");
                }
                r.at = end;
                DIMENSIONLESS
            }
            Some('-') => return r.wrong("units cannot be negated: write 1/people, not -people"),
            None => return r.wrong("the units end where another belongs"),
            Some(_) => match r.name() {
                Some(name) => {
                    let name = self.names.sym(name);
                    match r.peek() {
                        Some('(') => return r.wrong("units cannot contain a function call"),
                        Some('[') => return r.wrong("units cannot contain a subscript"),
                        _ => self.unit(name),
                    }
                }
                None => return r.wrong("this is not the name of a unit"),
            },
        };
        if r.peek() != Some('^') {
            return Ok(unit);
        }
        r.at += 1;
        match r.exponent() {
            Some(n) => Ok(self.units.power(unit, n)),
            None => r.wrong("an exponent has to be a whole number"),
        }
    }
}

struct Reader<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Reader<'t> {
    /// The next character that is not space or a comment, where the reader then
    /// is. A comment that is never closed is no name of a unit.
    fn peek(&mut self) -> Option<char> {
        loop {
            let rest = &self.text[self.at..];
            self.at += rest.len() - rest.trim_start().len();
            let rest = &self.text[self.at..];
            match rest.find('}').filter(|_| rest.starts_with('{')) {
                Some(end) => self.at += end + 1,
                None => return rest.chars().next(),
            }
        }
    }

    /// What is wrong where the reader is, or in the last thing that is written if
    /// that is at the end, whatever space and comments come after.
    fn wrong<T>(&self, message: &'static str) -> Result<T, Wrong> {
        let next = self.text[self.at..].chars().next();
        let (start, end) = next.map_or_else(
            || {
                let mut written = self.text.trim_end();
                while let Some(comment) = written.rfind('{').filter(|_| written.ends_with('}')) {
                    written = written[..comment].trim_end();
                }
                let last = written.chars().next_back();
                (
                    written.len() - last.map_or(0, char::len_utf8),
                    written.len(),
                )
            },
            |next| (self.at, self.at + next.len_utf8()),
        );
        let (start, end) = (start as u32, end as u32);
        Err((Span { start, end }, message))
    }

    fn close(&mut self) -> Result<(), Wrong> {
        match self.peek() {
            Some(')') => {
                self.at += 1;
                Ok(())
            }
            Some('+' | '-') => self.wrong("units can only be multiplied and divided"),
            _ => self.wrong("a `)` belongs here"),
        }
    }

    /// The number here, if it is one, and where it ends.
    fn number(&self) -> (Option<f64>, usize) {
        let end = self.at + number_length(&self.text.as_bytes()[self.at..]);
        (self.text[self.at..end].parse().ok(), end)
    }

    /// A whole number, which may have a sign or be in brackets.
    fn exponent(&mut self) -> Option<i32> {
        let start = self.at;
        let c = self.peek()?;
        let n = if c.is_ascii_digit() {
            let (n, end) = self.number();
            self.at = end;
            let whole = |n: &f64| n.fract() == 0.0 && *n <= f64::from(i32::MAX);
            n.filter(whole).map(|n| n as i32)
        } else {
            self.at += c.len_utf8();
            match (c, self.peek()?) {
                ('-', '0'..='9') => self.exponent().map(|n| -n),
                ('+', '0'..='9') => self.exponent(),
                ('(', next) if next != '(' => self.exponent().filter(|_| self.close().is_ok()),
                _ => None,
            }
        };
        if n.is_none() {
            self.at = start;
        }
        n
    }

    /// A name, in quotes or not. Words with only space between them are one
    /// name: XMILE keeps names with underscores and shows them with spaces, and
    /// Stella writes the shown form, as in `Degrees Fahrenheit/Minute`.
    fn name(&mut self) -> Option<&'t str> {
        let rest = &self.text[self.at..];
        let is_in = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
        let len = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.find('"')? + 2
        } else {
            let ends = |c: char| !(is_in(c) || c == ' ' || c == '\t');
            let end = rest.find(ends).unwrap_or(rest.len());
            rest[..end].trim_end().len()
        };
        self.at += len;
        Some(&rest[..len]).filter(|name| !name.is_empty())
    }
}
