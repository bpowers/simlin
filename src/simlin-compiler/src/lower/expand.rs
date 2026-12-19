// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A model where it is used, as variables of the flat project: the one that
//! runs, its modules, and each call of a function that is a model.

use super::expression::{are_given, several};
use super::models::{VarKind, unknown_variable};
use super::reference::Read;
use super::{
    Class, DEEPEST, Equation, Fault, Lower, Lowered, Scope, TABLE, Target, VAR, Var,
    equation::Context, fault, set_of,
};
use crate::dims::Pairing;
use crate::finding::FindingKind;
use crate::ir::{AXES, Axis, AxisId, ExprId, Index, Op, Renumber, VarId, bits, points};
use crate::names::{HIDDEN, PATH, Sym, hidden};
use crate::parse::{NodeId, Span};
use crate::table::Table;

impl Lower<'_> {
    /// Makes the variables of one use of a model, and gives its scope: `outer`
    /// are the dimensions of the equation it is used in, and `maker` the
    /// variable whose equation calls it, for one that is called. `path` is the
    /// models being expanded already.
    pub fn expand(
        &mut self,
        model: usize,
        prefix: String,
        outer: Vec<Axis>,
        mut path: Vec<usize>,
        maker: Option<VarId>,
    ) -> u32 {
        let id = self.flat.scopes.len() as u32;
        let first = self.flat.vars.len() as u32;
        path.push(model);
        self.flat.scopes.push(Scope {
            model,
            first,
            prefix,
            by: None,
            path,
            bound: Vec::new(),
            outer: outer.clone(),
            children: Vec::new(),
        });
        let mut wrong = Vec::new();
        let mut modules = Vec::new();
        for i in 0..self.models[model].vars.len() {
            let me = VarId(first + i as u32);
            let var = &self.models[model].vars[i];
            let (name, own) = (var.name, var.dims.clone());
            let is_module = matches!(var.kind, VarKind::Module(..));
            let tables = var.clauses.iter().any(|c| c.table.is_some());
            let blank =
                var.garbled.is_empty() && var.clauses.iter().all(|c| self.is_blank(c.equation));
            let mut dims: Vec<Axis> = outer.iter().chain(&own).copied().collect();
            // A variable there is no room for has none, so that whatever reads
            // it can go on to be lowered.
            let room = self.room_for(&dims, if tables { 1 + TABLE } else { 1 });
            let fits = room.is_ok();
            if let Err(f) = room {
                wrong.push((me, f));
                dims.clear();
            }
            let len = dims.iter().map(|d| d.len).product();
            let tables = if tables && fits {
                self.tables(model, i, len)
            } else {
                (0, 0)
            };
            let class = match () {
                _ if is_module => Class::Module,
                _ if blank && tables.1 > 0 => Class::Table,
                _ => Class::Value,
            };
            let (none, owner) = ((0, 0), maker.unwrap_or(me));
            self.flat.vars.push(Var {
                scope: id,
                name,
                class,
                dims,
                len,
                equations: none,
                initial: none,
                tables,
                written: maker.is_none(),
                made: false,
                owner,
                declared: Vec::new(),
            });
            self.todo.push(me);
            if is_module {
                modules.push(i as u32);
            }
        }
        // Once there is no room there is none for the rest, and saying so once
        // is enough.
        let mut told = false;
        for (v, f) in wrong {
            let large = f.kind == FindingKind::TooLarge;
            if !(large && told) {
                self.report(v, None, &f);
            }
            told |= large;
        }
        modules
            .iter()
            .for_each(|&i| self.expand_module(id, i, maker));
        id
    }

    /// Binds the ports of every module in a use of a model, those further out
    /// first: a table that is given to one may be passed on in it.
    pub fn connect_all(&mut self, scope: u32) {
        for (i, child) in self.flat.scopes[scope as usize].children.clone() {
            self.connect(scope, i);
            self.connect_all(child);
        }
    }

    /// Makes sure there is room for a variable over some dimensions, each
    /// element taking `each` numbers.
    pub fn room_for(&mut self, dims: &[Axis], each: u64) -> Lowered<()> {
        // One axis is left to count past: the set of them all has to have a
        // next.
        if dims.len() >= AXES {
            return Err(Fault::of_all(FindingKind::Unsupported, too_many_axes()));
        }
        let len = points(dims, set_of(dims.len()));
        self.room(
            len.saturating_mul(each).saturating_add(VAR),
            Span::default(),
        )
        .map_err(Fault::nowhere)
    }

    /// A variable's tables, by the first and how many there are: one for all
    /// its elements where only the clause for all of them has one, else one for
    /// each, empty for an element that has none.
    fn tables(&mut self, model: usize, i: usize, len: u32) -> (u32, u32) {
        let clauses = &self.models[model].vars[i].clauses;
        let shared = clauses
            .iter()
            .filter(|c| c.element.is_none())
            .find_map(|c| c.table);
        let own: Vec<(u32, u32)> = clauses
            .iter()
            .filter_map(|c| Some((c.element?, c.table?)))
            .collect();
        if let (Some(t), []) = (shared, &own[..]) {
            return (t, 1);
        }
        let all = &mut self.flat.tables;
        let rest = shared.map_or_else(Table::none, |t| all[t as usize].clone());
        let first = all.len() as u32;
        all.resize(all.len() + len as usize, rest);
        // The elements of an expansion are the variable's own, once for each of
        // the equation it is in.
        let each: u32 = self.models[model].vars[i]
            .dims
            .iter()
            .map(|d| d.len)
            .product();
        for (element, t) in own {
            for at in (element..len).step_by(each as usize) {
                all[(first + at) as usize] = all[t as usize].clone();
            }
        }
        (first, len)
    }

    fn expand_module(&mut self, scope: u32, i: u32, maker: Option<VarId>) {
        if self.full {
            return;
        }
        let s = &self.flat.scopes[scope as usize];
        let (v, path, outer) = (VarId(s.first + i), s.path.clone(), s.outer.clone());
        let VarKind::Module(target, _) = self.models[s.model].vars[i as usize].kind else {
            return;
        };
        let wrong = match self.by_name.get(&target) {
            None => Some((
                FindingKind::UnknownModel,
                format!("there is no model named '{}'", self.names.str(target)),
            )),
            Some(&m) if path.contains(&m) => {
                let way = self.way_round(&path, m);
                // The model that runs has a word of it too, as it is what does not
                // run. What a function makes is told of its caller anyway.
                if path.len() > 1 && maker.is_none() {
                    self.circle.get_or_insert_with(|| way.clone());
                }
                let message = format!("this module contains itself{way}");
                Some((FindingKind::Circle, message))
            }
            Some(_) if path.len() >= DEEPEST => Some((FindingKind::Unsupported, too_deep_models())),
            Some(&m) => {
                let prefix = format!("{}{PATH}", self.name_of(v));
                let is_of_whole = path.len() == 1;
                let child = self.expand(m, prefix, outer, path, maker);
                self.flat.scopes[child as usize].by = Some(v);
                self.flat.scopes[scope as usize].children.push((i, child));
                let circle = if is_of_whole {
                    self.circle.take()
                } else {
                    None
                };
                circle.map(|way| {
                    let message = format!("a module in this one contains itself{way}");
                    (FindingKind::Circle, message)
                })
            }
        };
        if let Some((kind, message)) = wrong {
            self.report(v, None, &Fault::of_all(kind, message));
        }
    }

    /// The models from `m` on, which are used inside each other, and `m` again:
    /// nothing for one that is in itself, which says it all.
    fn way_round(&self, path: &[usize], m: usize) -> String {
        let from = path.iter().position(|&p| p == m).unwrap_or(0);
        if from + 1 == path.len() {
            return String::new();
        }
        let name = |&m: &usize| self.project.models.get(m).map_or("", |m| &m.name[..]);
        let way: Vec<&str> = path[from..].iter().chain([&m]).map(name).collect();
        format!(": {}", way.join(" \u{2192} "))
    }

    /// Binds a module's ports to what is connected to them.
    fn connect(&mut self, scope: u32, i: u32) {
        let s = &self.flat.scopes[scope as usize];
        let v = VarId(s.first + i);
        let Some(&(_, child)) = s.children.iter().find(|c| c.0 == i) else {
            return;
        };
        let VarKind::Module(_, inputs) = &self.models[s.model].vars[i as usize].kind else {
            return;
        };
        let inputs = inputs.clone();
        let module = self.names.str(self.flat.var(v).name).to_string();
        let own = format!("{module}{PATH}");
        for (source, to) in inputs {
            let (from, to) = (self.names.str(source), self.names.str(to));
            let (from, to) = (from.to_string(), to.to_string());
            let its = format!("its connection from '{from}' to '{to}'");
            let model = self.flat.scopes[child as usize].model;
            let port = to.strip_prefix(&own).map(|name| self.names.sym(name));
            let port = port.and_then(|name| self.models[model].index.get(&name).copied());
            let nothing = match port {
                // One that a person has still to fill in.
                _ if from.is_empty() && to.is_empty() => continue,
                _ if to.is_empty() => format!("its connection from '{from}' is to nothing"),
                // It is as its other end lists it: a port has nothing of it.
                _ if from.starts_with(&own) => {
                    format!("{its} has no effect: what it is from is in '{module}' itself")
                }
                Some(port) => {
                    if from.is_empty() {
                        let message = format!("its connection to '{to}' is from nothing");
                        let nothing = Fault::of_all(FindingKind::UnknownVariable, message);
                        self.report(v, None, &nothing);
                    } else if let Err(mut f) = self.bind(scope, child, source, port) {
                        f.message = format!("in {its}, {}", f.message);
                        self.report(v, None, &f.nowhere());
                    }
                    continue;
                }
                None => match to.strip_prefix(&own) {
                    Some(name) => format!(
                        "{its} has no effect: the model '{}' has no input '{name}'",
                        self.project.models[model].name
                    ),
                    None => format!("{its} has no effect: '{to}' is not in '{module}'"),
                },
            };
            self.warn(v, FindingKind::NoPort, nothing);
        }
    }

    /// Gives a variable of the use of a model that is in `scope`, by its index
    /// in the model, the value of a variable there.
    fn bind(&mut self, scope: u32, child: u32, source: Sym, p: u32) -> Lowered<()> {
        let port = VarId(self.flat.scopes[child as usize].first + p);
        self.flat.scopes[child as usize].bound.push(p);
        self.text = None;
        let dims = self.flat.var(port).dims.clone();
        let cx = self.start(scope, port, &dims, None);
        let v = self.resolve(scope, source, Span::default())?;
        if self.flat.var(v).class == Class::Table {
            return self.bind_table(v, port);
        }
        let x = self.reference(&cx, v, None, Read::Each, Pairing::Full, Span::default())?;
        let equation = self.equation(port, None, x);
        let equations = self.keep(vec![equation]);
        let var = &mut self.flat.vars[port.0 as usize];
        (var.equations, var.class) = (equations, Class::Value);
        Ok(())
    }

    /// Has a variable of a module look things up in the tables of another.
    fn bind_table(&mut self, v: VarId, port: VarId) -> Lowered<()> {
        self.look_at_tables(v);
        let tables = self.flat.var(v).tables;
        let own = |v: VarId| {
            let var = self.flat.var(v);
            &var.dims[self.flat.scopes[var.scope as usize].outer.len()..]
        };
        if tables.1 != 1 && own(v) != own(port) {
            return Err(Fault::of_all(
                FindingKind::Dimensions,
                "each element has a table, and the two are not over the same dimensions",
            ));
        }
        let var = &mut self.flat.vars[port.0 as usize];
        (var.class, var.tables) = (Class::Table, tables);
        Ok(())
    }

    /// A call of a model by a name: its variables over the axes its arguments
    /// depend on, its parameters bound to them.
    pub fn instance(
        &mut self,
        cx: &Context,
        (name, model): (Sym, usize),
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let path = self.flat.scopes[cx.scope as usize].path.clone();
        if path.contains(&model) {
            let way = self.way_round(&path, model);
            let message = format!("this function calls itself{way}");
            return fault(FindingKind::Circle, span, message);
        }
        if path.len() >= DEEPEST {
            return fault(FindingKind::Unsupported, span, too_deep_models());
        }
        let Some((parameters, output)) = self.models[model].call.clone() else {
            unreachable!("only a function is called")
        };
        // One of the library's starts from its input where it is given nothing to
        // start from. A person's takes what they said it does. A parameter may be
        // left out where a file gives it a default (XMILE 1.0 section 4.8), but a
        // project has no place for one: the value that a parameter has by itself
        // is one that the reader made up.
        let is_librarys = self.names.str(name).starts_with(HIDDEN);
        let (given, takes) = (args.len(), parameters.len());
        if given > takes || (given < takes && !is_librarys) {
            let called = self.names.str(name).trim_start_matches(HIDDEN);
            let message = format!(
                "{} takes {}{}, but {given} {}",
                called.to_uppercase(),
                if is_librarys { "no more than " } else { "" },
                several(takes, "argument"),
                are_given(given)
            );
            return fault(FindingKind::Arguments, span, message);
        }
        let xs = args
            .iter()
            .map(|&a| self.expression(cx, a, read))
            .collect::<Lowered<Vec<ExprId>>>()?;
        let index = &self.models[model].index;
        let bound: Option<Vec<u32>> = parameters
            .iter()
            .take(xs.len())
            .map(|p| index.get(p).copied())
            .collect();
        let (Some(bound), Some(&value)) = (bound, index.get(&output)) else {
            return unknown_variable(&self.names, output, span);
        };
        let used = xs.iter().fold(0, |set, &x| set | self.flat.exprs.axes(x));
        let outer: Vec<Axis> = bits(used).map(|a| self.axes[a]).collect();
        let called = self.names.str(name).trim_start_matches(HIDDEN).to_string();
        let prefix = format!("{}{PATH}", self.hidden_name(cx.me, &called));
        // Expanding a model that has modules lowers what they are connected to,
        // which is not a part of this equation.
        let around = (std::mem::take(&mut self.axes), self.text);
        let owner = self.flat.var(cx.me).owner;
        let scope = self.expand(model, prefix, outer.clone(), path, Some(owner));
        self.connect_all(scope);
        (self.axes, self.text) = around;
        self.flat.scopes[scope as usize].by = Some(cx.me);
        let first = self.flat.scopes[scope as usize].first;
        // The parameters are over the axes used, which come first in their
        // equations.
        let mut renumber = Renumber([0; AXES]);
        let mut axes = Vec::with_capacity(self.axes.all.len());
        for a in bits(used).chain(bits(set_of(self.axes.all.len()) & !used)) {
            renumber.0[a as usize] = axes.len() as AxisId;
            axes.push(self.axes[a]);
        }
        for (p, x) in bound.into_iter().zip(xs) {
            self.flat.scopes[scope as usize].bound.push(p);
            let x = self.flat.exprs.copy(x, &mut renumber);
            let var = VarId(first + p);
            let e = Equation {
                var,
                target: Target::All,
                axes: axes.clone(),
                outer: outer.len() as u32,
                x,
                written: false,
                text: self.text,
            };
            self.flat.vars[var.0 as usize].equations = self.keep(vec![e]);
        }
        let v = VarId(first + value);
        let indexes: Vec<Index> = bits(used).map(Index::Axis).collect();
        if self.flat.var(v).dims.len() != indexes.len() {
            return fault(FindingKind::Dimensions, span, "its value is an array");
        }
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(v, access)))
    }

    /// A variable's name with the modules it is in before it.
    pub fn name_of(&self, v: VarId) -> String {
        let var = self.flat.var(v);
        format!(
            "{}{}",
            self.flat.scopes[var.scope as usize].prefix,
            self.names.str(var.name)
        )
    }

    /// A variable's name as an equation in a scope has it, which is the same in
    /// each use of its model; `this` for one that nobody wrote.
    pub fn name_in(&self, scope: u32, v: VarId) -> String {
        let name = self.name_of(v);
        if name.starts_with(HIDDEN) || self.flat.var(v).made {
            return "this".to_string();
        }
        let prefix = &self.flat.scopes[scope as usize].prefix;
        format!("'{}'", name.strip_prefix(&prefix[..]).unwrap_or(&name))
    }

    /// A name nobody has written, for what is made on the way to a variable's
    /// value.
    pub fn hidden_name(&mut self, me: VarId, what: &str) -> String {
        self.hidden += 1;
        hidden(&self.name_of(me), what, self.hidden - 1)
    }
}

fn too_deep_models() -> String {
    format!("models are used inside each other more than {DEEPEST} deep")
}

/// What is said of an equation, or of a variable, that needs more axes than
/// there are.
pub fn too_many_axes() -> String {
    format!("this needs more than {} dimensions at once", AXES - 1)
}
