// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Models read once, however many uses there are of them: their equations
//! parsed and their names looked up.

use super::{Fault, Lower, Lowered, fault};
use crate::dims::{DimId, NONE};
use crate::finding::{Finding, FindingKind};
use crate::ir::Axis;
use crate::names::{Map, Names, Sym};
use crate::parse::{NodeId, Span, parse};
use crate::project::{self, At, Kind, Variable};

/// A model, read.
pub struct Model {
    /// Its variables by name, as indexes into `vars`.
    pub index: Map<Sym, u32>,
    pub vars: Vec<ModelVar>,
    /// The variables that are its parameters and its value, for one that is
    /// called.
    pub call: Option<(Vec<Sym>, Sym)>,
}

pub struct ModelVar {
    pub name: Sym,
    pub kind: VarKind,
    pub dims: Vec<Axis>,
    pub clauses: Vec<Clause>,
    /// What is wrong with it as it is written, and in which clause; said only
    /// where the model is used.
    pub fault: Option<(Option<(usize, bool)>, Fault)>,
}

pub enum VarKind {
    Value,
    /// Its inflows and its outflows, each flow once.
    Stock(Vec<Sym>, Vec<Sym>),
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

impl Lower<'_> {
    /// Reads a model, and gives its index among those read.
    pub fn read_model(&mut self, m: &project::Model) -> usize {
        let mut model = Model {
            index: Map::default(),
            vars: Vec::with_capacity(m.variables.len()),
            call: None,
        };
        for (i, v) in m.variables.iter().enumerate() {
            let mut var = self.read_variable(v);
            if model.index.insert(var.name, i as u32).is_some() {
                let message = format!("two variables are named '{}'", v.name);
                var.fault = Some((
                    None,
                    Fault {
                        kind: FindingKind::Duplicate,
                        span: None,
                        message,
                    },
                ));
            }
            model.vars.push(var);
        }
        let id = self.models.len();
        let name = self.names.sym(&m.name);
        if let Some(call) = &m.call {
            let parameters = call.parameters.iter().map(|p| self.names.sym(p)).collect();
            model.call = Some((parameters, self.names.sym(&call.output)));
            self.calls.insert(name, id);
        }
        self.models.push(model);
        if self.by_name.insert(name, id).is_some() {
            let message = format!("two models are named '{}'", m.name);
            let kind = FindingKind::Duplicate;
            self.findings.push(Finding {
                kind,
                model: m.name.clone(),
                variable: None,
                place: None,
                message,
            });
        }
        id
    }

    fn read_variable(&mut self, v: &Variable) -> ModelVar {
        let mut wrong = None;
        let mut dims = Vec::with_capacity(v.dimensions.len());
        for d in &v.dimensions {
            let name = self.names.sym(d);
            let (kind, message) = match self.flat.dims.named(name) {
                Some(dim) if self.flat.dims.len(dim) > 0 => {
                    dims.push(Axis {
                        dim,
                        len: self.flat.dims.len(dim),
                    });
                    let Some(wrong) = self.wrong_part(dim) else {
                        continue;
                    };
                    wrong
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
            wrong = Some((
                None,
                Fault {
                    kind,
                    span: None,
                    message,
                },
            ));
        }
        let mut clauses = Vec::with_capacity(v.clauses.len());
        for (k, c) in v.clauses.iter().enumerate() {
            let mut clause = Clause::default();
            let read = match self.read_clause(c, &dims, &mut clause) {
                Ok(()) => None,
                Err((initial, f)) => Some((Some((k, initial)), f)),
            };
            wrong = wrong.or(read);
            clauses.push(clause);
        }
        let kind = match &v.kind {
            Kind::Value => VarKind::Value,
            Kind::Stock { inflows, outflows } => VarKind::Stock(
                distinct(&mut self.names, inflows),
                distinct(&mut self.names, outflows),
            ),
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
            fault: wrong,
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

    /// Reads a clause into `clause`, or says what is wrong and whether it is in
    /// the initial equation.
    fn read_clause(
        &mut self,
        c: &project::Clause,
        dims: &[Axis],
        clause: &mut Clause,
    ) -> Result<(), (bool, Fault)> {
        if let At::Element(names) = &c.at {
            let element = self.element(names, dims);
            clause.element = Some(element);
            if element == NONE {
                return Ok(());
            }
        }
        for (text, initial) in [(&c.equation, false), (&c.initial, true)] {
            let Some(text) = text else { continue };
            let read = parse(text, &mut self.names, &mut self.ast);
            let read = read.map_err(|e| {
                (
                    initial,
                    Fault {
                        kind: FindingKind::Syntax,
                        span: Some(e.span),
                        message: e.message.into(),
                    },
                )
            })?;
            *(if initial {
                &mut clause.initial
            } else {
                &mut clause.equation
            }) = read;
        }
        if let Some(table) = &c.table {
            self.flat.tables.push(table.clone());
            clause.table = Some(self.flat.tables.len() as u32 - 1);
            if let Some(message) = table.fault() {
                return Err((
                    false,
                    Fault {
                        kind: FindingKind::Table,
                        span: None,
                        message,
                    },
                ));
            }
        }
        Ok(())
    }

    /// The number of the element that names with commas between them are of, or
    /// `NONE`.
    fn element(&mut self, text: &str, dims: &[Axis]) -> u32 {
        let names: Vec<Sym> = between_commas(text).map(|n| self.names.sym(n)).collect();
        let on = |(&n, d): (&Sym, &Axis)| {
            self.flat
                .dims
                .position(d.dim, n, &self.names)
                .unwrap_or(NONE)
        };
        let at: Vec<u32> = names.iter().zip(dims).map(on).collect();
        if names.len() != dims.len() || at.contains(&NONE) {
            return NONE;
        }
        // Where the variable has more elements than there is a number for,
        // using it says so.
        at.iter()
            .zip(dims)
            .fold(0u32, |e, (i, d)| e.saturating_mul(d.len).saturating_add(*i))
    }

    /// Nothing but its own parts is in an equation that has no more than a
    /// table to stand for.
    pub fn is_blank(&self, equation: Option<NodeId>) -> bool {
        equation.is_none_or(|n| self.ast.is_zero_plus_zero(n))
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
