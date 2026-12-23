// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What needs more than an operation: reductions, functions that give arrays,
//! and the functions of what was, each of which has a variable made for it.

use std::collections::BTreeMap;

use super::equation::{Context, Where};
use super::reference::{Read, Star};
use super::{Class, Equation, Inner, Lower, Lowered, Target, Var, fault, listed, set_of};
use crate::belt::Part;
use crate::finding::{FindingKind, Place};
use crate::ir::{
    AXES, Access, ArrayFunction, Axis, AxisId, AxisSet, Binary, ExprId, Index, Op, Reducer,
    Renumber, Unary, VarId, bits,
};
use crate::table::Mode;
use simlin_base::dimensions::{DimId, Pairing};
use simlin_base::function::Function;
use simlin_base::names::Sym;
use simlin_base::parse::{Node, NodeId, Span};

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

/// A dimension that an argument goes through as it is written.
#[derive(Clone, Copy)]
struct Along {
    dim: DimId,
    /// Whether it does whatever the equation is over: by a star or a range, or
    /// because no dimension of the equation goes with it.
    whole: bool,
    /// The one of the equation's dimensions that it is where the equation is along.
    with: Option<usize>,
}

impl Along {
    fn new(dim: DimId, with: Option<usize>) -> Along {
        Along {
            dim,
            whole: with.is_none(),
            with,
        }
    }

    /// Whether two of them are one: a dimension, or what goes with one of the
    /// equation's.
    fn is_same(&self, other: &Along) -> bool {
        self.dim == other.dim || self.with.is_some() && self.with == other.with
    }
}

