// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What reads what: for each variable of a model, the names of that model that
//! its texts have, as they are written.
//!
//! This is the model a person sees, before its modules and functions are
//! expanded: what is given to a `SMTH1` is read by the variable that calls it,
//! and what a module has inside is read by way of the module. It holds of an
//! equation that is wrong too, for as much of it as can be read.

use super::models::{ModelVar, VarKind};
use super::{Lower, library};
use crate::finding::Limits;
use crate::ir::Axis;
use crate::names::HIDDEN;
use crate::project::{ConveyorOption, Kind, Project, Spread};
use simlin_base::dimensions::{DimId, NONE, Pairing};
use simlin_base::function::Function;
use simlin_base::names::{Map, PATH, Sym};
use simlin_base::parse::{List, Node, NodeId, names_in, parse};

/// What a variable reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reads {
    /// Each name once for each way it is read, in the order they come.
    pub reads: Vec<Read>,
    /// Whether a text of it is no equation: what else it may come to read no one
    /// knows.
    pub is_garbled: bool,
}

/// One name that a variable reads, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// The canonical name of a variable of the model, or of a module of it.
    pub name: String,
    /// What of it is read, where it is a module and that is inside: the canonical
    /// name that has in the module's model, by way of a module there too.
    pub inside: Option<String>,
    /// Whether it is read as the run starts and never after: by a stock's
    /// equation or an initial one, by `INIT`, and by what a function or a
    /// module does with it.
    pub at_start: bool,
    /// Whether something is looked up in it, and it is not read as a value.
    pub is_table: bool,
    /// Whether it is one of the flows of the stock that reads it, which no text
    /// says.
    pub is_flow: bool,
    /// The option of a conveyor or of a leak that it is in, if it is in none of
    /// the variable's equations.
    pub option: Option<ConveyorOption>,
    /// Whether it is in a text that is no equation, and what is to come of it
    /// is still open.
    pub is_garbled: bool,
}

impl Read {
    /// The name that what is read has in the model that reads it: that of a
    /// variable, or a module's and that of what is inside it, as `module·output`.
    pub fn path(&self) -> String {
        match &self.inside {
            None => self.name.clone(),
            Some(inside) => format!("{}{PATH}{inside}", self.name),
        }
    }
}

/// What each variable of a model reads, in the order of its variables; `None`
/// for a model the project does not have.
pub fn reads(project: &Project, model: &str) -> Option<Vec<Reads>> {
    let mut reader = Reader {
        lower: Lower::new(project, Limits::default()),
        steps: Map::default(),
    };
    let name = reader.lower.names.sym(model);
    let model = *reader.lower.by_name.get(&name)?;
    let variables = 0..project.models[model].variables.len();
    Some(variables.map(|i| reader.variable(model, i)).collect())
}

/// Where a text stands.
#[derive(Clone, Copy)]
struct At<'a> {
    model: usize,
    /// The name of the variable it is of.
    me: Sym,
    /// The dimensions of the variable it is of.
    dims: &'a [DimId],
    /// Whether it is read as the run starts alone.
    at_start: bool,
    /// Whether it is under a function that goes through arrays, where a
    /// dimension's name is that dimension.
    through: bool,
    /// Whether it is inside `PREVIOUS`, where `SELF` is the variable itself.
    lagged: Option<Sym>,
    /// Whether the text is no equation.
    garbled: bool,
    /// Whether it is no text, but a stock's list of its flows.
    flow: bool,
    option: Option<ConveyorOption>,
}

struct Reader<'a> {
    lower: Lower<'a>,
    /// The names that something in a model reads at each step, for each model
    /// that was asked about; `None` while that is being found out.
    steps: Map<usize, Option<Map<Sym, ()>>>,
}

