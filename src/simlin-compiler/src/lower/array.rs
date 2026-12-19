// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What needs more than an operation: reductions, functions that give arrays,
//! and the functions of what was, each of which has a variable made for it.

use super::equation::{Context, Where};
use super::reference::{Read, Star};
use super::{Class, Equation, Lower, Lowered, Target, Var, fault, set_of};
use crate::dims::{DimId, Pairing};
use crate::finding::FindingKind;
use crate::function::Function;
use crate::ir::{
    AXES, ArrayFunction, Axis, AxisId, AxisSet, ExprId, Index, Op, Reducer, Renumber, VarId, bits,
};
use crate::names::Sym;
use crate::parse::{Node, NodeId, Span};

/// The equations of a variable that is made on the way.
#[derive(Clone, Copy, Default)]
struct Made {
    now: Option<ExprId>,
    initial: Option<ExprId>,
    /// Axes that it is over whether or not the expressions depend on them,
    /// after those they do.
    last: AxisSet,
    /// The one of `last` that comes after the others, where it matters.
    end: Option<AxisId>,
    /// Axes of the expressions that are not the variable's.
    not: AxisSet,
}

impl Lower<'_> {
    pub fn reduction(&mut self, cx: &Context, function: Function, arg: NodeId) -> Lowered<ExprId> {
        let (x, along) = self.under(|l| l.expression(cx, arg, Read::Rows))?;
        self.give_back(along);
        let reducer = match function {
            Function::Sum => Reducer::Sum,
            Function::Prod => Reducer::Product,
            Function::Mean => Reducer::Mean,
            Function::Max => Reducer::Max,
            Function::Min => Reducer::Min,
            Function::Stddev => Reducer::Stddev,
            _ => {
                let size = bits(along)
                    .map(|a| f64::from(self.axes[a as usize].len))
                    .product();
                return Ok(self.flat.exprs.number(size));
            }
        };
        Ok(self.flat.exprs.push(Op::Reduce(reducer, along, x)))
    }

    /// `VECTOR SELECT`, whose first two arguments are arrays and the rest
    /// values.
    pub fn select(&mut self, cx: &Context, args: &[NodeId], read: Read) -> Lowered<ExprId> {
        let mut xs = Vec::with_capacity(args.len());
        let (_, along) = self.under(|l| {
            for &a in &args[..2] {
                xs.push(l.expression(cx, a, Read::Rows)?);
            }
            Ok(xs[0])
        })?;
        for &a in &args[2..] {
            xs.push(self.expression(cx, a, read)?);
        }
        self.give_back(along);
        let xs = self.flat.exprs.list(&xs);
        Ok(self.flat.exprs.push(Op::Select(along, xs)))
    }

    /// An array function: a variable of its own over the dimensions of its
    /// result.
    pub fn array_function(
        &mut self,
        cx: &Context,
        function: Function,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let (function, arrays) = match function {
            Function::VectorSortOrder => (ArrayFunction::SortOrder, 1),
            Function::Rank => (ArrayFunction::Rank, 1),
            Function::VectorElmMap => (ArrayFunction::ElmMap, 2),
            Function::AllocateAvailable => (ArrayFunction::AllocateAvailable, 2),
            _ => (ArrayFunction::AllocateByPriority, 2),
        };
        let is_map = function == ArrayFunction::ElmMap;
        let allocates = matches!(
            function,
            ArrayFunction::AllocateAvailable | ArrayFunction::AllocateByPriority
        );
        let one_row = allocates || function == ArrayFunction::SortOrder;
        let shape = self.shape(cx, args[0], false);
        // A map works element by element, each offset counted from the element
        // its source is written at. A source with no subscripts, or one that is
        // computed, is an array of its own: Vensim takes neither, and what the
        // second means here is by test/vector_computed_operand.
        let written = matches!(self.ast.node(args[0]), Node::Index(..));
        let mut xs = vec![0; args.len()];
        let mut result = 0;
        let mut moved = Vec::new();
        let (_, gone_through) = self.under(|l| {
            // The result has the shape of the first array, or for a map what
            // its offsets go through.
            let first = if is_map { 1 } else { 0 };
            for i in [first]
                .into_iter()
                .chain((0..arrays).filter(|&i| i != first))
            {
                xs[i] = if is_map && (i == 1 || written) {
                    l.expression(cx, args[i], Read::Elements)?
                } else {
                    let inside;
                    (inside, moved) = l.through(cx, &shape, one_row, span)?;
                    l.expression(&inside, args[i], Read::Elements)?
                };
                if i == first {
                    result = l.rows.iter().fold(0, |set, &a| set | 1 << a);
                    result &= l.flat.exprs.axes(xs[i]);
                }
            }
            Ok(xs[0])
        })?;
        if allocates && result == 0 {
            return fault(
                FindingKind::Dimensions,
                span,
                "an allocation is among the last of the requests' dimensions, and this is one request",
            );
        }
        let more = self.flat.exprs.axes(xs[1.min(arrays - 1)]) & gone_through & !result;
        if function == ArrayFunction::AllocateByPriority && more != 0 {
            return fault(
                FindingKind::Dimensions,
                span,
                "the priorities are over more than the requests",
            );
        }
        for (i, &a) in args.iter().enumerate().skip(arrays) {
            xs[i] = self.expression(cx, a, read)?;
        }
        if is_map {
            let is_computed = !written && !matches!(self.ast.node(args[0]), Node::Name(_));
            if is_computed && self.flat.exprs.axes(xs[0]) & gone_through == 0 {
                return fault(
                    FindingKind::Arguments,
                    span,
                    "VECTOR ELM MAP counts from an element of an array, and this is one number",
                );
            }
            xs[0] = self.map_source(cx, xs[0], gone_through, span)?;
        }
        let mut profile = 0;
        if function == ArrayFunction::AllocateAvailable {
            profile = self.profile(&mut xs[1], span)?;
            let across = self.flat.exprs.axes(xs[1]) & (gone_through | profile) & !result;
            let columns: u32 = bits(across).map(|a| self.axes[a as usize].len).product();
            if columns != 4 {
                let message = format!(
                    "a requester's profile is 4 numbers -- its kind, priority, width and one more -- and these are {columns}"
                );
                return fault(FindingKind::Arguments, span, message);
            }
        }
        let list = self.flat.exprs.list(&xs);
        let x = self.flat.exprs.push(Op::Array(function, result, list));
        let along = |a: &AxisId| shape.last() == Some(&self.axes[usize::from(*a)].dim);
        let made = Made {
            now: Some(x),
            last: result,
            end: bits(result).filter(along).last(),
            not: gone_through & !result | profile,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "array", made)?;
        self.give_back(gone_through | profile);
        // Its result is read as a variable over those dimensions would be, had
        // it been named.
        let mut indexes: Vec<Index> = bits(used & !result).map(Index::Axis).collect();
        let dims = self.flat.var(v).dims.clone();
        let stars: Vec<(usize, Star)> = (indexes.len()..dims.len())
            .map(|i| (i, Star::all(dims[i])))
            .collect();
        indexes.resize(dims.len(), Index::At(0));
        let rest: Vec<usize> = (0..cx.active.len())
            .filter(|j| !moved.contains(j))
            .collect();
        self.go_through(cx, v, &dims, &stars, read, &rest, &mut indexes, span)?;
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(v, access)))
    }

    /// What a map by offsets counts from: a read of a variable, which is of one
    /// element for each offset.
    ///
    /// The source is an element, and an offset from it goes over all of the
    /// variable (Vensim's page on it, as archived in 2021:
    /// vensim.com/documentation/fn_vector_elm_map.html, and `f` and `y` in
    /// test/sdeverywhere/models/vector/vector.mdl). A source with no element
    /// named, as `x[*]`, counts from its first. Where the equation's dimensions
    /// are all that is named, as in `x[D]` or `x[Part]`, the page implies it
    /// and no run checked in shows it: unverified.
    fn map_source(
        &mut self,
        cx: &Context,
        x: ExprId,
        gone_through: AxisSet,
        span: Span,
    ) -> Lowered<ExprId> {
        // A source that is computed is an array first. One that is written as an
        // element there is none of is a number that is not one.
        let x = match self.flat.exprs.op(x) {
            Op::Load(..) => x,
            _ => self.make_and_read(
                cx,
                Class::Value,
                "source",
                Made {
                    now: Some(x),
                    ..Made::default()
                },
            )?,
        };
        let Op::Load(v, access) = self.flat.exprs.op(x) else {
            return Ok(x);
        };
        if self.flat.exprs.is_computed(access) {
            return fault(
                FindingKind::Unsupported,
                span,
                "which element VECTOR ELM MAP counts from cannot change as the model runs",
            );
        }
        let indexes = self.flat.exprs.indexes(access);
        if indexes.iter().any(|i| matches!(i, Index::At(_))) {
            return Ok(x);
        }
        let first = |i: &Index| match *i {
            Index::Axis(a) if gone_through >> a & 1 == 1 => Index::At(0),
            Index::Map(a, m) if gone_through >> a & 1 == 1 => Index::At(self.flat.dims.map(m)[0]),
            i => i,
        };
        let indexes: Vec<Index> = indexes.iter().map(first).collect();
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(v, access)))
    }

    /// Has a profile read in all of its columns, of which it names the first,
    /// and gives the axis they are along.
    fn profile(&mut self, x: &mut ExprId, span: Span) -> Lowered<AxisSet> {
        let Op::Load(v, access) = self.flat.exprs.op(*x) else {
            return Ok(0);
        };
        let mut indexes = self.flat.exprs.indexes(access).to_vec();
        let columns = self.flat.var(v).dims.last().copied();
        let (Some(last @ Index::At(_)), Some(columns)) = (indexes.last_mut(), columns) else {
            return Ok(0);
        };
        let a = self.axis(columns, span)?;
        *last = Index::Axis(a);
        let access = self.flat.exprs.access(&indexes);
        *x = self.flat.exprs.push(Op::Load(v, access));
        Ok(1 << a)
    }

    /// Where the arguments of an array function stand, and which of the
    /// equation's dimensions the function goes along: such a one is at an axis
    /// of the function's own there. So whatever an argument has by that dimension's name, however
    /// deep it is, moves with it, and the argument means what a variable that
    /// holds it would. That Vensim means the same is unverified: no run checked
    /// in has more than variables for these arguments.
    ///
    /// With `one_row` that is only the one that goes with the last dimension of
    /// the first argument's `shape`, and the rest are groups: a sort is of each row by itself, and so is an allocation
    /// (Vensim's output in test/test-models/tests/allocate_by_priority and
    /// allocate_available). A rank is among all there is, and has that one
    /// last.
    fn through(
        &mut self,
        cx: &Context,
        shape: &[DimId],
        one_row: bool,
        span: Span,
    ) -> Lowered<(Context, Vec<usize>)> {
        let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
        // A dimension that is written twice is the equation's second of it, if
        // it has two.
        let pair = |some: &[DimId]| {
            let pairs = self.flat.dims.pair(some, &active, Pairing::Direct);
            pairs.last().copied().flatten()
        };
        let last = pair(shape).or_else(|| pair(&shape[shape.len().saturating_sub(1)..]));
        let rest = (0..active.len()).filter(|&j| !one_row && Some(j) != last);
        let mut inside = cx.clone();
        let mut used = Vec::new();
        let moved: Vec<usize> = rest.chain(last).collect();
        for &j in &moved {
            let (dim, len) = (active[j], self.flat.dims.len(active[j]));
            let axis = self.row(&Star::all(Axis { dim, len }), &mut used, span)?;
            inside.active[j].at = Where::Axis(axis);
        }
        Ok((inside, moved))
    }

    /// The dimensions that an argument goes through as it is written: those of
    /// the array in it that has all the others', and where there is none those
    /// of each in turn. Inside a function what that goes through is its own, and
    /// only what the equation is over counts.
    fn shape(&mut self, cx: &Context, n: NodeId, called: bool) -> Vec<DimId> {
        let of_all = |l: &mut Self, ns: &[NodeId], called| {
            let shapes = ns.iter().map(|&n| l.shape(cx, n, called));
            let both = |a: Vec<DimId>, b: Vec<DimId>| {
                if b.len() > a.len() && a.iter().all(|d| b.contains(d)) {
                    return b;
                }
                let more: Vec<DimId> = b.into_iter().filter(|d| !a.contains(d)).collect();
                [a, more].concat()
            };
            shapes.reduce(both).unwrap_or_default()
        };
        match self.ast.node(n) {
            Node::Name(s) => {
                if let Some(d) = self.flat.dims.named(s) {
                    return vec![d];
                }
                let own = self.own_dimensions(cx, s);
                let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
                let pairs = self.flat.dims.pair(&own, &active, Pairing::Direct);
                let dims = own.into_iter().zip(pairs);
                dims.filter(|(_, pair)| !called || pair.is_some())
                    .map(|(d, _)| d)
                    .collect()
            }
            Node::Index(s, subscripts) => {
                let own = self.own_dimensions(cx, s);
                let subscripts = self.ast.list(subscripts).to_vec();
                let one = |(n, d): (NodeId, DimId)| match self.ast.node(n) {
                    Node::Star | Node::Range(..) if !called => vec![d],
                    Node::StarOf(part) if !called => {
                        self.flat.dims.named(part).into_iter().collect()
                    }
                    Node::Star | Node::Range(..) | Node::StarOf(_) => Vec::new(),
                    Node::Position(n) => {
                        let nth = (n as usize).checked_sub(1).and_then(|n| cx.active.get(n));
                        nth.map(|a| a.dim).into_iter().collect()
                    }
                    _ => self.shape(cx, n, called),
                };
                subscripts.into_iter().zip(own).flat_map(one).collect()
            }
            Node::Call(_, args) => {
                let args = self.ast.list(args).to_vec();
                of_all(self, &args, true)
            }
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) => self.shape(cx, a, called),
            Node::Transpose(a) => {
                let mut turned = self.shape(cx, a, called);
                turned.reverse();
                turned
            }
            Node::Binary(_, a, b) => of_all(self, &[a, b], called),
            Node::If(a, b, c) => of_all(self, &[a, b, c], called),
            Node::Star | Node::StarOf(_) | Node::Range(..) | Node::Position(_) => {
                unreachable!("only a subscript is one of these")
            }
            Node::Number(_) => Vec::new(),
        }
    }

    /// The dimensions a variable is declared over, none if there is no such
    /// variable.
    fn own_dimensions(&mut self, cx: &Context, name: Sym) -> Vec<DimId> {
        let Some(v) = self.find(cx.scope, name) else {
            return Vec::new();
        };
        let var = self.flat.var(v);
        let outer = self.flat.scopes[var.scope as usize].outer.len();
        var.dims[outer..].iter().map(|d| d.dim).collect()
    }

    /// `PREVIOUS`: its argument as the last step ended, and before the first
    /// the second argument, or 0.
    pub fn previous(&mut self, cx: &Context, args: &[NodeId], read: Read) -> Lowered<ExprId> {
        let lagged = Context {
            lagged: true,
            ..cx.clone()
        };
        let now = self.expression(&lagged, args[0], read)?;
        let initial = match args.get(1) {
            Some(&a) => self.expression(cx, a, read)?,
            None => self.flat.exprs.number(0.0),
        };
        let made = Made {
            now: Some(now),
            initial: Some(initial),
            ..Made::default()
        };
        self.make_and_read(cx, Class::Previous, "previous", made)
    }

    /// `INIT`: its argument as the run starts.
    pub fn init(&mut self, cx: &Context, arg: NodeId, read: Read) -> Lowered<ExprId> {
        let x = self.expression(cx, arg, read)?;
        if let Op::Const(_) = self.flat.exprs.op(x) {
            return Ok(x);
        }
        self.make_and_read(
            cx,
            Class::Initial,
            "init",
            Made {
                initial: Some(x),
                ..Made::default()
            },
        )
    }

    /// `DELAY`: its argument as it was a time ago, that time being what it is
    /// as the run starts, and until then the third argument, or the first as it
    /// is then.
    pub fn fixed_delay(&mut self, cx: &Context, args: &[NodeId], read: Read) -> Lowered<ExprId> {
        let now = self.expression(cx, args[0], read)?;
        let time = self.expression(cx, args[1], read)?;
        let first = match args.get(2) {
            Some(&a) => self.expression(cx, a, read)?,
            None => now,
        };
        // Both variables are over the same axes, so that an element's place in
        // one is its place in the other.
        let last = [now, time, first]
            .iter()
            .fold(0, |set, &x| set | self.flat.exprs.axes(x));
        let (length, _) = self.make(
            cx,
            Class::Initial,
            "delay_time",
            Made {
                initial: Some(time),
                last,
                ..Made::default()
            },
        )?;
        let made = Made {
            now: Some(now),
            initial: Some(first),
            last,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Delayed, "delayed", made)?;
        self.flat.vars[v.0 as usize].tables.0 = length.0;
        Ok(self.read_back(v, used))
    }

    /// Reads a variable that was made over some axes along those same axes.
    fn read_back(&mut self, v: VarId, over: AxisSet) -> ExprId {
        let indexes: Vec<Index> = bits(over).map(Index::Axis).collect();
        let access = self.flat.exprs.access(&indexes);
        self.flat.exprs.push(Op::Load(v, access))
    }

    /// Gives an expression a variable of its own, over the axes it depends on,
    /// and reads that.
    fn make_and_read(
        &mut self,
        cx: &Context,
        class: Class,
        what: &str,
        made: Made,
    ) -> Lowered<ExprId> {
        let (v, used) = self.make(cx, class, what, made)?;
        Ok(self.read_back(v, used))
    }

    /// Makes a variable that nobody wrote, and says which axes it is over.
    fn make(
        &mut self,
        cx: &Context,
        class: Class,
        what: &str,
        made: Made,
    ) -> Lowered<(VarId, AxisSet)> {
        let depends = [made.now, made.initial]
            .iter()
            .flatten()
            .fold(0, |set, &x| set | self.flat.exprs.axes(x));
        let used = depends & !made.not | made.last;
        // Its own axes come first. Reductions inside the expressions have axes
        // of their own.
        let mut renumber = Renumber([0; AXES]);
        let mut axes = Vec::with_capacity(self.axes.len());
        let end = made.end.map_or(0, |a| 1 << a);
        for a in bits(used & !made.last)
            .chain(bits(made.last & !end))
            .chain(made.end)
            .chain(bits(set_of(self.axes.len()) & !used))
        {
            renumber.0[a as usize] = axes.len() as AxisId;
            axes.push(self.axes[a as usize]);
        }
        let outer = used.count_ones();
        let dims = axes[..outer as usize].to_vec();
        self.room_for(&dims, 1)?;
        let name = self.hidden_name(cx.me, what);
        let name = self.names.sym(&name);
        let v = VarId(self.flat.vars.len() as u32);
        let len = dims.iter().map(|d| d.len).product();
        let owner = self.flat.var(cx.me).owner;
        let none = (0, 0);
        // It is in the scope of the model that runs, where it is in no
        // expansion: all of its dimensions are its own.
        self.flat.vars.push(Var {
            scope: 0,
            name,
            class,
            dims,
            len,
            equations: none,
            initial: none,
            tables: none,
            written: false,
            made: true,
            owner,
            declared: Vec::new(),
        });
        let mut keep = |l: &mut Self, x: Option<ExprId>| {
            x.map_or((0, 0), |x| {
                let x = l.flat.exprs.copy(x, &mut renumber);
                l.keep(vec![Equation {
                    var: v,
                    target: Target::All,
                    axes: axes.clone(),
                    outer,
                    x,
                    written: false,
                }])
            })
        };
        let (equations, initial) = (keep(self, made.now), keep(self, made.initial));
        let var = &mut self.flat.vars[v.0 as usize];
        (var.equations, var.initial) = (equations, initial);
        Ok((v, used))
    }
}
