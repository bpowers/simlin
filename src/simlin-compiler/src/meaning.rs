// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the equations of a variable come to, as a text that two spellings of one
//! equation share: `x` and `x[D]` in an equation over `D`, a call and the same
//! call with a range written out. It is for a host that has to know whether
//! another project's variable is the same.
//!
//! The text is of the equations as they are lowered, before anything is put in
//! order or shared. A variable of the model is in it by its name, and what was made
//! for an equation (the stocks of a `SMTH1`, what a `PREVIOUS` keeps) by all that
//! is in it, since nothing else tells one from another.

use std::fmt::Write as _;

use crate::finding::Limits;
use crate::ir::{Access, Axis, AxisId, AxisSet, ExprId, Index, Op, VarId, bits};
use crate::lower::{Class, Flat, Models, Target};
use crate::project::Project;
use simlin_base::names::Map;

/// A model whose variables can be asked what their equations come to.
pub struct Meanings {
    flat: Flat,
    /// How many variables the model has: the first of the list.
    own: u32,
}

impl Meanings {
    /// The meanings of the variables of a model of a project, one that does not run
    /// too; `None` where the project has no such model.
    pub fn new(project: &Project, model: &str) -> Option<Meanings> {
        let of_it = Project {
            main: model.to_string(),
            ..project.clone()
        };
        let mut models = Models::new(&of_it, Limits::default());
        let main = models.main().ok()?;
        let own = project.models.get(main)?.variables.len() as u32;
        let flat = models.lower(main).flat;
        Some(Meanings { flat, own })
    }

    /// What the equations of a variable come to, the same text for the same meaning;
    /// `None` for one that there is none of, that has no equations, or that has
    /// something wrong with it. Its tables are not in it.
    pub fn of(&self, variable: &str) -> Option<String> {
        let name = self.flat.names.get(variable)?;
        let v = (0..self.own).find(|&v| self.flat.var(VarId(v)).name == name)?;
        if self.flat.var(VarId(v)).class == Class::Table {
            return None;
        }
        let mut writer = Writer {
            flat: &self.flat,
            inside: Map::default(),
            out: String::new(),
            is_whole: true,
        };
        writer.definition(VarId(v));
        writer.is_whole.then_some(writer.out)
    }
}

struct Writer<'a> {
    flat: &'a Flat,
    /// What was made for the equation, by the order that it was come to.
    inside: Map<VarId, usize>,
    out: String,
    is_whole: bool,
}

/// The axes of an equation by the order that they are come to.
struct Known<'a> {
    axes: &'a [Axis],
    met: Vec<AxisId>,
}

