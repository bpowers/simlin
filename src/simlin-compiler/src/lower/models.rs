// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Models read once, however many uses there are of them: their equations
//! parsed and their names looked up.

use super::conveyor::Conveyors;
use super::{Failed, Fault, Lower, Lowered, fault};
use crate::finding::{Finding, FindingKind};
use crate::ir::Axis;
use crate::names::HIDDEN;
use crate::project::{self, At, Kind, Variable};
use simlin_base::dimensions::{DimId, NONE};
use simlin_base::names::{Map, Names, Sym};
use simlin_base::parse::{NodeId, Span, parse, parse_start};

/// A model, read.
pub struct Model {
    /// Its variables by name, as indexes into `vars`.
    pub index: Map<Sym, u32>,
    pub vars: Vec<ModelVar>,
    /// The variables that are its parameters and its value, for one that is
    /// called.
    pub call: Option<(Vec<Sym>, Sym)>,
    pub conveyors: Conveyors,
}

pub struct ModelVar {
    pub name: Sym,
    pub kind: VarKind,
    pub dims: Vec<Axis>,
    pub clauses: Vec<Clause>,
    /// What is wrong with it as it is written.
    pub faults: Vec<Failed>,
    /// Its texts that are no equations: a clause, and whether its initial one.
    pub garbled: Vec<(usize, bool)>,
}

pub enum VarKind {
    Value,
    /// Its inflows and its outflows, each flow once.
    Stock(Vec<Sym>, Vec<Sym>),
    /// One of `Model::conveyors`.
    Conveyor,
    /// The model it is an instance of, and what its inputs are connected to: a
    /// source, and the port it goes to.
    Module(Sym, Vec<(Sym, Sym)>),
}

#[derive(Default)]
pub struct Clause {
    /// The element it is for, `NONE` if there is none such; `None` for all that
    /// no other clause is for.
    pub element: Option<u32>,
    pub equation: Option<NodeId>,
    pub initial: Option<NodeId>,
    /// Its table in `Flat::tables`.
    pub table: Option<u32>,
}

/// The parts of `text` between the commas that are outside quotes.
fn between_commas(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c| {
        quoted ^= c == '"';
        c == ',' && !quoted
    })
}

/// The number of the element at a position on each of some dimensions.
fn element_number(at: &[u32], dims: &[Axis]) -> u32 {
    // Where the variable has more elements than there is a number for, using it says
    // so.
    let on = at.iter().zip(dims);
    on.fold(0u32, |e, (i, d)| e.saturating_mul(d.len).saturating_add(*i))
}