impl Lower<'_> {
    pub fn reduction(
        &mut self,
        cx: &Context,
        function: Function,
        arg: NodeId,
        span: Span,
    ) -> Lowered<ExprId> {
        let inside = Context {
            alone: matches!(self.ast.node(arg), Node::Index(..)),
            ..cx.clone()
        };
        let (x, inner) = self.under(|l| {
            let x = l.expression(&inside, arg, Read::Through)?;
            if function != Function::Stddev || l.axes.inner.ranges.is_empty() {
                return Ok(x);
            }
            let mean = l.reduction(cx, Function::Mean, arg, span)?;
            let away = l.flat.exprs.binary(Binary::Sub, x, mean);
            Ok(l.flat.exprs.binary(Binary::Mul, away, away))
        })?;
        let along = inner.axes();
        self.give_back(along);
        if !inner.ranges.is_empty() {
            return Ok(self.within(function, x, along, &inner.ranges));
        }
        // A conveyor by itself has what is on it.
        if !matches!(self.flat.exprs.op(x), Op::Load(v, _) if self.is_conveyor(v)) {
            self.warn_of_one(function, &inner, self.ast.span(arg));
        }
        let reducer = match function {
            // Of what is on a conveyor that is its own value.
            Function::Sum => return Ok(self.flat.exprs.push(Op::Reduce(Reducer::Sum, along, x))),
            Function::Prod => Some(Reducer::Product),
            Function::Mean => Some(Reducer::Mean),
            Function::Max => Some(Reducer::Max),
            Function::Min => Some(Reducer::Min),
            Function::Stddev => Some(Reducer::Stddev),
            _ => None,
        };
        if along != 0 {
            self.not_both(cx.scope, arg, span)?;
        } else if let Some(x) = self.of_slats(x, reducer.map_or(Part::Size, Part::Each), span)? {
            return Ok(x);
        }
        let reducer = match reducer {
            Some(reducer) => reducer,
            None => {
                let size = bits(along).map(|a| f64::from(self.axes[a].len)).product();
                return Ok(self.flat.exprs.number(size));
            }
        };
        Ok(self.flat.exprs.push(Op::Reduce(reducer, along, x)))
    }

    /// Tells of a reduction that goes along nothing though there are arrays in it: each is
    /// the value for the equation's element, since subscripts that are the equation's
    /// dimensions "can be omitted" (XMILE 1.0 section 3.7.1). Whoever wrote `MEAN(A)` may
    /// well mean "all elements in array A", as the examples there do.
    fn warn_of_one(&mut self, function: Function, inner: &Inner, span: Span) {
        let Some(text) = self.text.filter(|_| inner.axes() == 0) else {
            return;
        };
        let scope = &self.flat.scopes[self.flat.var(text.var).scope as usize];
        // The library's own models are not what a person wrote.
        let Some(model) = self.project.models.get(scope.model) else {
            return;
        };
        let clause = &model.variables[(text.var.0 - scope.first) as usize].clauses;
        let clause = &clause[text.clause as usize];
        let written = if text.initial {
            &clause.initial
        } else {
            &clause.equation
        };
        let written = written.as_deref().unwrap_or_default();
        let part = |from: u32, to: u32| &written[from as usize..to as usize];
        let (mut are, mut whole) = (Vec::new(), Vec::new());
        for here in &inner.here {
            let is = format!("'{}'", part(here.span.start, here.span.end));
            if are.contains(&is) {
                continue;
            }
            are.push(is);
            let (mut all, mut from) = (String::new(), here.span.start);
            for subscript in &here.subscripts {
                all += &format!("{}*", part(from, subscript.start));
                from = subscript.end;
            }
            all += part(from, here.span.end);
            if here.subscripts.is_empty() {
                all += &format!("[{}]", vec!["*"; here.dimensions].join(","));
            }
            whole.push(format!("'{all}'"));
        }
        if are.is_empty() {
            return;
        }
        let message = format!(
            "{} {} for this element alone, so {} has one value: write {} for all elements",
            listed(&are),
            if are.len() == 1 {
                "is here the value"
            } else {
                "are here the values"
            },
            function.name().to_uppercase().replace('_', " "),
            listed(&whole)
        );
        let place = Place {
            clause: text.clause as usize,
            initial: text.initial,
            span,
        };
        self.warn(text.var, FindingKind::OneValue, Some(place), message);
    }

    /// A reduction along ranges whose ends the model works out: of all of each
    /// dimension, where a position outside its range gives what changes nothing.
    /// For a deviation `x` is the square of each one's distance from the mean.
    ///
    /// An end is cut to a whole number, and one that is no number is before the
    /// first. Of nothing at all a sum is 0 and a product 1, as of any array, and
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
        let whole = bits(along & !ranged).map(|a| f64::from(self.axes[a].len));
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
        let (_, inner) = self.under(|l| {
            for &a in &args[..2] {
                xs.push(l.expression(cx, a, Read::Through)?);
            }
            Ok(xs[0])
        })?;
        let (from, to) = (self.ast.span(args[0]).start, self.ast.span(args[1]).end);
        let span = Span {
            start: from,
            end: to,
        };
        self.warn_of_one(Function::VectorSelect, &inner, span);
        let along = inner.axes();
        for &a in &args[2..] {
            xs.push(self.expression(cx, a, read)?);
        }
        self.give_back(along);
        let xs = self.flat.exprs.list(&xs);
        Ok(self.flat.exprs.push(Op::Select(along, xs)))
    }

    /// A function that sorts, ranks or shares a line: a variable of its own over
    /// the dimensions that its first argument goes through.
    ///
    /// The line is along the last of them, and there is one for each element of
    /// the others (Vensim's output in test/test-models/tests/vector_order,
    /// allocate_available and allocate_by_priority). One number is a line of one.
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
        let shape = self.shape(cx, args[0], read, span)?;
        // One request beside a priority for each element of the equation: each would
        // get all there is, as if it were alone.
        let of_each = |a: &Along| a.with.is_some();
        let is_one_of_many = arrays == 2
            && shape.is_empty()
            && (self.shapes(cx, args[1], false, read).iter().flatten()).any(of_each);
        let last = shape.last().copied();
        // In a reduction a star is the reduction's, be the equation over the
        // same dimension or not.
        let of_equation = last.filter(|l| read == Read::Each || !l.whole);
        let with = of_equation.and_then(|l| l.with);
        let mut xs = vec![0; args.len()];
        let mut moved = None;
        let mut own = 0;
        let (_, inner) = self.under(|l| {
            let inside;
            l.axes.inner.lined = read == Read::Each;
            (inside, moved) = l.with_own_axis(cx, with, span)?;
            xs[0] = l.expression(&inside, args[0], Read::Elements)?;
            own = l.axes.inner.axes();
            if arrays == 2 {
                // Whose priority is whose goes by the requesters' names.
                l.axes.inner.partners = own;
                xs[1] = l.expression(&inside, args[1], Read::Elements)?;
            }
            Ok(xs[0])
        })?;
        let gone_through = inner.axes();
        let is_last = |a: &AxisId| last.is_some_and(|l| l.dim == self.axes[*a].dim);
        let along = match moved {
            Some((_, a)) => Some(a),
            None => bits(own).filter(is_last).last(),
        };
        let line: AxisSet = along.map_or(0, |a| 1 << a);
        // No model is known to come here, and no test does. One that did would
        // have each number sorted by itself, and nothing would say so.
        if line == 0 && own != 0 {
            return fault(
                FindingKind::Unsupported,
                span,
                "which dimension this goes along is not clear: give the array a variable of its own",
            );
        }
        let by_priority = function == ArrayFunction::AllocateByPriority;
        if is_one_of_many || by_priority && self.flat.exprs.axes(xs[1]) & gone_through & !own != 0 {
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
            let columns: u32 = bits(across).map(|a| self.axes[a].len).product();
            if columns != 4 {
                let message = format!(
                    "a requester's profile is 4 numbers -- its kind, priority, width and one more -- and these are {columns}"
                );
                return fault(FindingKind::Arguments, span, message);
            }
        }
        if arrays == 2 && self.flat.exprs.axes(xs[1]) & line != line {
            return fault(
                FindingKind::Dimensions,
                span,
                "an allocation takes a priority for each request, and this is one for all of them",
            );
        }
        let list = self.flat.exprs.list(&xs);
        let made = Made {
            now: Some(self.flat.exprs.push(Op::Array(function, line, list))),
            last: own,
            end: along,
            not: gone_through & !own | profile,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "array", made)?;
        self.give_back(gone_through | profile);
        let at = moved.map(|(j, _)| j);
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
        // Where one value belongs all that goes with the equation is lined up with it
        // by now, and what is left goes with none.
        let claimed: Vec<usize> = match read {
            Read::Each => (0..cx.active.len()).collect(),
            _ => along.into_iter().collect(),
        };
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
        let (mut offset, mut extent) = (0, 0);
        let by = if read == Read::Through {
            Read::Elements
        } else {
            read
        };
        let (source, inner) = self.under(|l| {
            offset = l.expression(cx, args[1], by)?;
            let source;
            (source, extent) = l.map_source(cx, args[0], read, by, span)?;
            Ok(source)
        })?;
        let own = inner.axes();
        let extent = self.flat.exprs.number(f64::from(extent));
        let list = self.flat.exprs.list(&[source, offset, extent]);
        let made = Made {
            now: Some(
                self.flat
                    .exprs
                    .push(Op::Array(ArrayFunction::ElmMap, own, list)),
            ),
            last: own,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "array", made)?;
        self.give_back(own);
        self.read_result(cx, v, used & !own, None, read, span)
    }

    /// What a map counts from, which is a read of an element that is known
    /// before the run, and how many elements there are to count over.
    ///
    /// Vensim's page has nothing but an element of a variable here, and nor does
    /// any model from outside in test/. What is worked out where it stands would
    /// first need a variable to count along, and which one a person can say.
    fn map_source(
        &mut self,
        cx: &Context,
        n: NodeId,
        read: Read,
        by: Read,
        span: Span,
    ) -> Lowered<(ExprId, u32)> {
        let is_several = |&n: &NodeId| {
            matches!(
                self.ast.node(n),
                Node::Star | Node::StarOf(_) | Node::Range(..)
            )
        };
        let is_variable = match self.ast.node(n) {
            Node::Name(s) => self.find(cx.scope, s).is_some(),
            Node::Index(_, subscripts) => {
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
            return fault(
                FindingKind::Unsupported,
                span,
                "VECTOR ELM MAP counts along a variable, and this is worked out: give it a variable of its own",
            );
        }
        let x = self.expression(cx, n, by)?;
        // An element that there is none of is a number that is not one.
        let Op::Load(v, access) = self.flat.exprs.op(x) else {
            return Ok((x, 1));
        };
        if self.flat.exprs.is_computed(access) {
            return fault(
                FindingKind::Unsupported,
                span,
                "which element VECTOR ELM MAP counts from cannot change as the model runs: count from the first, and add the rest to the offset",
            );
        }
        // Inside a function that is called for each element, its variable has
        // the elements of each call, and this one's are counted over.
        let var = self.flat.var(v);
        let outer = self.flat.scopes[var.scope as usize].outer.len();
        let extent = var.dims[outer..].iter().map(|d| d.len).product();
        Ok((x, extent))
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

    /// Where the arguments of an array function stand: the dimension of the
    /// equation that the function goes along is at an axis of the function's
    /// own there. So whatever an argument has by that dimension's name, however
    /// deep it is, moves with it, and the argument means what a variable that
    /// holds it would. That Vensim means the same is unverified: no run checked
    /// in has more than variables for these arguments.
    ///
    /// It is the one that the last of the first argument's [`Lower::shape`] goes
    /// `with`, if it is one, and is given by its number in the equation, with the
    /// axis. An equation's others are where they are, each element's line by itself.
    fn with_own_axis(
        &mut self,
        cx: &Context,
        with: Option<usize>,
        span: Span,
    ) -> Lowered<(Context, Option<(usize, AxisId)>)> {
        let mut inside = cx.clone();
        let Some(j) = with else {
            return Ok((inside, None));
        };
        let dim = cx.active[j].dim;
        let len = self.flat.dims.len(dim);
        let a = self.go_along(&Star::all(Axis { dim, len }), &mut Vec::new(), span)?;
        inside.active[j].at = Where::Axis(a);
        Ok((inside, Some((j, a))))
    }

    /// The dimensions that the line of an array function is found among, the one that
    /// it goes along last: those of the reference in its argument that has all the
    /// others'. Where none has, or two have and end with different ones, only the
    /// order that they are written in would say which is the last, and a product is
    /// not to mean another thing turned round.
    fn shape(&mut self, cx: &Context, n: NodeId, read: Read, span: Span) -> Lowered<Vec<Along>> {
        let shapes = self.shapes(cx, n, false, read);
        let has = |all: &[Along], d: &Along| all.iter().any(|x| x.is_same(d));
        let has_all = |s: &&Vec<Along>| shapes.iter().flatten().all(|d| has(s, d));
        let whole: Vec<&Vec<Along>> = shapes.iter().filter(has_all).collect();
        // The first of the longest: one can have a dimension twice.
        let longest = whole.iter().rev().max_by_key(|s| s.len());
        let ends = |s: &[Along]| longest.is_some_and(|l| l[l.len() - 1].is_same(&s[s.len() - 1]));
        if !shapes.is_empty() && !(longest.is_some() && whole.iter().all(|s| ends(s))) {
            let mut all: Vec<Along> = Vec::new();
            for d in shapes.iter().flatten() {
                if !has(&all, d) {
                    all.push(*d);
                }
            }
            let names = all.iter().map(|d| self.flat.dims.name(d.dim));
            let names: Vec<String> = names.map(|n| format!("'{}'", self.names.str(n))).collect();
            let message = format!(
                "this is over {}, and only the order of writing says which it goes along: put it in a variable of its own, whose last dimension is the one to go along",
                listed(&names)
            );
            return fault(FindingKind::Dimensions, span, message);
        }
        let mut out = longest.map_or(Vec::new(), |s| s.to_vec());
        for one in &mut out {
            let is_one = *one;
            for same in shapes.iter().flatten().filter(|d| d.is_same(&is_one)) {
                one.whole |= same.whole;
                one.with = one.with.or(same.with);
            }
        }
        Ok(out)
    }

    /// What each reference in an argument goes through, as it is written, but for
    /// those that go through nothing. One that goes with a dimension of the equation
    /// is that one, whatever its name. Where the argument is `called` by a function
    /// that makes one value of it, what it goes through is that function's own, and
    /// only what the equation is over counts.
    fn shapes(&mut self, cx: &Context, n: NodeId, called: bool, read: Read) -> Vec<Vec<Along>> {
        let of_all = |l: &mut Self, ns: &[(NodeId, bool)]| {
            let of = |&(n, called): &(NodeId, bool)| l.shapes(cx, n, called, read);
            ns.iter().flat_map(of).collect()
        };
        let one = |all: Vec<Along>| {
            if all.is_empty() {
                Vec::new()
            } else {
                vec![all]
            }
        };
        match self.ast.node(n) {
            Node::Name(s) => {
                let active: Vec<DimId> = cx.active.iter().map(|a| a.dim).collect();
                let direct =
                    |l: &Self, own: &[DimId]| l.flat.dims.pair(own, &active, Pairing::Direct);
                if let Some(dim) = self.flat.dims.named(s) {
                    let along = Along::new(dim, direct(self, &[dim])[0]);
                    return one(if called && along.whole {
                        vec![]
                    } else {
                        vec![along]
                    });
                }
                let own = self.own_dimensions(cx, s);
                let pairs = direct(self, &own);
                let claimed: Vec<usize> = pairs.iter().copied().flatten().collect();
                let dims = own.into_iter().zip(pairs);
                let dims = dims.filter(|(_, with)| !called || with.is_some());
                let out: Vec<Along> = dims.map(|(dim, with)| Along::new(dim, with)).collect();
                let stars: Vec<usize> = (0..out.len()).filter(|&at| out[at].whole).collect();
                one(self.lined_up(cx, out, &stars, &claimed, read))
            }
            Node::Index(s, subscripts) => {
                let own = self.own_dimensions(cx, s);
                let subscripts = self.ast.list(subscripts).to_vec();
                let (mut out, mut stars, mut claimed) = (Vec::new(), Vec::new(), Vec::new());
                for (n, dim) in subscripts.into_iter().zip(own) {
                    let len = self.flat.dims.len(dim);
                    let star = match self.ast.node(n) {
                        // An element, whatever else has its name.
                        Node::Name(_) | Node::Number(_)
                            if self.fixed(Axis { dim, len }, n).is_some() =>
                        {
                            None
                        }
                        Node::Star | Node::Range(..) => Some(dim),
                        Node::StarOf(part) => self.flat.dims.named(part),
                        Node::Position(n) => {
                            let j = (n as usize).wrapping_sub(1);
                            out.extend(cx.active.get(j).map(|a| Along::new(a.dim, Some(j))));
                            None
                        }
                        Node::Name(s) if let Some(dim) = self.flat.dims.named(s) => {
                            let with = self.named_by(cx, dim, &claimed);
                            claimed.extend(with);
                            out.extend(with.map(|_| Along::new(dim, with)));
                            // One that the equation is not over is gone through.
                            with.is_none().then_some(dim)
                        }
                        _ => {
                            out.extend(self.shapes(cx, n, called, read).into_iter().flatten());
                            None
                        }
                    };
                    if let Some(dim) = star.filter(|_| !called) {
                        stars.push(out.len());
                        out.push(Along::new(dim, None));
                    }
                }
                one(self.lined_up(cx, out, &stars, &claimed, read))
            }
            Node::Call(f, args) => {
                let args = self.ast.list(args).to_vec();
                let builtin = Function::from_sym(f).filter(|_| self.called(cx, f).is_none());
                let reduced = builtin.map_or(0, |b| b.reduced(args.len()));
                let arg = |(i, a): (usize, &NodeId)| (*a, called || i < reduced);
                let args: Vec<(NodeId, bool)> = args.iter().enumerate().map(arg).collect();
                of_all(self, &args)
            }
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) => self.shapes(cx, a, called, read),
            Node::Transpose(a) => {
                let mut turned = self.shapes(cx, a, called, read);
                turned.iter_mut().for_each(|s| s.reverse());
                turned
            }
            Node::Binary(..) => {
                let terms = self.ast.terms(n).into_iter();
                let terms: Vec<(NodeId, bool)> = terms.map(|n| (n, called)).collect();
                of_all(self, &terms)
            }
            Node::If(a, b, c) => of_all(self, &[(a, called), (b, called), (c, called)]),
            Node::Star | Node::StarOf(_) | Node::Range(..) | Node::Position(_) => {
                unreachable!("only a subscript is one of these")
            }
            Node::Number(_) | Node::List(_) => Vec::new(),
        }
    }

    /// What a reference goes through, with the dimension of the equation that each of
    /// its `stars`, by their places, goes with where one value belongs: sooner one
    /// that is not `claimed` by what it names.
    fn lined_up(
        &self,
        cx: &Context,
        mut all: Vec<Along>,
        stars: &[usize],
        claimed: &[usize],
        read: Read,
    ) -> Vec<Along> {
        if read == Read::Each {
            let source: Vec<DimId> = stars.iter().map(|&at| all[at].dim).collect();
            let pairs = self.pair_stars(cx, &source, claimed, false);
            for (&at, with) in stars.iter().zip(pairs) {
                all[at].with = with;
            }
        }
        all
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
        // Both variables are over the same axes, so that an element's number in
        // one is its number in the other.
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

    /// A lookup in a table that is picked as the model runs, along any of the
    /// dimensions of its variable: a read of a variable that has what each table
    /// there gives, by the same index. So the index means what it does for an array.
    pub fn pick_table(
        &mut self,
        cx: &Context,
        mode: Option<Mode>,
        (v, access): (VarId, Access),
        at: NodeId,
        read: Read,
        span: Span,
    ) -> Lowered<ExprId> {
        let dims = self.flat.var(v).dims.clone();
        let mut each = self.flat.exprs.indexes(access).to_vec();
        let mut picked: BTreeMap<AxisId, Index> = BTreeMap::new();
        for (index, d) in each.iter_mut().zip(dims) {
            if let Index::Computed(_) = index {
                // In use while the argument is lowered, which has axes of its own.
                let a = self.axis(d, span)?;
                picked.insert(a, std::mem::replace(index, Index::Axis(a)));
            }
        }
        let along = picked.keys().fold(0, |set, a| set | 1 << a);
        let x = self.expression(cx, at, read)?;
        self.flat.exprs.here = span;
        let each = self.flat.exprs.access(&each);
        let each = self.one_for_all(v, each);
        let made = Made {
            now: Some(self.flat.exprs.push(Op::Lookup(mode, v, each, x))),
            last: along,
            ..Made::default()
        };
        let (v, used) = self.make(cx, Class::Value, "part", made)?;
        self.give_back(along);
        let mut indexes: Vec<Index> = bits(used & !along).map(Index::Axis).collect();
        indexes.extend(picked.into_values());
        let access = self.flat.exprs.access(&indexes);
        Ok(self.flat.exprs.push(Op::Load(v, access)))
    }

    /// An expression, or if it is a tall one, a read of a variable that has its
    /// value: so none is so tall that the passes after this one cannot follow it
    /// on the stack, whatever a long sum or a deep call is made of.
    pub fn held(&mut self, cx: &Context, x: ExprId) -> Lowered<ExprId> {
        // What gives a whole array stays the whole of its equation.
        let is_whole = matches!(self.flat.exprs.op(x), Op::Array(..));
        if self.flat.exprs.height(x) < self.limits.tallest || is_whole {
            return Ok(x);
        }
        let made = Made {
            now: Some(x),
            ..Made::default()
        };
        self.make_and_read(cx, Class::Value, "part", made)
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
        let mut axes = Vec::with_capacity(self.axes.all.len());
        let end = made.end.map_or(0, |a| 1 << a);
        for a in bits(used & !made.last)
            .chain(bits(made.last & !end))
            .chain(made.end)
            .chain(bits(set_of(self.axes.all.len()) & !used))
        {
            renumber.0[a as usize] = axes.len() as AxisId;
            axes.push(self.axes[a]);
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
                    text: l.text,
                }])
            })
        };
        let (equations, initial) = (keep(self, made.now), keep(self, made.initial));
        let var = &mut self.flat.vars[v.0 as usize];
        (var.equations, var.initial) = (equations, initial);
        Ok((v, used))
    }
}