impl Reader<'_> {
    fn variable(&mut self, model: usize, i: usize) -> Reads {
        let mut out = Reads::default();
        let var = &self.lower.models[model].vars[i];
        let (name, dims) = (var.name, dims_of(var));
        let is_stock = matches!(var.kind, VarKind::Stock(..) | VarKind::Conveyor);
        let at = At {
            model,
            me: name,
            dims: &dims,
            at_start: is_stock,
            through: false,
            lagged: None,
            garbled: false,
            flow: false,
            option: None,
        };
        if let VarKind::Stock(inflows, outflows) = &var.kind {
            let flows: Vec<Sym> = inflows.iter().chain(outflows).copied().collect();
            let at = At {
                at_start: false,
                flow: true,
                ..at
            };
            for flow in flows {
                self.mention(at, flow, false, &mut out.reads);
            }
        }
        let var = &self.lower.models[model].vars[i];
        if let VarKind::Module(of, inputs) = &var.kind {
            let (of, inputs) = (*of, inputs.clone());
            for (source, port) in inputs {
                let at_start = !self.is_read_at_steps(name, of, port);
                self.mention(At { at_start, ..at }, source, false, &mut out.reads);
            }
        } else {
            let texts: Vec<_> = var
                .clauses
                .iter()
                .map(|c| (c.equation, c.initial))
                .collect();
            for (equation, initial) in texts {
                if let Some(n) = equation {
                    self.node(at, n, &mut out.reads);
                }
                if let Some(n) = initial {
                    self.node(
                        At {
                            at_start: true,
                            ..at
                        },
                        n,
                        &mut out.reads,
                    );
                }
            }
            self.garbled(at, i, &mut out);
            self.left_out(at, i, &mut out);
            self.of_conveyor(at, i, &mut out);
        }
        // What a module has inside gives it nothing, though Stella writes such
        // connections.
        let own = self.lower.names.str(name);
        out.reads.retain(|r| r.inside.is_none() || r.name != own);
        let mut kept: Vec<Read> = Vec::with_capacity(out.reads.len());
        for read in out.reads {
            if !kept.contains(&read) {
                kept.push(read);
            }
        }
        Reads { reads: kept, ..out }
    }

    /// What a conveyor names beside its equation: its flows and what is in its
    /// options. What a leak's options name is read by the leak, and the table
    /// that says where an inflow's material is put by that flow.
    fn of_conveyor(&mut self, at: At, i: usize, out: &mut Reads) {
        let Some(written) = self.lower.project.models.get(at.model) else {
            return;
        };
        let at = At {
            at_start: false,
            ..at
        };
        if let Kind::Conveyor(c) = &written.variables[i].kind {
            let flows = written.variables[i].kind.flows().into_iter().flatten();
            for flow in flows.flatten() {
                let flow = self.lower.names.sym(flow);
                self.mention(At { flow: true, ..at }, flow, false, &mut out.reads);
            }
            self.options(at, &c.options(), out);
            return;
        }
        if !self.lower.models[at.model].conveyors.drive(i as u32) {
            return;
        }
        for v in &written.variables {
            let Kind::Conveyor(c) = &v.kind else { continue };
            for outflow in &c.outflows {
                if let Some(leak) = &outflow.leak
                    && self.lower.names.sym(&outflow.flow) == at.me
                {
                    self.options(at, &leak.options(), out);
                }
            }
            for inflow in &c.inflows {
                if let Spread::Table(table) = &inflow.spread
                    && self.lower.names.sym(&inflow.flow) == at.me
                {
                    let table = self.lower.names.sym(table);
                    self.mention(at, table, true, &mut out.reads);
                }
            }
        }
    }

    fn options(&mut self, at: At, options: &[(ConveyorOption, Option<&str>)], out: &mut Reads) {
        for (option, text) in options {
            let option = Some(*option);
            self.text(At { option, ..at }, text.unwrap_or_default(), out);
        }
    }

    /// What a text reads that is no clause of its variable.
    fn text(&mut self, at: At, text: &str, out: &mut Reads) {
        match parse(text, &mut self.lower.names, &mut self.lower.ast) {
            Ok(None) => {}
            Ok(Some(n)) => self.node(at, n, &mut out.reads),
            Err(_) => self.names_of(at, text, false, out),
        }
    }

    /// The names in the texts of a variable that are no equations.
    fn garbled(&mut self, at: At, i: usize, out: &mut Reads) {
        let garbled = self.lower.models[at.model].vars[i].garbled.clone();
        for (clause, initial) in garbled {
            let clause = &self.lower.project.models[at.model].variables[i].clauses[clause];
            let text = if initial {
                &clause.initial
            } else {
                &clause.equation
            };
            self.names_of(at, text.as_deref().unwrap_or(""), initial, out);
        }
    }

    /// The names in a text that is no equation, `initial` being whether it is of
    /// an initial one.
    fn names_of(&mut self, at: At, text: &str, initial: bool, out: &mut Reads) {
        out.is_garbled = true;
        let names = names_in(text, &mut self.lower.names);
        let at = At {
            at_start: at.at_start || initial,
            garbled: true,
            ..at
        };
        for (name, in_subscript) in names {
            let dims = &self.lower.flat.dims;
            let is_dimension = dims.named(name).is_some() || dims.is_element(name);
            if !(in_subscript && is_dimension) {
                self.mention(at, name, false, &mut out.reads);
            }
        }
    }

    /// What the equations of a variable name that are for no element of it. No
    /// run has them, so nothing else reads them.
    fn left_out(&mut self, at: At, i: usize, out: &mut Reads) {
        // The compiler's own functions are models that the project does not have,
        // and are written as they should be.
        let Some(written) = self.lower.project.models.get(at.model) else {
            return;
        };
        let written = &written.variables[i];
        let clauses = &self.lower.models[at.model].vars[i].clauses;
        let of_nothing: Vec<_> = clauses
            .iter()
            .zip(&written.clauses)
            .filter(|(c, _)| c.element == Some(NONE))
            .flat_map(|(_, w)| [(w.equation.clone(), false), (w.initial.clone(), true)])
            .collect();
        for (text, initial) in of_nothing {
            let Some(text) = text else { continue };
            let at_start = at.at_start || initial;
            self.text(At { at_start, ..at }, &text, out);
        }
    }

    /// Notes a read of whatever variable a name is of, if it is of any.
    fn mention(&mut self, at: At, name: Sym, is_table: bool, out: &mut Vec<Read>) {
        let Some((name, inside)) = self.owner(at.model, name) else {
            return;
        };
        out.push(Read {
            name: self.lower.names.str(name).to_string(),
            inside,
            at_start: at.at_start,
            is_table,
            is_flow: at.flow,
            option: at.option,
            is_garbled: at.garbled,
        });
    }

    /// The variable of a model that a name is of, or the module that it is
    /// inside of and its name there.
    fn owner(&mut self, model: usize, name: Sym) -> Option<(Sym, Option<String>)> {
        let text = self.lower.names.str(name);
        if let Some(own) = text.strip_prefix(PATH) {
            let own = own.to_string();
            let own = self.lower.names.sym(&own);
            return self.owner(model, own);
        }
        let model = &self.lower.models[model];
        if model.index.contains_key(&name) {
            return Some((name, None));
        }
        let (head, inside) = text.split_once(PATH)?;
        let head = self.lower.names.get(head)?;
        let module = &model.vars[*model.index.get(&head)? as usize];
        matches!(module.kind, VarKind::Module(..)).then(|| (head, Some(inside.to_string())))
    }

    /// The dimensions of the variable that a name is of, by way of modules.
    fn dims_named(&mut self, model: usize, name: Sym) -> Vec<DimId> {
        let of = &self.lower.models[model];
        if let Some(&i) = of.index.get(&name) {
            return dims_of(&of.vars[i as usize]);
        }
        let text = self.lower.names.str(name);
        let Some((head, rest)) = text.split_once(PATH) else {
            return Vec::new();
        };
        let (head, rest) = (self.lower.names.get(head), rest.to_string());
        let inside = if text.starts_with(PATH) {
            Some(model)
        } else {
            let module = head.and_then(|h| of.index.get(&h));
            module.and_then(|&i| match of.vars[i as usize].kind {
                VarKind::Module(of, _) => self.lower.by_name.get(&of).copied(),
                _ => None,
            })
        };
        let rest = self.lower.names.sym(&rest);
        inside.map_or_else(Vec::new, |model| self.dims_named(model, rest))
    }

    fn node(&mut self, at: At, n: NodeId, out: &mut Vec<Read>) {
        match self.lower.ast.node(n) {
            Node::Number(_) | Node::Star | Node::StarOf(_) | Node::Position(_) => {}
            Node::List(items) => {
                let items = self.lower.ast.list(items).to_vec();
                items.into_iter().for_each(|n| self.node(at, n, out));
            }
            Node::Name(name) => {
                // As the name is understood where it stands
                // (`Lower::name`): a dimension of the equation's, or of what
                // goes through one, and else a variable before an element.
                let dims = &self.lower.flat.dims;
                let is_position = dims.named(name).is_some_and(|d| {
                    at.through || dims.pair(&[d], at.dims, Pairing::Direct)[0].is_some()
                });
                if is_position
                    || dims
                        .qualified(self.lower.names.str(name), &self.lower.names)
                        .is_some()
                {
                    return;
                }
                let own = at.lagged.filter(|_| self.lower.names.str(name) == "self");
                self.mention(at, own.unwrap_or(name), false, out);
            }
            Node::Index(name, subscripts) => {
                self.mention(at, name, false, out);
                self.subscripts(at, name, subscripts, out);
            }
            Node::Call(f, args) => {
                let args = self.lower.ast.list(args).to_vec();
                self.call(at, f, &args, out);
            }
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) | Node::Transpose(a) => {
                self.node(at, a, out);
            }
            Node::Binary(..) => {
                let terms = self.lower.ast.terms(n).into_iter();
                terms.for_each(|n| self.node(at, n, out));
            }
            Node::Range(a, b) => {
                [a, b].into_iter().for_each(|n| self.node(at, n, out));
            }
            Node::If(a, b, c) => {
                [a, b, c].into_iter().for_each(|n| self.node(at, n, out));
            }
        }
    }

    /// What the subscripts of a variable read: those that are no element of the
    /// dimension they are for, and no dimension.
    fn subscripts(&mut self, at: At, of: Sym, list: List, out: &mut Vec<Read>) {
        let own = self.dims_named(at.model, of);
        let subscripts = self.lower.ast.list(list).to_vec();
        for (k, n) in subscripts.into_iter().enumerate() {
            if let Some(&dim) = own.get(k) {
                self.subscript(at, dim, n, out);
            } else {
                self.node(at, n, out);
            }
        }
    }

    fn subscript(&mut self, at: At, dim: DimId, n: NodeId, out: &mut Vec<Read>) {
        let dims = &self.lower.flat.dims;
        match self.lower.ast.node(n) {
            Node::Name(name) => {
                let axis = Axis {
                    dim,
                    len: dims.len(dim),
                };
                let is_dimension = dims.named(name).is_some_and(|d| {
                    at.through || dims.pair(&[d], at.dims, Pairing::Direct)[0].is_some()
                });
                if self.lower.fixed(axis, n).is_none() && !is_dimension {
                    self.mention(at, name, false, out);
                }
            }
            Node::Range(from, to) => {
                self.subscript(at, dim, from, out);
                self.subscript(at, dim, to, out);
            }
            _ => self.node(at, n, out),
        }
    }

    fn call(&mut self, at: At, f: Sym, args: &[NodeId], out: &mut Vec<Read>) {
        let at_start = At {
            at_start: true,
            ..at
        };
        // As a call is understood (`Lower::call`): a function that the project
        // has as a model, one of the compiler's, or a table by its name.
        if let Some(&model) = self.lower.calls.get(&f).filter(|m| **m != at.model) {
            return self.given(at, model, args, out);
        }
        use Function as F;
        match Function::from_sym(f) {
            Some(F::Lookup | F::LookupForward | F::LookupBackward | F::LookupExtrapolate) => {
                if let Some((&table, rest)) = args.split_first() {
                    match self.lower.ast.node(table) {
                        Node::Name(name) => self.mention(at, name, true, out),
                        Node::Index(name, subscripts) => {
                            self.mention(at, name, true, out);
                            self.subscripts(at, name, subscripts, out);
                        }
                        _ => self.node(at, table, out),
                    }
                    rest.iter().for_each(|&a| self.node(at, a, out));
                }
            }
            // Whether it is given its value is no read of it.
            Some(F::IsModuleInput) => {}
            Some(F::Init) => args.iter().for_each(|&a| self.node(at_start, a, out)),
            // Before the first step, and how long a fixed delay is.
            Some(function @ (F::Previous | F::Delay)) => {
                let lagged = at.lagged.or((function == F::Previous).then_some(at.me));
                for (i, &a) in args.iter().enumerate() {
                    self.node(
                        if i == 0 {
                            At { lagged, ..at }
                        } else {
                            at_start
                        },
                        a,
                        out,
                    );
                }
            }
            Some(function) => {
                let goes_through = match function {
                    F::VectorElmMap | F::VectorSortOrder | F::Rank => args.len(),
                    F::AllocateAvailable | F::AllocateByPriority => 2,
                    _ => function.reduced(args.len()),
                };
                for (i, &a) in args.iter().enumerate() {
                    let through = at.through || i < goes_through;
                    self.node(At { through, ..at }, a, out);
                }
            }
            None => {
                let name = self.lower.names.str(f).to_string();
                if let Some((model, order)) = self.library(&name) {
                    let mut args = args.to_vec();
                    if order && args.len() > 2 {
                        let order = args.remove(2);
                        self.node(at_start, order, out);
                    }
                    return self.given(at, model, &args, out);
                }
                self.mention(at, f, true, out);
                args.iter().for_each(|&a| self.node(at, a, out));
            }
        }
    }

    /// The model of a function that is one of the compiler's own, and whether a
    /// call has its order among the arguments.
    fn library(&mut self, name: &str) -> Option<(usize, bool)> {
        // What is given to one of any order is used as by one of the first.
        let (target, order) = match name {
            "smthn" => ("smth1", true),
            "delayn" => ("delayn1", true),
            _ => (name, false),
        };
        let own = self.lower.names.sym(&format!("{HIDDEN}{target}"));
        if let Some(&m) = self.lower.by_name.get(&own) {
            return Some((m, order));
        }
        let mut m = library::function(target)?;
        m.name = format!("{HIDDEN}{target}");
        Some((self.lower.read_model(&m), order))
    }

    /// What is given to a function that is a model.
    fn given(&mut self, at: At, model: usize, args: &[NodeId], out: &mut Vec<Read>) {
        let call = self.lower.models[model].call.clone();
        let (parameters, output) =
            call.unwrap_or_else(|| unreachable!("only a function is called"));
        for (i, &a) in args.iter().enumerate() {
            let p = parameters.get(i);
            let at_steps = p.is_none_or(|p| *p == output || self.reads_at_steps(model, *p));
            let at_start = at.at_start || !at_steps;
            self.node(At { at_start, ..at }, a, out);
        }
    }

    /// Whether a module's connection to `port` is to something its model reads
    /// at each step, or to nothing.
    fn is_read_at_steps(&mut self, module: Sym, of: Sym, port: Sym) -> bool {
        let Some(&model) = self.lower.by_name.get(&of) else {
            return true;
        };
        let names = &self.lower.names;
        let own = format!("{}{PATH}", names.str(module));
        let port = names.str(port).strip_prefix(&own[..]).map(str::to_string);
        port.is_none_or(|port| {
            let port = self.lower.names.sym(&port);
            self.reads_at_steps(model, port)
        })
    }

    /// Whether anything in a model reads one of its variables at each step.
    fn reads_at_steps(&mut self, model: usize, name: Sym) -> bool {
        if let Some(known) = self.steps.get(&model) {
            // One that uses itself has no meaning, and is told of as wrong.
            return known.as_ref().is_none_or(|known| known.contains_key(&name));
        }
        self.steps.insert(model, None);
        let mut known: Map<Sym, ()> = Map::default();
        for i in 0..self.lower.models[model].vars.len() {
            for read in self.variable(model, i).reads {
                if !read.at_start {
                    known.insert(self.lower.names.sym(&read.name), ());
                }
            }
        }
        let is = known.contains_key(&name);
        self.steps.insert(model, Some(known));
        is
    }
}

fn dims_of(var: &ModelVar) -> Vec<DimId> {
    var.dims.iter().map(|d| d.dim).collect()
}