impl Lower<'_> {
    /// Reads a model, and gives its index among those read.
    pub fn read_model(&mut self, m: &project::Model) -> usize {
        let mut model = Model {
            index: Map::default(),
            vars: Vec::with_capacity(m.variables.len()),
            call: None,
            conveyors: Conveyors::default(),
        };
        // What the compiler calls its own is nothing that a person named.
        let is_librarys = m.name.starts_with(HIDDEN);
        for (i, v) in m.variables.iter().enumerate() {
            let mut var = self.read_variable(v);
            // Of two that have one name the first has it, and the other is told of
            // that and nothing else.
            let first = *model.index.entry(var.name).or_insert(i as u32) as usize;
            if first != i {
                let message = of_one_name("variables", &m.variables[first].name, &v.name);
                var.faults = vec![(None, Fault::of_all(FindingKind::Duplicate, message))];
            } else if let Some(dim) = self.flat.dims.named(var.name).filter(|_| !is_librarys) {
                // Each place that meets the name would read it its own way, one of
                // them a number that nobody meant: the names of dimensions "must be
                // distinct from model variables names within the whole-model" (XMILE
                // 1.0 section 3.7.1).
                let message = format!(
                    "'{}' is the name of a dimension too: give one of the two another name",
                    self.project.dimensions[dim.0 as usize].name
                );
                var.faults = vec![(None, Fault::of_all(FindingKind::Duplicate, message))];
            }
            model.vars.push(var);
        }
        self.read_conveyors(m, &mut model);
        let id = self.models.len();
        let name = self.names.sym(&m.name);
        if let Some(call) = &m.call {
            let parameters = call.parameters.iter().map(|p| self.names.sym(p)).collect();
            model.call = Some((parameters, self.names.sym(&call.output)));
            self.calls.insert(name, id);
        }
        self.models.push(model);
        if let Some(other) = self.by_name.insert(name, id) {
            let message = of_one_name("models", &self.project.models[other].name, &m.name);
            let kind = FindingKind::Duplicate;
            self.findings.push(Finding::of_model(kind, "", message));
            // The one that has the name is looked at for both.
            self.hides.push(other);
        }
        id
    }

    fn read_variable(&mut self, v: &Variable) -> ModelVar {
        let mut faults = Vec::new();
        let mut dims = Vec::with_capacity(v.dimensions.len());
        for d in &v.dimensions {
            let name = self.names.sym(d);
            let (kind, message) = match self.flat.dims.named(name) {
                Some(dim) if self.flat.dims.len(dim) > 0 => {
                    dims.push(Axis {
                        dim,
                        len: self.flat.dims.len(dim),
                    });
                    match self.wrong_part(dim) {
                        Some(wrong) => wrong,
                        None => continue,
                    }
                }
                Some(_) => (
                    FindingKind::Dimensions,
                    format!("the dimension '{d}' has no elements"),
                ),
                None => (
                    FindingKind::UnknownDimension,
                    format!("there is no dimension named '{d}'"),
                ),
            };
            faults = vec![(None, Fault::of_all(kind, message))];
        }
        // Which element a clause is for goes by the dimensions, and one that
        // cannot be read is wrong whatever they are.
        let of_dimensions = !faults.is_empty();
        if let Some(why) = &v.not_run {
            faults.push((None, Fault::of_all(FindingKind::NotRun, why)));
        }
        let is_conveyor = matches!(v.kind, Kind::Conveyor(_));
        let mut clauses = Vec::with_capacity(v.clauses.len());
        let mut garbled = Vec::new();
        for (k, c) in v.clauses.iter().enumerate() {
            let mut clause = Clause::default();
            for (initial, f) in self.read_clause(c, &dims, is_conveyor, &mut clause) {
                if matches!(f.kind, FindingKind::Syntax | FindingKind::Unfinished) {
                    garbled.push((k, initial));
                }
                faults.extend((!of_dimensions).then_some((Some((k, initial)), f)));
            }
            clauses.push(clause);
        }
        let kind = match &v.kind {
            Kind::Value => VarKind::Value,
            Kind::Stock { inflows, outflows } => VarKind::Stock(
                distinct(&mut self.names, inflows),
                distinct(&mut self.names, outflows),
            ),
            Kind::Conveyor(_) => VarKind::Conveyor,
            Kind::Module { model, inputs } => {
                let connected = inputs
                    .iter()
                    .map(|c| (self.names.sym(&c.source), self.names.sym(&c.port)))
                    .collect();
                VarKind::Module(self.names.sym(model), connected)
            }
        };
        ModelVar {
            name: self.names.sym(&v.name),
            kind,
            dims,
            clauses,
            faults,
            garbled,
        }
    }

    /// What is wrong with a dimension that is declared a part of another which
    /// does not have its elements, or is not there: then what numbers they have
    /// nobody has said.
    fn wrong_part(&mut self, dim: DimId) -> Option<(FindingKind, String)> {
        let declared = &self.project.dimensions[dim.0 as usize];
        let of = declared.parent.as_ref()?;
        let whole = self.flat.dims.named(self.names.sym(of));
        let (kind, how) = match whole {
            None => (FindingKind::UnknownDimension, "which there is not"),
            Some(whole) if !self.flat.dims.is_within(dim, whole) => (
                FindingKind::Dimensions,
                "which does not have all of its elements",
            ),
            Some(_) => return None,
        };
        let name = &declared.name;
        let message = format!("the dimension '{name}' is a part of '{of}', {how}");
        Some((kind, message))
    }

    /// Reads a clause into `clause`, and says what is wrong and whether it is in
    /// the initial equation.
    fn read_clause(
        &mut self,
        c: &project::Clause,
        dims: &[Axis],
        can_be_list: bool,
        clause: &mut Clause,
    ) -> Vec<(bool, Box<Fault>)> {
        if let At::Element(names) = &c.at {
            let element = match self.element_at(names, dims) {
                Ok(element) => element,
                Err(wrong) => return vec![(false, wrong)],
            };
            clause.element = Some(element);
            if element == NONE {
                return Vec::new();
            }
        }
        let mut wrong = Vec::new();
        for (text, initial) in [(&c.equation, false), (&c.initial, true)] {
            let Some(text) = text else { continue };
            let parse = if can_be_list { parse_start } else { parse };
            match parse(text, &mut self.names, &mut self.ast) {
                Ok(read) if initial => clause.initial = read,
                Ok(read) => clause.equation = read,
                Err(e) => {
                    let kind = if e.is_unfinished {
                        FindingKind::Unfinished
                    } else {
                        FindingKind::Syntax
                    };
                    wrong.push((initial, Fault::of_all(kind, e.message).at(e.span)));
                }
            }
        }
        // It has its table whatever is wrong with its text, which is not for what
        // looks something up there to say.
        if let Some(table) = &c.table {
            self.flat.tables.push(table.clone());
            clause.table = Some(self.flat.tables.len() as u32 - 1);
            let of_table = |message| (false, Fault::of_all(FindingKind::Table, message));
            wrong.extend(table.fault().map(of_table));
        }
        wrong
    }

    /// The canonical form of an element's names with commas between.
    pub fn canonical_element(&self, text: &str) -> String {
        let names = between_commas(text).map(simlin_base::common::canonicalize);
        names.collect::<Vec<_>>().join(",")
    }

    /// The number of the element that names with commas between them are of, or
    /// `NONE`.
    fn element_at(&mut self, text: &str, dims: &[Axis]) -> Lowered<u32> {
        let names: Vec<&str> = between_commas(text).collect();
        if names.len() > dims.len() {
            return self.element_of_pieces(text, &names, dims);
        }
        let mut at = Vec::with_capacity(dims.len());
        for (name, d) in names.iter().zip(dims) {
            let name = self.names.sym(name);
            at.extend(self.flat.dims.position(d.dim, name, &self.names));
        }
        let is_one = at.len() == dims.len();
        Ok(if is_one {
            element_number(&at, dims)
        } else {
            NONE
        })
    }

    /// The same of more names than there are dimensions. A name can have a comma in
    /// it, and a file that is stored has lost the quotes around it, so they are pieces
    /// of names, and the element is the one whose own names they make. Where that is
    /// two elements nobody can say which is meant.
    fn element_of_pieces(&mut self, text: &str, pieces: &[&str], dims: &[Axis]) -> Lowered<u32> {
        // By how many pieces are used up, what those are on the dimensions so far. Two
        // are as good as any number.
        let mut found: Vec<Vec<Vec<u32>>> = vec![Vec::new(); pieces.len() + 1];
        found[0].push(Vec::new());
        for d in dims {
            let mut next = vec![Vec::new(); pieces.len() + 1];
            for to in 1..=pieces.len() {
                for from in (0..to).filter(|&from| !found[from].is_empty()) {
                    let name = self.names.sym(&pieces[from..to].join(","));
                    let Some(p) = self.flat.dims.position(d.dim, name, &self.names) else {
                        continue;
                    };
                    let so_far = found[from].iter();
                    next[to].extend(so_far.map(|so_far| [&so_far[..], &[p]].concat()));
                    next[to].truncate(2);
                }
            }
            found = next;
        }
        let shown = |at: &Vec<u32>| {
            let names = at.iter().zip(dims).map(|(&p, d)| {
                let name = self.flat.dims.element_name(d.dim, p, &self.names);
                format!("'{name}'")
            });
            names.collect::<Vec<_>>().join(" and ")
        };
        match &found[pieces.len()][..] {
            [] => Ok(NONE),
            [one] => Ok(element_number(one, dims)),
            [one, other, ..] => Err(Fault::of_all(
                FindingKind::Subscript,
                format!(
                    "'{}' can be two elements, {}, or {}: give one of them a name without a comma",
                    self.canonical_element(text),
                    shown(one),
                    shown(other)
                ),
            )),
        }
    }

    /// Nothing but its own parts is in an equation that has no more than a
    /// table to stand for.
    pub fn is_blank(&self, equation: Option<NodeId>) -> bool {
        equation.is_none_or(|n| self.ast.is_zero_plus_zero(n))
    }
}

/// What is said of two that have one name.
pub fn of_one_name(what: &str, one: &str, other: &str) -> String {
    if one == other {
        format!("two {what} are named '{one}'")
    } else {
        format!(
            "two {what} have one name: '{one}' and '{other}' differ only in capitals, spaces or underscores"
        )
    }
}

/// The symbols of some names, each once. Whether a flow listed twice should
/// count twice is not something either format says; it counts once.
fn distinct(names: &mut Names, spelled: &[String]) -> Vec<Sym> {
    let mut out: Vec<Sym> = Vec::with_capacity(spelled.len());
    for s in spelled {
        let s = names.sym(s);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// What is said of a name that is of no variable.
pub fn unknown_variable<T>(names: &Names, name: Sym, span: Span) -> Lowered<T> {
    fault(
        FindingKind::UnknownVariable,
        span,
        format!("there is no variable named '{}'", names.str(name)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_in_quotes_are_in_names() {
        let split = |s: &'static str| between_commas(s).collect::<Vec<_>>();
        assert_eq!(split("a, b"), ["a", " b"]);
        assert_eq!(split("\"a, b\",c"), ["\"a, b\"", "c"]);
        assert_eq!(split(""), [""]);
    }
}
