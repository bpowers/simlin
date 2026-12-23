// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An equation's tree to operations.

use super::equation::{Active, Context, Where};
use super::fault;
use super::models::unknown_variable;
use super::reference::{Read, Star, not_over};
use super::{FindingKind, Lower, Lowered, library, listed};
use crate::ir::{Axis, Binary, Clock, ExprId, Op, Ternary, Unary};
use crate::names::HIDDEN;
use crate::table::Mode;
use simlin_base::datamodel::DimensionElements;
use simlin_base::dimensions::{DimId, NONE, Pairing};
use simlin_base::function::Function;
use simlin_base::names::{PATH, Sym};
use simlin_base::parse::{Node, NodeId, Span, is_word};

impl Lower<'_> {
    pub fn expression(&mut self, cx: &Context, n: NodeId, read: Read) -> Lowered<ExprId> {
        let span = self.ast.span(n);
        self.room(0, span)?;
        self.flat.exprs.here = span;
        let x = self.node(cx, n, read, span)?;
        // Lowering the arguments of a call moved on to their text; what stands
        // for the call has all of it.
        self.whole(cx, x, span)
    }

    /// What a text came to: an operation that stands for all of it.
    fn whole(&mut self, cx: &Context, x: ExprId, span: Span) -> Lowered<ExprId> {
        self.flat.exprs.here = span;
        self.flat.exprs.set_span(x, span);
        let x = self.held(cx, x)?;
        self.flat.exprs.set_span(x, span);
        Ok(x)
    }

    fn node(&mut self, cx: &Context, n: NodeId, read: Read, span: Span) -> Lowered<ExprId> {
        match self.ast.node(n) {
            Node::Number(v) => Ok(self.flat.exprs.number(v)),
            Node::Name(s) => self.name(cx, s, read, span),
            Node::Index(s, subscripts) => {
                let v = self.resolve(cx.scope, s, span)?;
                let subscripts = self.ast.list(subscripts).to_vec();
                if let Some(x) = self.slat(cx, v, &subscripts, read, span)? {
                    return Ok(x);
                }
                self.reference(cx, v, Some(&subscripts), read, Pairing::Direct, span)
            }
            Node::List(_) => self.listed(cx),
            Node::Call(f, args) => {
                let args = self.ast.list(args).to_vec();
                self.call(cx, f, &args, read, span)
            }
            Node::Negate(a) => {
                let a = self.expression(cx, a, read)?;
                self.flat.exprs.here = span;
                let zero = self.flat.exprs.number(0.0);
                Ok(self.flat.exprs.binary(Binary::Sub, zero, a))
            }
            Node::Plus(a) => self.expression(cx, a, read),
            Node::Not(a) => {
                let a = self.expression(cx, a, read)?;
                self.flat.exprs.here = span;
                Ok(self.flat.exprs.unary(Unary::Not, a))
            }
            Node::Transpose(a) => {
                let mut turned = cx.clone();
                turned.active.reverse();
                self.expression(&turned, a, read)
            }
            // From the first term on, however many there are.
            Node::Binary(..) => {
                let mut chain = Vec::new();
                let mut first = n;
                while let Node::Binary(op, before, last) = self.ast.node(first) {
                    chain.push((op, last, self.ast.span(first)));
                    first = before;
                }
                let mut x = self.expression(cx, first, read)?;
                for (op, term, span) in chain.into_iter().rev() {
                    let term = self.expression(cx, term, read)?;
                    self.flat.exprs.here = span;
                    let both = self.flat.exprs.binary(op.into(), x, term);
                    x = self.whole(cx, both, span)?;
                }
                Ok(x)
            }
            Node::If(c, t, f) => {
                let c = self.expression(cx, c, read)?;
                let t = self.expression(cx, t, read)?;
                let f = self.expression(cx, f, read)?;
                self.flat.exprs.here = span;
                Ok(self.flat.exprs.choose(c, t, f))
            }
            Node::Star | Node::StarOf(_) | Node::Range(..) | Node::Position(_) => {
                unreachable!("only a subscript is one of these, and `subscript` reads it")
            }
        }
    }

    /// A name standing for a value: a dimension's is where the equation is
    /// along it, and an element's its position there.
    ///
    /// By its name alone an element is one of the dimension that a subscript is
    /// for, however deep in what is worked out there, and has its number on that,
    /// if it has no other ([`Lower::elements_have_one_number`]).
    /// Anywhere else it has its dimension's name before it: "To use subscript
    /// index names in other parts of equations, they MUST be prefixed with the
    /// dimension name" (XMILE 1.0 section 3.7.1). A slip for a variable's name,
    /// or for another element's, would be a number otherwise.
    fn name(&mut self, cx: &Context, s: Sym, read: Read, span: Span) -> Lowered<ExprId> {
        if let Some(d) = self.flat.dims.named(s) {
            let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
            if let Some(j) = self.flat.dims.pair(&[d], &active, Pairing::Direct)[0] {
                return self.position(cx, d, cx.active[j], span);
            }
            if read != Read::Each {
                let len = self.flat.dims.len(d);
                let axis =
                    self.go_along(&Star::all(Axis { dim: d, len }), &mut Vec::new(), span)?;
                let at = Where::Axis(axis);
                return self.position(cx, d, Active { dim: d, at }, span);
            }
        }
        if cx.lagged && self.names.str(s) == "self" {
            return self.reference(cx, cx.me, None, read, Pairing::Direct, span);
        }
        // An element by its dimension's name is that before it is a variable of a
        // module of that name; by its own name alone it is a variable first.
        let qualified = self.flat.dims.qualified(self.names.str(s), &self.names);
        if qualified.is_none()
            && let Some(v) = self.find(cx.scope, s)
        {
            return self.reference(cx, v, None, read, Pairing::Direct, span);
        }
        let in_subscript = || cx.on.and_then(|on| self.flat.dims.has(on, s));
        if let Some(at) = qualified.or_else(in_subscript) {
            return Ok(self.flat.exprs.number(f64::from(at) + 1.0));
        }
        // What the clock's names mean in quotes, where the model has no
        // variables of those names.
        if let Some(f) = Function::from_sym(s).filter(|f| f.is_bare()) {
            return Ok(self.of_values(f, &[]));
        }
        if self.flat.dims.named(s).is_some() {
            return not_over(self.names.str(s), span);
        }
        // Vensim's name for how long it is between saved rows. Its simulation control
        // parameters "are model variables" (vensim.com/documentation/
        // ref_sim_control_params.html), so an equation may read one, and the others
        // have a name in XMILE. A variable of this name is that variable.
        if self.names.str(s) == "saveper" {
            return Ok(self.flat.exprs.push(Op::Clock(Clock::Save)));
        }
        if let Some(on) = cx.on.filter(|_| self.flat.dims.is_element(s)) {
            let message = format!(
                "'{}' is not an element of '{}'",
                self.names.str(s),
                self.declared(on)
            );
            return fault(FindingKind::Subscript, span, message);
        }
        let mut wrong = unknown_variable(&self.names, s, span);
        if let Err(wrong) = &mut wrong
            && let Some(how) = self.as_an_element(s)
        {
            wrong.message = format!("{}; {how}", wrong.message);
        }
        wrong
    }

    /// How an element's name is written where it is to be a value, for a name
    /// that is an element's.
    fn as_an_element(&self, s: Sym) -> Option<String> {
        let dims = &self.flat.dims;
        let of: Vec<DimId> = dims.ids().filter(|&d| dims.has(d, s).is_some()).collect();
        let written: Vec<String> = of.iter().map(|&d| self.written_out(d, s)).collect();
        match (&of[..], &written[..]) {
            ([], _) => None,
            ([d], [one]) => Some(format!(
                "the element of '{}' is written {one}",
                self.declared(*d)
            )),
            _ => Some(format!(
                "the elements of that name are written {}",
                listed(&written)
            )),
        }
    }

    /// A dimension's name as the project has it.
    fn declared(&self, d: DimId) -> &str {
        &self.project.dimensions[d.0 as usize].name
    }

    /// An element of `d` with that one's name before it, as the project has the
    /// two and as an equation can.
    fn written_out(&self, d: DimId, element: Sym) -> String {
        let spelled = |name: &str| name.split_whitespace().collect::<Vec<_>>().join("_");
        let declared = &self.project.dimensions[d.0 as usize];
        let at = self.flat.dims.has(d, element);
        let element = match (&declared.elements, at) {
            (DimensionElements::Named(names), Some(at)) => &names[at as usize],
            _ => self.names.str(element),
        };
        let (dim, element) = (spelled(&declared.name), spelled(element));
        let path = format!("{dim}.{element}");
        if is_word(&path) {
            path
        } else {
            format!("\"{dim}{PATH}{element}\"")
        }
    }

    /// What is worked out for a subscript, or for an end of a range, on `on`.
    pub fn in_subscript(
        &mut self,
        cx: &Context,
        on: DimId,
        n: NodeId,
        read: Read,
    ) -> Lowered<ExprId> {
        self.elements_have_one_number(cx, on, n)?;
        let inside = Context {
            on: Some(on),
            alone: false,
            ..cx.clone()
        };
        self.expression(&inside, n, read)
    }

    /// Refuses an element by its name alone in what is worked out for a subscript
    /// on `on`, where it has another number on the dimension that `on` is a part
    /// of, or on one that is named beside it: in `x[IF Row = r2 THEN 1 ELSE 2]`,
    /// with `x` over a part of `Row`, the `r2` that is asked for is `Row`'s, and
    /// the number that of the part.
    fn elements_have_one_number(&mut self, cx: &Context, on: DimId, n: NodeId) -> Lowered<()> {
        let mut names = Vec::new();
        self.names_beside(n, &mut names);
        let mut elements = names.clone();
        elements.retain(|&(s, _)| {
            self.flat.dims.has(on, s).is_some() && self.find(cx.scope, s).is_none()
        });
        if elements.is_empty() {
            return Ok(());
        }
        let dims = &self.flat.dims;
        let named = names.iter().filter_map(|&(s, _)| dims.named(s));
        let others: Vec<DimId> = std::iter::once(dims.whole(on))
            .chain(named.map(|d| dims.counted_on(d, Some(on))))
            .collect();
        for (s, span) in elements {
            let Some(at) = dims.has(on, s) else {
                continue;
            };
            let other = others.iter().find_map(|&d| {
                let there = dims.has(d, s)?;
                (there != at).then_some((d, there))
            });
            if let Some((other, there)) = other {
                let message = format!(
                    "'{}' is number {} in '{}' and number {} in '{}': write {} or {}",
                    self.names.str(s),
                    at + 1,
                    self.declared(on),
                    there + 1,
                    self.declared(other),
                    self.written_out(on, s),
                    self.written_out(other, s)
                );
                return fault(FindingKind::Subscript, span, message);
            }
        }
        Ok(())
    }

    /// The names in an expression that are not in a subscript of its own, each
    /// with its place.
    fn names_beside(&self, n: NodeId, out: &mut Vec<(Sym, Span)>) {
        match self.ast.node(n) {
            Node::Name(s) => out.push((s, self.ast.span(n))),
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) | Node::Transpose(a) => {
                self.names_beside(a, out);
            }
            Node::Binary(..) => {
                let terms = self.ast.terms(n).into_iter();
                terms.for_each(|n| self.names_beside(n, out));
            }
            Node::If(a, b, c) => [a, b, c].iter().for_each(|&n| self.names_beside(n, out)),
            Node::Call(_, args) => {
                let args = self.ast.list(args);
                args.iter().for_each(|&n| self.names_beside(n, out));
            }
            Node::Number(_)
            | Node::Index(..)
            | Node::Star
            | Node::StarOf(_)
            | Node::Range(..)
            | Node::Position(_)
            | Node::List(_) => {}
        }
    }

    /// The number that the name of the dimension `d` stands for, by where `a`, a
    /// dimension of the equation or of what it is in, is along itself.
    ///
    /// It is the element's position in `d` (XMILE 1.0 section 3.7.1), or for a part
    /// that is declared to be of another dimension its position there (Vensim's
    /// output in test/test-models/tests/conditional_subscripts,
    /// subscript_definition and subscript_logicals). In a subscript that one is
    /// counted along what is subscripted, where that has the element.
    fn position(&mut self, cx: &Context, d: DimId, a: Active, span: Span) -> Lowered<ExprId> {
        let dims = &mut self.flat.dims;
        let on_d = if a.dim == d {
            None
        } else {
            let Some(m) = dims.read(d, d, a.dim, &self.names) else {
                return fault(
                    FindingKind::Dimensions,
                    span,
                    "this dimension has no declared relation to the equation's own",
                );
            };
            Some(m)
        };
        let along = dims.counted_on(d, cx.on);
        let numbers = (along != d).then(|| dims.within(d, along)).flatten();
        let map = match (on_d, numbers) {
            (Some(on_d), Some(numbers)) => {
                let of = |&at: &u32| dims.map(numbers).get(at as usize).copied().unwrap_or(NONE);
                let both = dims.map(on_d).iter().map(of).collect();
                Some(dims.intern(both))
            }
            (one, other) => one.or(other),
        };
        let number = |at: u32| {
            if at == NONE {
                f64::NAN
            } else {
                f64::from(at) + 1.0
            }
        };
        Ok(match (a.at, map) {
            (Where::Axis(axis), None) => self.flat.exprs.push(Op::Position(axis)),
            (Where::Axis(axis), Some(m)) => self.flat.exprs.push(Op::PositionIn(axis, m)),
            (Where::Element(e), None) => self.flat.exprs.number(number(e)),
            (Where::Element(e), Some(m)) => {
                let at = number(self.flat.dims.map(m)[e as usize]);
                self.flat.exprs.number(at)
            }
        })
    }

    /// The model that a call by a name is an instance of, if the project has one
    /// for it. In the body of a function that has a builtin's name, that name is
    /// the builtin's.
    pub fn called(&self, cx: &Context, f: Sym) -> Option<usize> {
        let within = self.flat.scopes[cx.scope as usize].model;
        self.calls.get(&f).copied().filter(|m| *m != within)
    }

    fn call(
        &mut self,
        cx: &Context,
        f: Sym,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        if let Some(m) = self.called(cx, f) {
            return self.instance(cx, (f, m), args, read, span);
        }
        let Some(function) = Function::from_sym(f) else {
            return self.call_named(cx, f, args, read, span);
        };
        let (fewest, most) = function.arity();
        if args.len() < fewest || args.len() > most {
            return wrong_number(function.name(), (fewest, most), args.len(), span);
        }
        use Function as F;
        match function {
            F::Lookup => self.look_up(cx, None, args, read, span),
            F::LookupForward => self.look_up(cx, Some(Mode::Forward), args, read, span),
            F::LookupBackward => self.look_up(cx, Some(Mode::Backward), args, read, span),
            F::LookupExtrapolate => self.look_up(cx, Some(Mode::Extrapolate), args, read, span),
            F::LookupMean => self.table_mean(cx, args, read),
            F::Size
                if let Node::Name(s) = self.ast.node(args[0])
                    && let Some(d) = self.flat.dims.named(s) =>
            {
                Ok(self.flat.exprs.number(f64::from(self.flat.dims.len(d))))
            }
            F::VectorSelect => self.select(cx, args, read),
            _ if function.reduced(args.len()) > 0 => self.reduction(cx, function, args[0], span),
            F::VectorSortOrder
            | F::Rank
            | F::VectorElmMap
            | F::AllocateAvailable
            | F::AllocateByPriority => self.array_function(cx, function, args, read, span),
            F::Previous => self.previous(cx, args, read),
            F::Init => self.init(cx, args[0], read),
            F::Delay => self.fixed_delay(cx, args, read),
            F::IsModuleInput => {
                let Node::Name(s) = self.ast.node(args[0]) else {
                    return fault(
                        FindingKind::Arguments,
                        span,
                        "ismoduleinput takes a variable's name",
                    );
                };
                let scope = &self.flat.scopes[cx.scope as usize];
                let bound = self.models[scope.model]
                    .index
                    .get(&s)
                    .is_some_and(|i| scope.bound.contains(i));
                Ok(self.flat.exprs.number(if bound { 1.0 } else { 0.0 }))
            }
            _ => {
                let xs = args
                    .iter()
                    .map(|&a| self.expression(cx, a, read))
                    .collect::<Lowered<Vec<ExprId>>>()?;
                self.flat.exprs.here = span;
                Ok(self.of_values(function, &xs))
            }
        }
    }

    /// A call of what is no builtin's name: a module function, or a table by
    /// the name of its variable.
    fn call_named(
        &mut self,
        cx: &Context,
        f: Sym,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let name = self.names.str(f).to_string();
        if let Some(x) = self.library_call(cx, &name, args, read, span)? {
            return Ok(x);
        }
        let table = self.find(cx.scope, f);
        let table = table.filter(|v| self.flat.var(*v).tables.1 > 0);
        let Some(v) = table else {
            // In a function's own equations its name is not among what can be called.
            let model = self.flat.scopes[cx.scope as usize].model;
            if self.calls.get(&f) == Some(&model) {
                let message = "this function calls itself".to_string();
                return fault(FindingKind::Circle, span, message);
            }
            let message = if self.find(cx.scope, f).is_some() {
                format!("'{name}' is a variable, not a function")
            } else {
                format!("there is no function named '{name}'")
            };
            return fault(FindingKind::UnknownFunction, span, message);
        };
        let &[at] = args else {
            let given = args.len();
            let message = format!(
                "'{name}' is a lookup table and takes 1 argument, but {given} {}",
                are_given(given)
            );
            return fault(FindingKind::Arguments, span, message);
        };
        let x = self.expression(cx, at, read)?;
        let table = self.table_access(cx, v, None, read, span)?;
        Ok(self.flat.exprs.push(Op::Lookup(None, v, table, x)))
    }

    /// A lookup function's call, whose first argument is the name of a table.
    fn look_up(
        &mut self,
        cx: &Context,
        mode: Option<Mode>,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let at = self.ast.span(args[0]);
        let (name, subscripts) = match self.ast.node(args[0]) {
            Node::Name(s) => (s, None),
            Node::Index(s, subscripts) => (s, Some(self.ast.list(subscripts).to_vec())),
            _ => {
                return fault(
                    FindingKind::Arguments,
                    at,
                    "a lookup's first argument is the name of a table",
                );
            }
        };
        let v = self.resolve(cx.scope, name, at)?;
        if self.flat.var(v).tables.1 == 0 {
            return fault(
                FindingKind::Table,
                at,
                format!("'{}' has no lookup table", self.names.str(name)),
            );
        }
        let table = self.table_access(cx, v, subscripts.as_deref(), read, at)?;
        if self.flat.exprs.is_computed(table) {
            return self.pick_table(cx, mode, (v, table), args[1], read, span);
        }
        let x = self.expression(cx, args[1], read)?;
        self.flat.exprs.here = span;
        Ok(self.flat.exprs.push(Op::Lookup(mode, v, table, x)))
    }

    /// `LOOKUPMEAN(table, to)`: a number that is known before the run.
    fn table_mean(&mut self, cx: &Context, args: &[NodeId], read: Read) -> Lowered<ExprId> {
        let at = self.ast.span(args[0]);
        let Node::Name(name) = self.ast.node(args[0]) else {
            return fault(
                FindingKind::Arguments,
                at,
                "LOOKUPMEAN's first argument is the name of a variable with one table",
            );
        };
        let v = self.resolve(cx.scope, name, at)?;
        let (first, many) = self.flat.var(v).tables;
        if many != 1 {
            let message = format!("'{}' has no table of its own", self.names.str(name));
            return fault(FindingKind::Table, at, message);
        }
        self.table_access(cx, v, None, read, at)?;
        let mut to = f64::INFINITY;
        if let Some(&n) = args.get(1) {
            let x = self.expression(cx, n, read)?;
            let Op::Const(number) = self.flat.exprs.op(x) else {
                return fault(
                    FindingKind::Unsupported,
                    self.ast.span(n),
                    "how far LOOKUPMEAN goes has to be a number",
                );
            };
            to = number;
        }
        let mean = self.flat.tables[first as usize].mean(to);
        Ok(self.flat.exprs.number(mean))
    }

    /// A call of a smooth, a delay or another function that is a model of this
    /// compiler's own; `None` for another name.
    fn library_call(
        &mut self,
        cx: &Context,
        name: &str,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<Option<ExprId>> {
        let mut given = args.to_vec();
        let mut target = name.to_string();
        if matches!(name, "smthn" | "delayn") {
            // The third argument is how many stocks there are one after
            // another.
            if !(3..=4).contains(&args.len()) {
                return wrong_number(name, (3, 4), args.len(), span);
            }
            let order = self.expression(cx, given.remove(2), read)?;
            let most = f64::from(library::MOST_ORDER);
            let Op::Const(n) = self.flat.exprs.op(order) else {
                return fault(
                    FindingKind::Unsupported,
                    span,
                    format!("{}'s order has to be a number", name.to_uppercase()),
                );
            };
            if n.fract() != 0.0 || !(1.0..=most).contains(&n) {
                return fault(
                    FindingKind::Arguments,
                    span,
                    format!(
                        "{}'s order has to be a whole number from 1 to {most}",
                        name.to_uppercase()
                    ),
                );
            }
            target = match name {
                "delayn" => format!("delayn{n}"),
                _ => format!("smth{n}"),
            };
        }
        // A person may have a model with a function's name that is not one.
        let own = self.names.sym(&format!("{HIDDEN}{target}"));
        let model = match self.by_name.get(&own) {
            Some(&m) => m,
            None => {
                let Some(mut m) = library::function(&target) else {
                    return Ok(None);
                };
                m.name = format!("{HIDDEN}{target}");
                self.read_model(&m)
            }
        };
        self.instance(cx, (own, model), &given, read, span)
            .map(Some)
    }

    /// A function of its arguments' values, element by element.
    fn of_values(&mut self, function: Function, args: &[ExprId]) -> ExprId {
        let exprs = &mut self.flat.exprs;
        let arg = |i: usize| args[i];
        use Function as F;
        let unary = match function {
            F::Abs => Unary::Abs,
            F::Arccos => Unary::Arccos,
            F::Arcsin => Unary::Arcsin,
            F::Arctan => Unary::Arctan,
            F::Cos => Unary::Cos,
            F::Cosh => Unary::Cosh,
            F::Exp => Unary::Exp,
            F::Int => Unary::Int,
            F::Ln => Unary::Ln,
            F::Log10 => Unary::Log10,
            F::Log if args.len() == 1 => Unary::Log10,
            F::Round => Unary::Round,
            F::Sign => Unary::Sign,
            F::Sin => Unary::Sin,
            F::Sinh => Unary::Sinh,
            F::Sqrt => Unary::Sqrt,
            F::Tan => Unary::Tan,
            F::Tanh => Unary::Tanh,
            F::Trunc => Unary::Trunc,
            // What Vensim's games ask a person for is the variable's own value
            // outside a game.
            F::Game => return arg(0),
            F::Log => {
                let (a, b) = (
                    exprs.unary(Unary::Ln, arg(0)),
                    exprs.unary(Unary::Ln, arg(1)),
                );
                return exprs.binary(Binary::Div, a, b);
            }
            F::Mean => {
                let sum = args[1..]
                    .iter()
                    .fold(arg(0), |sum, &x| exprs.binary(Binary::Add, sum, x));
                let n = exprs.number(args.len() as f64);
                return exprs.binary(Binary::Div, sum, n);
            }
            F::Power => return exprs.binary(Binary::Pow, arg(0), arg(1)),
            F::Max => return exprs.binary(Binary::Max, arg(0), arg(1)),
            F::Min => return exprs.binary(Binary::Min, arg(0), arg(1)),
            F::Quantum => return exprs.binary(Binary::Quantum, arg(0), arg(1)),
            F::Modulo => return exprs.binary(Binary::Mod, arg(0), arg(1)),
            F::Rem => return exprs.binary(Binary::Rem, arg(0), arg(1)),
            F::SafeDiv | F::Pulse => {
                let third = args.get(2).copied().unwrap_or_else(|| exprs.number(0.0));
                let op = if function == F::Pulse {
                    Ternary::Pulse
                } else {
                    Ternary::SafeDiv
                };
                return exprs.push(Op::Ternary(op, arg(0), arg(1), third));
            }
            F::Sshape => return exprs.push(Op::Ternary(Ternary::Sshape, arg(0), arg(1), arg(2))),
            F::Ramp => {
                let end = args
                    .get(2)
                    .copied()
                    .unwrap_or_else(|| exprs.push(Op::Clock(Clock::Stop)));
                return exprs.push(Op::Ternary(Ternary::Ramp, arg(0), arg(1), end));
            }
            F::Step => {
                // On from the step the time is nearest.
                let (time, dt, two) = (
                    exprs.push(Op::Clock(Clock::Time)),
                    exprs.push(Op::Clock(Clock::Dt)),
                    exprs.number(2.0),
                );
                let half = exprs.binary(Binary::Div, dt, two);
                let near = exprs.binary(Binary::Add, time, half);
                return exprs.push(Op::Ternary(Ternary::Step, arg(0), arg(1), near));
            }
            F::Pi => return exprs.number(std::f64::consts::PI),
            F::Inf => return exprs.number(f64::INFINITY),
            F::Time => return exprs.push(Op::Clock(Clock::Time)),
            F::TimeStep | F::Dt => return exprs.push(Op::Clock(Clock::Dt)),
            F::InitialTime | F::StartTime => return exprs.push(Op::Clock(Clock::Start)),
            F::FinalTime | F::StopTime => return exprs.push(Op::Clock(Clock::Stop)),
            _ => unreachable!("{} is not of values", function.name()),
        };
        exprs.unary(unary, arg(0))
    }
}

/// So many of a thing: `1 argument`, `2 arguments`.
pub fn several(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// Says that a function is called with more or fewer arguments than it takes.
pub fn wrong_number<T>(
    name: &str,
    (fewest, most): (usize, usize),
    given: usize,
    span: Span,
) -> Lowered<T> {
    let takes = match (fewest, most) {
        (a, b) if a == b => several(a, "argument"),
        (a, 255) => format!("{a} or more arguments"),
        (a, b) if a + 1 == b => format!("{a} or {b} arguments"),
        (a, b) => format!("{a} to {b} arguments"),
    };
    let (name, are_given) = (name.to_uppercase(), are_given(given));
    let message = format!("{name} takes {takes}, but {given} {are_given}");
    fault(FindingKind::Arguments, span, message)
}

/// That so many are given.
pub fn are_given(n: usize) -> &'static str {
    if n == 1 { "is given" } else { "are given" }
}