impl Writer<'_> {
    fn put(&mut self, what: std::fmt::Arguments) {
        let _ = self.out.write_fmt(what);
    }

    /// All that is in a variable.
    fn definition(&mut self, v: VarId) {
        let var = self.flat.var(v).clone();
        self.is_whole &= !matches!(var.class, Class::Broken | Class::Module);
        self.put(format_args!("({:?}", var.class));
        if var.class == Class::Table {
            let (first, count) = (var.tables.0 as usize, var.tables.1 as usize);
            let tables = &self.flat.tables[first..first + count];
            self.put(format_args!(" {tables:?}"));
        }
        for (what, range) in [("=", var.equations), ("start", var.initial)] {
            for e in range.0..range.1 {
                self.put(format_args!(" {what}"));
                self.equation(e as usize);
            }
        }
        match var.class {
            Class::Delayed => self.variable(VarId(var.tables.0)),
            Class::Belt => {
                let shape = &self.flat.conveyors[var.tables.0 as usize].shape;
                self.put(format_args!(" {shape:?}"));
            }
            _ => {}
        }
        self.put(format_args!(")"));
    }

    fn equation(&mut self, e: usize) {
        let e = self.flat.equations[e].clone();
        match e.target {
            Target::All => {}
            Target::One(element) => self.put(format_args!("[{element}]")),
            Target::Part(p) => {
                let part = &self.flat.parts[p as usize];
                self.put(format_args!("{part:?}"));
            }
        }
        let mut known = Known {
            axes: &e.axes,
            met: Vec::new(),
        };
        for a in 0..e.outer {
            self.axis(a as AxisId, &mut known);
        }
        self.expression(e.x, &mut known);
    }

    /// An axis by its place among those that were come to, and the first time with
    /// what it goes along.
    fn axis(&mut self, a: AxisId, known: &mut Known) {
        if let Some(nth) = known.met.iter().position(|m| *m == a) {
            return self.put(format_args!(" @{nth}"));
        }
        let dim = known.axes[a as usize].dim;
        let name = self.flat.names.str(self.flat.dims.name(dim));
        let nth = known.met.len();
        let _ = write!(self.out, " @{nth}:{name:?}");
        known.met.push(a);
    }

    fn axes(&mut self, set: AxisSet, known: &mut Known) {
        bits(set).for_each(|a| self.axis(a, known));
    }

    /// A variable that is read: by its name, or by all that is in it.
    fn variable(&mut self, v: VarId) {
        let var = self.flat.var(v);
        if var.written {
            let name = self.flat.name(v);
            return self.put(format_args!(" {name:?}"));
        }
        if let Some(&nth) = self.inside.get(&v) {
            return self.put(format_args!(" #{nth}"));
        }
        let nth = self.inside.len();
        self.inside.insert(v, nth);
        self.put(format_args!(" #{nth}:"));
        self.definition(v);
    }

    fn access(&mut self, a: Access, known: &mut Known) {
        self.put(format_args!("["));
        for i in self.flat.exprs.indexes(a) {
            match *i {
                Index::At(at) => self.put(format_args!(" {at}")),
                Index::Axis(a) => self.axis(a, known),
                Index::Map(a, m) => {
                    self.axis(a, known);
                    let map = self.flat.dims.map(m);
                    self.put(format_args!("{map:?}"));
                }
                Index::Computed(x) => self.expression(x, known),
            }
        }
        self.put(format_args!("]"));
    }

    fn expression(&mut self, x: ExprId, known: &mut Known) {
        let exprs = &self.flat.exprs;
        self.put(format_args!("("));
        let parts: &[ExprId] = match exprs.op(x) {
            Op::Const(v) => {
                self.put(format_args!("{v:?}"));
                &[]
            }
            Op::Clock(clock) => {
                self.put(format_args!("{clock:?}"));
                &[]
            }
            Op::Position(a) => {
                self.axis(a, known);
                &[]
            }
            Op::PositionIn(a, m) => {
                self.axis(a, known);
                let map = self.flat.dims.map(m);
                self.put(format_args!("{map:?}"));
                &[]
            }
            Op::Load(v, a) => {
                self.variable(v);
                self.access(a, known);
                &[]
            }
            Op::Nowhere(v, ..) => {
                self.put(format_args!("nowhere"));
                self.variable(v);
                &[]
            }
            Op::Unary(op, a) => {
                self.put(format_args!("{op:?}"));
                &[a]
            }
            Op::Binary(op, a, b) => {
                self.put(format_args!("{op:?}"));
                &[a, b]
            }
            Op::Ternary(op, a, b, c) => {
                self.put(format_args!("{op:?}"));
                &[a, b, c]
            }
            Op::Lookup(mode, v, a, x) => {
                self.put(format_args!("lookup {mode:?}"));
                self.variable(v);
                self.access(a, known);
                &[x]
            }
            Op::Reduce(reducer, set, x) => {
                self.put(format_args!("{reducer:?}"));
                self.axes(set, known);
                &[x]
            }
            Op::Select(set, args) => {
                self.put(format_args!("select"));
                self.axes(set, known);
                exprs.args(args)
            }
            Op::Array(function, set, args) => {
                self.put(format_args!("{function:?}"));
                self.axes(set, known);
                exprs.args(args)
            }
            Op::Belt(part, v, a, args) => {
                self.put(format_args!("belt {part:?}"));
                self.variable(v);
                self.access(a, known);
                exprs.args(args)
            }
        };
        for &x in parts {
            self.expression(x, known);
        }
        self.put(format_args!(")"));
    }
}
