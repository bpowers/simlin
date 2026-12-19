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
    AXES, Access, ArrayFunction, Axis, AxisId, AxisSet, Binary, ExprId, Index, Op, Reducer,
    Renumber, Unary, VarId, bits,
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

/// How an array function goes along the dimensions of the equation.
#[derive(Default)]
struct Through {
    /// Those it goes along.
    moved: Vec<usize>,
    /// The axis of the last of them, where the last dimension of what it is of
    /// is one of the equation's.
    last: Option<AxisId>,
}

fn set_of_axes(axes: &[AxisId]) -> AxisSet {
    axes.iter().fold(0, |set, &a| set | 1 << a)
}

impl Lower<'_> {
    pub fn reduction(&mut self, cx: &Context, function: Function, arg: NodeId) -> Lowered<ExprId> {
        let inside = Context {
            alone: matches!(self.ast.node(arg), Node::Index(..)),
            ..cx.clone()
        };
        let around = std::mem::take(&mut self.ranges);
        let reduced = self.under(|l| {
            let x = l.expression(&inside, arg, Read::Rows)?;
            if function != Function::Stddev || l.ranges.is_empty() {
                return Ok(x);
            }
            let mean = l.reduction(cx, Function::Mean, arg)?;
            let away = l.flat.exprs.binary(Binary::Sub, x, mean);
            Ok(l.flat.exprs.binary(Binary::Mul, away, away))
        });
        let ranges = std::mem::replace(&mut self.ranges, around);
        let (x, along) = reduced?;
        self.give_back(along);
        if !ranges.is_empty() {
            return Ok(self.within(function, x, along, &ranges));
        }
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

    /// A reduction along ranges whose ends the model works out: of all of each
    /// dimension, where a place outside its range gives what changes nothing.
    /// For a deviation `x` is the square of each one's distance from the mean.
    ///
    /// An end is cut to a whole number, and one that is no number is before the
    /// first. Of no place at all a sum is 0 and a product 1, as of any array, and
    /// there is no mean and no largest. XMILE says none of this (1.0, section
    /// 3.7.1.2).
    fn within(
        &mut self,
        function: Function,
        x: ExprId,
        along: AxisSet,
        ranges: &[(AxisId, [ExprId; 2])],
    ) -> ExprId {
        let ranged = ranges.iter().fold(0, |set, r| set | 1 << r.0);
        let whole = bits(along & !ranged).map(|a| f64::from(self.axes[a as usize].len));
        let whole = whole.product();
        let e = &mut self.flat.exprs;
        let [zero, one, none, whole] = [0.0, 1.0, f64::NAN, whole].map(|n| e.number(n));
        let mut taken = one;
        for &(a, [from, to]) in ranges {
            let at = e.push(Op::Position(a));
            let (from, to) = (e.unary(Unary::Int, from), e.unary(Unary::Int, to));
            let before = e.binary(Binary::Lt, at, from);
            let after = e.unary(Unary::Not, before);
            let until = e.binary(Binary::Le, at, to);
            let both = e.binary(Binary::And, after, until);
            taken = e.binary(Binary::And, taken, both);
        }
        let counted = e.choose(taken, one, zero);
        let count = e.push(Op::Reduce(Reducer::Sum, ranged, counted));
        let count = e.binary(Binary::Mul, count, whole);
        if function == Function::Size {
            return count;
        }
        let (reducer, nothing) = match function {
            Function::Prod => (Reducer::Product, 1.0),
            Function::Max => (Reducer::Max, f64::NEG_INFINITY),
            Function::Min => (Reducer::Min, f64::INFINITY),
            _ => (Reducer::Sum, 0.0),
        };
        let nothing = e.number(nothing);
        let x = e.choose(taken, x, nothing);
        let of = e.push(Op::Reduce(reducer, along, x));
        match function {
            Function::Sum | Function::Prod => of,
            Function::Max | Function::Min => e.choose(count, of, none),
            Function::Mean => e.binary(Binary::Div, of, count),
            _ => {
                let mean = e.binary(Binary::Div, of, count);
                e.unary(Unary::Sqrt, mean)
            }
        }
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

    /// A function that sorts, ranks or shares a row: a variable of its own over
    /// the dimensions that its first argument goes through.
    ///
    /// The row is along the last of them, and there is one for each element of
    /// the others (Vensim's output in test/test-models/tests/vector_order,
    /// allocate_available and allocate_by_priority). One number is a row of one.
    pub fn array_function(
        &mut self,
        cx: &Context,
        function: Function,
        args: &[NodeId],
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let (function, arrays) = match function {
            Function::VectorElmMap => return self.map(cx, args, read, span),
            Function::VectorSortOrder => (ArrayFunction::SortOrder, 1),
            Function::Rank => (ArrayFunction::Rank, 1),
            Function::AllocateAvailable => (ArrayFunction::AllocateAvailable, 2),
            _ => (ArrayFunction::AllocateByPriority, 2),
        };
        let (shape, starred): (Vec<DimId>, Vec<bool>) =
            self.shape(cx, args[0], false).into_iter().unzip();
        // In a reduction a star is the reduction's, be the equation over the
        // same dimension or not.
        let of_equation = read == Read::Each || starred.last() == Some(&false);
        let goes = if of_equation { &shape[..] } else { &[] };
        let mut xs = vec![0; args.len()];
        let mut through = Through::default();
        let mut own = 0;
        let (_, gone_through) = self.under(|l| {
            let inside;
            (inside, through) = l.through(cx, goes, false, span)?;
            xs[0] = l.expression(&inside, args[0], Read::Elements)?;
            let rows = set_of_axes(&l.rows);
            own = rows & l.flat.exprs.axes(xs[0]) | through.last.map_or(0, |a| 1 << a);
            if arrays == 2 {
                // Whose priority is whose goes by the requesters' names.
                l.partners = own;
                xs[1] = l.expression(&inside, args[1], Read::Elements)?;
            }
            Ok(xs[0])
        })?;
        let is_last = |a: &AxisId| shape.last() == Some(&self.axes[usize::from(*a)].dim);
        let along = through.last.or_else(|| bits(own).filter(is_last).last());
        let row: AxisSet = along.map_or(0, |a| 1 << a);
        // No model is known to come here, and no test does. One that did would
        // have each number sorted by itself, and nothing would say so.
        if row == 0 && own != 0 {
            return fault(
                FindingKind::Unsupported,
                span,
                "which dimension the row is along is not clear: give the array a variable of its own",
            );
        }
        if function == ArrayFunction::AllocateByPriority
            && self.flat.exprs.axes(xs[1]) & gone_through & !own != 0
        {
            return fault(
                FindingKind::Dimensions,
                span,
                "the priorities are over more than the requests",
            );
        }
        for (i, &a) in args.iter().enumerate().skip(arrays) {
            xs[i] = self.expression(cx, a, read)?;
        }
        let mut profile = 0;
        if function == ArrayFunction::AllocateAvailable {
            profile = self.profile(&mut xs[1], span)?;
            let across = self.flat.exprs.axes(xs[1]) & (gone_through | profile) & !own;
            let columns: u32 = bits(across).map(|a| self.axes[a as usize].len).product();
            if columns != 4 {
                let message = format!(
                    "a requester's profile is 4 numbers -- its kind, priority, width and one more -- and these are {columns}"
                );
                return fault(FindingKind::Arguments, span, message);
            }
        }
        if arrays == 2 && self.flat.exprs.axes(xs[1]) & row != row {
            return fault(
                FindingKind::Dimensions,
                span,
                "an allocation takes a priority for each request, and this is one for all of them",
            );
        }
        let list = self.flat.exprs.list(&xs);
        let made = Made {
            now: Some(self.flat.exprs.push(Op::Array(function, row, list))),
            last: own,
            end: along,
            not: gone_through & !own | profile,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "array", made)?;
        self.give_back(gone_through | profile);
        let at = through.last.and(through.moved.last().copied());
        self.read_result(cx, v, used & !own, at, read, span)
    }

    /// Reads what an array function made as a variable over those dimensions
    /// would be read, had it been named: first `outer`, the axes of the
    /// equation that it depends on, then the function's own. `along` is the
    /// dimension of the equation that the last of those is, if it is one: it is
    /// read where the equation is, in a reduction too, and the others as stars.
    fn read_result(
        &mut self,
        cx: &Context,
        v: VarId,
        outer: AxisSet,
        along: Option<usize>,
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let mut indexes: Vec<Index> = bits(outer).map(Index::Axis).collect();
        let dims = self.flat.var(v).dims.clone();
        let first = indexes.len();
        indexes.resize(dims.len(), Index::At(0));
        let mut end = dims.len();
        if let Some(j) = along {
            end -= 1;
            indexes[end] = cx.active[j].at.index();
        }
        let stars: Vec<(usize, Star)> = (first..end).map(|i| (i, Star::all(dims[i]))).collect();
        let claimed: Vec<usize> = along.into_iter().collect();
        self.go_through(cx, v, &dims, &stars, read, &claimed, &mut indexes, span)?;
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(v, access)))
    }

    /// `VECTOR ELM MAP`: the value that is so many elements on from the one that
    /// its source names, over all of the variable the source is of (Vensim's
    /// page on it, as archived in 2021:
    /// vensim.com/documentation/fn_vector_elm_map.html, and `f` and `y` in
    /// test/sdeverywhere/models/vector/vector.mdl).
    ///
    /// Both arguments are read as they would be anywhere: a dimension of the
    /// equation is the element being computed, and in a reduction a star is the
    /// element that each term is for. So a map in a reduction gives what it
    /// gives as a variable that is then reduced. The page implies that, and no
    /// run checked in shows it: unverified.
    fn map(&mut self, cx: &Context, args: &[NodeId], read: Read, span: Span) -> Lowered<ExprId> {
        let (mut source, mut offset, mut extent) = (0, 0, 0);
        let by = if read == Read::Rows {
            Read::Elements
        } else {
            read
        };
        let (_, gone_through) = self.under(|l| {
            offset = l.expression(cx, args[1], by)?;
            (source, extent) = l.map_source(cx, args[0], &mut offset, read, by, span)?;
            Ok(source)
        })?;
        let axes = |x: ExprId| self.flat.exprs.axes(x);
        let own = gone_through & (axes(source) | axes(offset));
        let extent = self.flat.exprs.number(f64::from(extent));
        let list = self.flat.exprs.list(&[source, offset, extent]);
        let made = Made {
            now: Some(
                self.flat
                    .exprs
                    .push(Op::Array(ArrayFunction::ElmMap, own, list)),
            ),
            last: own,
            not: gone_through & !own,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "array", made)?;
        self.give_back(gone_through);
        self.read_result(cx, v, used & !own, None, read, span)
    }

    /// What a map counts from, which is a read of one element for each `offset`,
    /// and how many elements there are to count over.
    fn map_source(
        &mut self,
        cx: &Context,
        n: NodeId,
        offset: &mut ExprId,
        read: Read,
        by: Read,
        span: Span,
    ) -> Lowered<(ExprId, u32)> {
        let own_variable = |what: &str| {
            fault(
                FindingKind::Unsupported,
                span,
                format!(
                    "VECTOR ELM MAP counts along a variable, and this is {what}: give it a variable of its own"
                ),
            )
        };
        let call = match self.ast.node(n) {
            Node::Call(f, args) => Some((Function::from_sym(f), self.ast.list(args).to_vec())),
            _ => None,
        };
        let element = match &call {
            Some((Some(Function::Previous | Function::Init), args)) => args[0],
            _ => n,
        };
        let is_variable = match self.ast.node(element) {
            Node::Name(s) => self.find(cx.scope, s).is_some(),
            Node::Index(_, subscripts) => {
                let is_several = |&n: &NodeId| {
                    matches!(
                        self.ast.node(n),
                        Node::Star | Node::StarOf(_) | Node::Range(..)
                    )
                };
                if read == Read::Each && self.ast.list(subscripts).iter().any(is_several) {
                    return fault(
                        FindingKind::Dimensions,
                        span,
                        "VECTOR ELM MAP counts from one element, and this is several: name the one",
                    );
                }
                true
            }
            _ => false,
        };
        if !is_variable {
            return match (call, read) {
                (Some(_), _) => own_variable("worked out by a function"),
                // Each term of a reduction would be counted from the first value
                // and not from its own.
                (None, Read::Rows) => own_variable("worked out in a reduction"),
                (None, _) => self.map_computed(cx, n, span),
            };
        }
        let lagged = Context {
            lagged: matches!(&call, Some((Some(Function::Previous), _))),
            ..cx.clone()
        };
        let x = self.expression(&lagged, element, by)?;
        // An element that there is none of is a number that is not one.
        let Op::Load(v, access) = self.flat.exprs.op(x) else {
            return Ok((x, 1));
        };
        if call.is_some() && self.flat.exprs.is_computed(access) {
            return own_variable("worked out by a function");
        }
        // Inside a function that is called for each element, its variable has
        // the elements of each call, and this one's are counted over.
        let var = self.flat.var(v);
        let outer = self.flat.scopes[var.scope as usize].outer.len();
        let dims = var.dims.clone();
        let extent = dims[outer..].iter().map(|d| d.len).product();
        let source = match call {
            None => self.count_to(v, access, &dims, offset),
            Some((function, args)) => {
                let fallback = match (function, args.get(1)) {
                    (Some(Function::Init), _) => None,
                    (_, Some(&a)) => Some(self.expression(cx, a, by)?),
                    (_, None) => Some(self.flat.exprs.number(0.0)),
                };
                self.kept_whole(cx, (v, access), fallback, span)?
            }
        };
        Ok((source, extent))
    }

    /// A read whose indexes are known before the run. An index that is not is the
    /// first element there, and as many more to count.
    fn count_to(&mut self, v: VarId, access: Access, dims: &[Axis], offset: &mut ExprId) -> ExprId {
        let mut indexes = self.flat.exprs.indexes(access).to_vec();
        if self.flat.exprs.is_computed(access) {
            // To the nearest whole number by itself, as the machine takes it: a
            // half goes away from zero, and which way that is would change with
            // what is added.
            let exprs = &mut self.flat.exprs;
            let half = exprs.number(0.5);
            let [sign, far] = [Unary::Sign, Unary::Abs].map(|op| exprs.unary(op, *offset));
            let far = exprs.binary(Binary::Add, far, half);
            let far = exprs.unary(Unary::Int, far);
            *offset = exprs.binary(Binary::Mul, sign, far);
        }
        let mut stride = 1.0;
        for (index, d) in indexes.iter_mut().zip(dims).rev() {
            if let Index::Computed(x) = *index {
                let exprs = &mut self.flat.exprs;
                let [one, len, stride, none] =
                    [1.0, f64::from(d.len), stride, f64::NAN].map(|n| exprs.number(n));
                let at = exprs.unary(Unary::Int, x);
                let from = exprs.binary(Binary::Ge, at, one);
                let to = exprs.binary(Binary::Le, at, len);
                let there = exprs.binary(Binary::And, from, to);
                let before = exprs.binary(Binary::Sub, at, one);
                let more = exprs.binary(Binary::Mul, before, stride);
                let more = exprs.choose(there, more, none);
                *offset = exprs.binary(Binary::Add, *offset, more);
                *index = Index::At(0);
            }
            stride *= f64::from(d.len);
        }
        let access = self.flat.exprs.access(&indexes);
        self.flat.exprs.push(Op::Load(v, access))
    }

    /// An element of a variable as it was, and with it all of the variable: at
    /// the last step, before the first of which it is `fallback`, or without one
    /// as the run started.
    fn kept_whole(
        &mut self,
        cx: &Context,
        (v, element): (VarId, Access),
        fallback: Option<ExprId>,
        span: Span,
    ) -> Lowered<ExprId> {
        let dims = self.flat.var(v).dims.clone();
        let mut all = Vec::with_capacity(dims.len());
        for d in &dims {
            // New ones, so that they are in the order of the dimensions.
            all.push(self.new_axis(*d, span)?);
        }
        let every: Vec<Index> = all.iter().map(|&a| Index::Axis(a)).collect();
        let every = self.flat.exprs.access(&every);
        let now = self.flat.exprs.push(Op::Load(v, every));
        let last = set_of_axes(&all);
        let (class, what, made) = match fallback {
            Some(_) => (
                Class::Previous,
                "previous",
                Made {
                    now: Some(now),
                    initial: fallback,
                    last,
                    ..Made::default()
                },
            ),
            None => (
                Class::Initial,
                "init",
                Made {
                    initial: Some(now),
                    last,
                    ..Made::default()
                },
            ),
        };
        let (kept, used) = self.make(cx, class, what, made)?;
        self.give_back(last);
        let mut indexes: Vec<Index> = bits(used & !last).map(Index::Axis).collect();
        indexes.extend_from_slice(self.flat.exprs.indexes(element));
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(kept, access)))
    }

    /// A source that is worked out where it stands: an array of its own, of
    /// which a map counts from the first element. Vensim takes no such source;
    /// what it means here is by test/vector_computed_operand.
    fn map_computed(&mut self, cx: &Context, n: NodeId, span: Span) -> Lowered<(ExprId, u32)> {
        let shape: Vec<DimId> = self.shape(cx, n, false).iter().map(|d| d.0).collect();
        let mut through = Through::default();
        let (x, gone_through) = self.under(|l| {
            let inside;
            (inside, through) = l.through(cx, &shape, true, span)?;
            l.expression(&inside, n, Read::Elements)
        })?;
        let own = self.flat.exprs.axes(x) & gone_through;
        if own == 0 {
            return fault(
                FindingKind::Arguments,
                span,
                "VECTOR ELM MAP counts from an element of an array, and this is one number",
            );
        }
        let made = Made {
            now: Some(x),
            last: own,
            end: through.last.filter(|a| own >> a & 1 == 1),
            not: gone_through & !own,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "source", made)?;
        self.give_back(gone_through);
        let mut indexes: Vec<Index> = bits(used & !own).map(Index::Axis).collect();
        let extent = bits(own).map(|a| self.axes[a as usize].len).product();
        indexes.resize(self.flat.var(v).dims.len(), Index::At(0));
        let access = self.flat.exprs.access(&indexes);
        Ok((self.flat.exprs.push(Op::Load(v, access)), extent))
    }

    /// Has a profile read in all of its columns, of which it names the first,
    /// and gives the axis they are along.
    fn profile(&mut self, x: &mut ExprId, span: Span) -> Lowered<AxisSet> {
        let Op::Load(v, access) = self.flat.exprs.op(*x) else {
            return Ok(0);
        };
        let mut indexes = self.flat.exprs.indexes(access).to_vec();
        let columns = self.flat.var(v).dims.last().copied();
        let (Some(last), Some(columns)) = (indexes.last_mut(), columns) else {
            return Ok(0);
        };
        let Index::At(named) = *last else {
            return Ok(0);
        };
        if named != 0 {
            let message = format!(
                "a requester's profile is read from the first of its 4 numbers, and this names number {}",
                named + 1
            );
            return fault(FindingKind::Arguments, span, message);
        }
        let a = self.axis(columns, span)?;
        *last = Index::Axis(a);
        let access = self.flat.exprs.access(&indexes);
        *x = self.flat.exprs.push(Op::Load(v, access));
        Ok(1 << a)
    }

    /// Where the arguments of an array function stand: a dimension of the
    /// equation that the function goes along is at an axis of the function's
    /// own there. So whatever an argument has by that dimension's name, however
    /// deep it is, moves with it, and the argument means what a variable that
    /// holds it would. That Vensim means the same is unverified: no run checked
    /// in has more than variables for these arguments.
    ///
    /// That is the one dimension that goes with the last of the first argument's
    /// `shape`: an equation's others are where they are, each element's row by
    /// itself. With `whole` it is all of them.
    fn through(
        &mut self,
        cx: &Context,
        shape: &[DimId],
        whole: bool,
        span: Span,
    ) -> Lowered<(Context, Through)> {
        let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
        // A dimension that is written twice is the equation's second of it, if
        // it has two.
        let pair = |some: &[DimId]| {
            let pairs = self.flat.dims.pair(some, &active, Pairing::Direct);
            pairs.last().copied().flatten()
        };
        let last = pair(shape).or_else(|| pair(&shape[shape.len().saturating_sub(1)..]));
        let rest = (0..active.len()).filter(|&j| whole && Some(j) != last);
        let mut inside = cx.clone();
        let mut used = Vec::new();
        let moved: Vec<usize> = rest.chain(last).collect();
        for &j in &moved {
            let (dim, len) = (active[j], self.flat.dims.len(active[j]));
            let axis = self.row(&Star::all(Axis { dim, len }), &mut used, span)?;
            inside.active[j].at = Where::Axis(axis);
        }
        let last = last.and(used.last().copied());
        Ok((inside, Through { moved, last }))
    }

    /// The dimensions that an argument goes through as it is written: those of
    /// the array in it that has all the others', and where there is none those
    /// of each in turn. Where it is `called` by a function that makes one value of
    /// it, what it goes through is that function's own, and only what the equation
    /// is over counts. With each is whether it is gone through whatever the
    /// equation is over: a star, a range, or one that no dimension of the
    /// equation goes with.
    fn shape(&mut self, cx: &Context, n: NodeId, called: bool) -> Vec<(DimId, bool)> {
        let of_all = |l: &mut Self, ns: &[(NodeId, bool)]| {
            let shapes = ns.iter().map(|&(n, called)| l.shape(cx, n, called));
            let both = |mut a: Vec<(DimId, bool)>, mut b: Vec<(DimId, bool)>| {
                let has = |all: &[(DimId, bool)], d: DimId| all.iter().any(|x| x.0 == d);
                if b.len() > a.len() && a.iter().all(|d| has(&b, d.0)) {
                    std::mem::swap(&mut a, &mut b);
                }
                for (dim, whole) in b {
                    match a.iter_mut().find(|x| x.0 == dim) {
                        Some(same) => same.1 |= whole,
                        None => a.push((dim, whole)),
                    }
                }
                a
            };
            shapes.reduce(both).unwrap_or_default()
        };
        match self.ast.node(n) {
            Node::Name(s) => {
                if let Some(d) = self.flat.dims.named(s) {
                    return vec![(d, false)];
                }
                let own = self.own_dimensions(cx, s);
                let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
                let pairs = self.flat.dims.pair(&own, &active, Pairing::Direct);
                let dims = own.into_iter().zip(pairs);
                dims.filter(|(_, pair)| !called || pair.is_some())
                    .map(|(d, pair)| (d, pair.is_none()))
                    .collect()
            }
            Node::Index(s, subscripts) => {
                let own = self.own_dimensions(cx, s);
                let subscripts = self.ast.list(subscripts).to_vec();
                let one = |(n, dim): (NodeId, DimId)| match self.ast.node(n) {
                    // An element, whatever else has its name.
                    Node::Name(_) | Node::Number(_)
                        if self
                            .fixed(
                                Axis {
                                    dim,
                                    len: self.flat.dims.len(dim),
                                },
                                n,
                            )
                            .is_some() =>
                    {
                        Vec::new()
                    }
                    Node::Star | Node::Range(..) if !called => vec![(dim, true)],
                    Node::StarOf(part) if !called => {
                        let part = self.flat.dims.named(part);
                        part.map(|d| (d, true)).into_iter().collect()
                    }
                    Node::Star | Node::Range(..) | Node::StarOf(_) => Vec::new(),
                    Node::Position(n) => {
                        let nth = (n as usize).checked_sub(1).and_then(|n| cx.active.get(n));
                        nth.map(|a| (a.dim, false)).into_iter().collect()
                    }
                    _ => self.shape(cx, n, called),
                };
                subscripts.into_iter().zip(own).flat_map(one).collect()
            }
            Node::Call(f, args) => {
                let args = self.ast.list(args).to_vec();
                let builtin = Function::from_sym(f).filter(|_| self.called(cx, f).is_none());
                let reduced = builtin.map_or(0, |b| b.reduced(args.len()));
                let one = |(i, a): (usize, &NodeId)| (*a, called || i < reduced);
                let args: Vec<(NodeId, bool)> = args.iter().enumerate().map(one).collect();
                of_all(self, &args)
            }
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) => self.shape(cx, a, called),
            Node::Transpose(a) => {
                let mut turned = self.shape(cx, a, called);
                turned.reverse();
                turned
            }
            Node::Binary(_, a, b) => of_all(self, &[(a, called), (b, called)]),
            Node::If(a, b, c) => of_all(self, &[(a, called), (b, called), (c, called)]),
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
