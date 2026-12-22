// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A reference to a variable: which variable a name means, and which of its
//! elements are read where the reference stands.

use super::equation::{Active, Context, Where};
use super::expand::too_many_axes;
use super::expression::{are_given, several};
use super::models::unknown_variable;
use super::{Class, Fault, Here, Inner, Lower, Lowered, fault, listed};
use crate::finding::{FindingKind, Misread};
use crate::ir::{AXES, Access, Axis, AxisId, AxisSet, ExprId, Index, Op, VarId, bits};
use simlin_base::dimensions::{DimId, MapId, NONE, Pairing};
use simlin_base::names::{PATH, Sym};
use simlin_base::parse::{Node, NodeId, Span};

/// How arrays are read where an expression stands.
#[derive(Clone, Copy, PartialEq)]
pub enum Read {
    /// One value for each element of the equation.
    Each,
    /// Under a reduction: what the equation is over is where it is, and the
    /// rest is gone through.
    Through,
    /// By a function that takes arrays: as under a reduction, and a dimension
    /// that is named and that the equation is not over is gone through too.
    Elements,
}

/// One dimension of a reference that is gone through: along what, how long that
/// is, and where its elements are on the variable's own dimension.
pub struct Star {
    pub dim: DimId,
    pub len: u32,
    pub map: Option<MapId>,
    /// The positions from and to which it goes, for a range.
    pub range: Option<(u32, u32)>,
}

impl Star {
    /// All of a dimension.
    pub fn all(d: Axis) -> Star {
        Star {
            dim: d.dim,
            len: d.len,
            map: None,
            range: None,
        }
    }
}

/// What one subscript of a reference comes to: an index, or a part of the
/// dimension to go through.
enum Subscript {
    At(Index),
    Star(Star),
}

impl Lower<'_> {
    /// The variable a name means in a scope, by way of the modules its path
    /// names.
    pub fn resolve(&mut self, scope: u32, name: Sym, span: Span) -> Lowered<VarId> {
        self.find(scope, name)
            .map_or_else(|| unknown_variable(&self.names, name, span), Ok)
    }

    pub fn find(&mut self, scope: u32, name: Sym) -> Option<VarId> {
        let s = &self.flat.scopes[scope as usize];
        if let Some(&i) = self.models[s.model].index.get(&name) {
            return Some(VarId(s.first + i));
        }
        let (head, rest) = self.names.str(name).split_once(PATH)?;
        // A path that starts at a separator is from here.
        let child = if head.is_empty() {
            scope
        } else {
            let i = *self.models[s.model].index.get(&self.names.get(head)?)?;
            s.children.iter().find(|c| c.0 == i)?.1
        };
        let rest = rest.to_string();
        let rest = self.names.sym(&rest);
        self.find(child, rest)
    }

    /// The value of a variable, at some subscripts or as it is where the
    /// reference stands.
    pub fn reference(
        &mut self,
        cx: &Context,
        v: VarId,
        subscripts: Option<&[NodeId]>,
        read: Read,
        pairing: Pairing,
        span: Span,
    ) -> Lowered<ExprId> {
        let what = match self.flat.var(v).class {
            Class::Table => "a lookup table: give it a value to look up",
            Class::Module => "a module: name one of its variables",
            _ => {
                let access = self.access(cx, v, subscripts, read, pairing, span)?;
                return Ok(self.flat.exprs.push(Op::Load(v, access)));
            }
        };
        let kind = if self.flat.var(v).class == Class::Table {
            FindingKind::Table
        } else {
            FindingKind::UnknownVariable
        };
        fault(
            kind,
            span,
            format!("{} is {what}", self.name_in(cx.scope, v)),
        )
    }

    /// Tells of what is wrong with the tables of a variable that something is
    /// looked up in. Of others that is no more than a warning.
    pub fn look_at_tables(&mut self, v: VarId) {
        for (text, fault) in self.faults_of(v).to_vec() {
            self.report(v, text, &fault);
        }
    }

    /// Which of a variable's tables a reference reads: one that is worked out as
    /// the model runs is for [`Lower::pick_table`].
    pub fn table_access(
        &mut self,
        cx: &Context,
        v: VarId,
        subscripts: Option<&[NodeId]>,
        read: Read,
        span: Span,
    ) -> Lowered<Access> {
        if self.flat.var(v).class == Class::Table {
            self.look_at_tables(v);
        }
        if self.is_one_empty(self.flat.var(v).tables) {
            let message = format!("{} has no points to look up in", self.name_in(cx.scope, v));
            return fault(FindingKind::Table, span, message);
        }
        // One table is every element's, and is read by none that there is not.
        let one = self.flat.var(v).tables.1 == 1;
        if one && subscripts.is_none() {
            return Ok(self.flat.exprs.access(&[]));
        }
        let access = self.access(cx, v, subscripts, read, Pairing::Direct, span)?;
        Ok(self.one_for_all(v, access))
    }

    /// A read of a variable's tables, or where it has one for every element and the
    /// read is at some element wherever it is, of that.
    pub fn one_for_all(&mut self, v: VarId, access: Access) -> Access {
        let finds = |i: &Index| match *i {
            Index::At(e) => e != NONE,
            Index::Map(_, m) => !self.flat.dims.map(m).contains(&NONE),
            Index::Axis(_) => true,
            Index::Computed(_) => false,
        };
        let one = self.flat.var(v).tables.1 == 1;
        if one && self.flat.exprs.indexes(access).iter().all(finds) {
            return self.flat.exprs.access(&[]);
        }
        access
    }

    /// Where a reference reads its variable, one index for each of the
    /// variable's dimensions.
    pub fn access(
        &mut self,
        cx: &Context,
        v: VarId,
        subscripts: Option<&[NodeId]>,
        read: Read,
        pairing: Pairing,
        span: Span,
    ) -> Lowered<Access> {
        let var = self.flat.var(v);
        // Whatever a name can mean here is in the same expansion, or in none.
        let outer = self.flat.scopes[var.scope as usize].outer.len();
        let dims = var.dims.clone();
        let own = &dims[outer..];
        let mut claimed = Vec::new();
        // The dimensions that a subscript is worked out to be no element of.
        let mut before = Vec::new();
        let read_at = match subscripts {
            None => self.whole_reference(cx, v, own, pairing, span)?,
            Some(subscripts) => {
                if subscripts.len() != own.len() {
                    let name = self.name_in(cx.scope, v);
                    let (dims, given) = (own.len(), subscripts.len());
                    let has = match dims {
                        0 => "no dimensions".to_string(),
                        n => several(n, "dimension"),
                    };
                    let subscripts = several(given, "subscript");
                    let message =
                        format!("{name} has {has}, but {subscripts} {}", are_given(given));
                    let wrong = Fault::of_all(FindingKind::Dimensions, message).at(span);
                    return Err(if given > dims {
                        self.unpaired(cx, v, &[], wrong)
                    } else {
                        wrong
                    });
                }
                let mut read_at = Vec::with_capacity(own.len());
                for (dimension, (d, &n)) in own.iter().zip(subscripts).enumerate() {
                    read_at.push(self.subscript(cx, v, *d, n, read, &mut claimed)?);
                    before.extend(self.before.take().map(|b| (dimension, b)));
                }
                read_at
            }
        };
        // What an index is worked out from is not what a reduction is of.
        if read == Read::Through && cx.on.is_none() {
            self.note_here(own, subscripts, &read_at, span);
        }
        let mut indexes: Vec<Index> = cx.outer[..outer].to_vec();
        let mut stars: Vec<(usize, Star)> = Vec::new();
        for s in read_at {
            match s {
                Subscript::At(i) => indexes.push(i),
                Subscript::Star(star) => {
                    stars.push((indexes.len(), star));
                    indexes.push(Index::At(NONE));
                }
            }
        }
        if !stars.is_empty() {
            self.go_through(cx, v, &dims, &stars, read, &claimed, &mut indexes, span)?;
        }
        let access = self.flat.exprs.access(&indexes);
        for (dimension, before) in before {
            self.flat
                .exprs
                .set_before(access, outer + dimension, before);
        }
        Ok(access)
    }

    /// Notes a reference that is to an array where the equation is, for the reduction it
    /// is in to tell of ([`Lower::warn_of_one`]). An element that is named, or that a
    /// number is worked out for, is one that somebody chose.
    fn note_here(
        &mut self,
        own: &[Axis],
        subscripts: Option<&[NodeId]>,
        read_at: &[Subscript],
        span: Span,
    ) {
        let is_equations = |&(d, &n): &(&Axis, &NodeId)| match self.ast.node(n) {
            Node::Position(_) => true,
            Node::Name(s) => self.fixed(*d, n).is_none() && self.flat.dims.named(s).is_some(),
            _ => false,
        };
        let by_name = subscripts.is_none();
        let subscripts = own.iter().zip(subscripts.unwrap_or_default());
        let subscripts: Vec<Span> = subscripts
            .filter(is_equations)
            .map(|(_, &n)| self.ast.span(n))
            .collect();
        let is_here = |s: &Subscript| matches!(s, Subscript::At(_));
        if !subscripts.is_empty() || by_name && read_at.iter().any(is_here) {
            self.axes.inner.here.push(Here {
                span,
                subscripts,
                dimensions: own.len(),
            });
        }
    }

    /// Gives what a reference goes through its part of `indexes`: where
    /// one value belongs, that of the equation's element, and otherwise an axis
    /// of the reduction it is in. `claimed` are the equation's dimensions that
    /// the reference has named already.
    ///
    /// In the arguments of an array function that gives one value a star that goes
    /// with a dimension of the equation is where that is, of whichever dimension it
    /// is itself: at the equation's element, or for the one that the function goes
    /// along at an axis of the function's own ([`Lower::with_own_axis`]).
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a different thing, and a struct for them would have one use"
    )]
    pub fn go_through(
        &mut self,
        cx: &Context,
        v: VarId,
        dims: &[Axis],
        stars: &[(usize, Star)],
        read: Read,
        claimed: &[usize],
        indexes: &mut [Index],
        span: Span,
    ) -> Lowered<()> {
        let source: Vec<DimId> = stars.iter().map(|s| s.1.dim).collect();
        // What an array function gives is over each of its dimensions by itself.
        let pairs = self.pair_stars(cx, &source, claimed, self.flat.var(v).made);
        if read == Read::Each {
            return self.one_value(cx, v, dims, stars, &pairs, indexes, span);
        }
        // A range whose ends move has an axis of its own.
        let mut used: Vec<AxisId> = self.axes.inner.ranges.iter().map(|r| r.0).collect();
        let before = self.axes.inner.through.clone();
        let lined = self.axes.inner.lined;
        for ((i, star), pair) in stars.iter().zip(&pairs) {
            if let Some(j) = pair.filter(|_| lined) {
                let len = self.flat.dims.len(cx.active[j].dim);
                if star.range.is_some() && star.len != len {
                    return self.not_as_many(len, star.dim, star.len, span);
                }
                // Of an array that is over more a function would go along what the
                // equation has of it, and nothing would say so.
                if matches!(cx.active[j].at, Where::Axis(_)) && star.len != len {
                    return Err(self.not_one(cx, v, &[star.dim], span));
                }
                let by_name = self.by_name(star, cx.active[j].dim, true, span)?;
                indexes[*i] = self.star_at(cx, v, dims[*i], star, j, by_name, span)?;
                continue;
            }
            let (a, map) = match self.partner(star, &mut used) {
                Some(found) => found,
                None => (self.go_along(star, &mut used, span)?, star.map),
            };
            indexes[*i] = map.map_or(Index::Axis(a), |m| Index::Map(a, m));
        }
        // An axis of its own beside one of the same dimension that it left
        // alone: every pair of the two would be taken, which nobody said.
        for a in used.iter().filter(|a| !before.contains(a)) {
            let here = self.axes[*a];
            let there = before.iter().filter(|b| !used.contains(b));
            let mut there = there.filter(|b| self.axes[**b].dim == here.dim);
            if let Some(&other) = there.next() {
                return self.not_as_many(self.axes[other].len, here.dim, here.len, span);
            }
        }
        Ok(())
    }

    /// Says that a part of a dimension is gone through beside something of more or
    /// fewer elements.
    fn not_as_many<T>(&self, other: u32, dim: DimId, len: u32, span: Span) -> Lowered<T> {
        let message = format!(
            "these are gone through together, and are {other} elements of '{}' and {len}: give each as many",
            self.names.str(self.flat.dims.name(dim)),
        );
        fault(FindingKind::Dimensions, span, message)
    }

    /// The axis of the requests that a priority's dimension goes with, though it
    /// is another dimension: one that has the same elements in another order, or
    /// is mapped, and then where each request's priority is on the variable.
    fn partner(&mut self, star: &Star, used: &mut Vec<AxisId>) -> Option<(AxisId, Option<MapId>)> {
        let over = Axis {
            dim: star.dim,
            len: star.len,
        };
        let is_one = |a: &AxisId| !used.contains(a) && self.axes[*a] == over;
        if self.axes.inner.partners == 0
            || star.range.is_some()
            || self.axes.inner.through.iter().any(is_one)
        {
            return None;
        }
        for a in bits(self.axes.inner.partners).filter(|a| !used.contains(a)) {
            let dims = &mut self.flat.dims;
            let dim = self.axes[a].dim;
            if dims.pair(&[star.dim], &[dim], Pairing::Full)[0].is_none() {
                continue;
            }
            let Some(m) = dims.read(star.dim, dim, dim, &self.names) else {
                continue;
            };
            let on_star = dims.map(m).to_vec();
            if on_star.contains(&NONE) {
                continue;
            }
            let on_own: Vec<u32> = match star.map {
                Some(own) => on_star
                    .iter()
                    .map(|&at| dims.map(own)[at as usize])
                    .collect(),
                None => on_star,
            };
            used.push(a);
            return Some((a, Some(dims.intern(on_own))));
        }
        None
    }

    /// A reference without subscripts: each dimension that goes with one of the
    /// equation's is where that is.
    fn whole_reference(
        &mut self,
        cx: &Context,
        v: VarId,
        own: &[Axis],
        pairing: Pairing,
        span: Span,
    ) -> Lowered<Vec<Subscript>> {
        let source: Vec<DimId> = own.iter().map(|d| d.dim).collect();
        let pairs = self.flat.dims.pair(&source, &active_dims(cx), pairing);
        let mut out = Vec::with_capacity(own.len());
        for (d, pair) in own.iter().zip(pairs) {
            out.push(match pair {
                Some(j) => {
                    let a = cx.active[j];
                    let map = self.flat.dims.read(d.dim, a.dim, a.dim, &self.names);
                    Subscript::At(self.index_on(cx, a, map, *d, v, false, span)?)
                }
                None => Subscript::Star(Star::all(*d)),
            });
        }
        Ok(out)
    }

    /// The index that a dimension of the equation gives on `d`, by the element
    /// that each of its positions reads there. One that reads none is a fault,
    /// unless it `may_miss`: then it reads as not a number.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a different thing, and a struct for them would have one use"
    )]
    fn index_on(
        &mut self,
        cx: &Context,
        a: Active,
        map: Option<MapId>,
        d: Axis,
        v: VarId,
        may_miss: bool,
        span: Span,
    ) -> Lowered<Index> {
        let positions = map.map(|m| self.flat.dims.map(m));
        let missing = match (positions, a.at) {
            (None, Where::Element(e)) => Some(e),
            (None, Where::Axis(_)) => Some(0),
            (Some(on), Where::Element(e)) => (on[e as usize] == NONE).then_some(e),
            (Some(on), Where::Axis(_)) => on.iter().position(|&p| p == NONE).map(|e| e as u32),
        };
        if let Some(e) = missing.filter(|_| !may_miss) {
            let element = self.flat.dims.element_name(a.dim, e, &self.names);
            let dim = self.names.str(self.flat.dims.name(a.dim));
            let message = format!(
                "{} has no element for '{element}' of the equation's dimension '{dim}'",
                self.name_in(cx.scope, v)
            );
            let wrong = Fault::of_all(FindingKind::Dimensions, message).at(span);
            return Err(self.unpaired(cx, v, &[d.dim], wrong));
        }
        let (Some(m), Some(positions)) = (map, positions) else {
            return Ok(Index::At(NONE));
        };
        Ok(match a.at {
            Where::Element(e) => Index::At(positions[e as usize]),
            Where::Axis(axis) => {
                let straight = positions.iter().enumerate().all(|(i, &p)| i as u32 == p)
                    && positions.len() as u32 <= d.len;
                if straight {
                    Index::Axis(axis)
                } else {
                    Index::Map(axis, m)
                }
            }
        })
    }

    /// What is wrong with a reference to a variable whose dimensions `without`
    /// the equation has no element of, or that has more subscripts than
    /// dimensions if there are none.
    fn unpaired(&self, cx: &Context, v: VarId, without: &[DimId], wrong: Box<Fault>) -> Box<Fault> {
        if self.flat.var(v).made {
            return wrong;
        }
        let name = |&d: &DimId| self.names.str(self.flat.dims.name(d)).to_string();
        wrong.of(Misread::Unpaired {
            variable: self.name_in(cx.scope, v).trim_matches('\'').to_string(),
            dimensions: without.iter().map(name).collect(),
        })
    }

    /// One subscript of a reference to `v`, on its dimension `d`. `claimed` are
    /// the equation's dimensions that other subscripts of the reference have
    /// named.
    fn subscript(
        &mut self,
        cx: &Context,
        v: VarId,
        d: Axis,
        n: NodeId,
        read: Read,
        claimed: &mut Vec<usize>,
    ) -> Lowered<Subscript> {
        let span = self.ast.span(n);
        let node = self.ast.node(n);
        match node {
            Node::Star => return Ok(Subscript::Star(Star::all(d))),
            Node::StarOf(part) => return self.star_of(part, d, span),
            Node::Range(from, to) => return self.range(cx, d, from, to, read, span),
            Node::Position(n) => {
                // The equation's own nth dimension (XMILE 1.0 section 3.7.1.1),
                // where that has an element for each of the variable's.
                if let Some(&a) = cx.active.get((n as usize).wrapping_sub(1))
                    && let Some(map) = self.flat.dims.read(d.dim, a.dim, a.dim, &self.names)
                    && !self.flat.dims.map(map).contains(&NONE)
                {
                    return Ok(Subscript::At(self.index_on(
                        cx,
                        a,
                        Some(map),
                        d,
                        v,
                        false,
                        span,
                    )?));
                }
                // One value can be read by its position on the variable's own
                // dimension. What goes through an array has no use for one, and
                // may well mean all of the dimension.
                if read != Read::Each {
                    let own = self.names.str(self.flat.dims.name(d.dim));
                    let message = format!(
                        "@{n} is the equation's dimension of that place, and it has none that goes with '{own}'"
                    );
                    return fault(FindingKind::Dimensions, span, message);
                }
                return Ok(Subscript::At(Index::At(on_dimension(
                    n.wrapping_sub(1),
                    d,
                    span,
                )?)));
            }
            Node::Number(_) | Node::Name(_) => {
                if let Some(at) = self.fixed(d, n) {
                    return Ok(Subscript::At(Index::At(on_dimension(at, d, span)?)));
                }
            }
            _ => {}
        }
        if let Node::Name(s) = node
            && let Some(spelled) = self.flat.dims.named(s)
        {
            return self.dimension_subscript(cx, v, d, (s, spelled), read, claimed, span);
        }
        let x = self.in_subscript(cx, d.dim, n, read)?;
        Ok(Subscript::At(self.computed(x, d)))
    }

    /// Which of the equation's dimensions a subscript names by `spelled`: its own of
    /// that name, else one that goes with it, sooner one that no other subscript of
    /// the reference has `claimed`. In `x[D,D]` the first is the row and the second the
    /// column.
    pub fn named_by(&self, cx: &Context, spelled: DimId, claimed: &[usize]) -> Option<usize> {
        let active = active_dims(cx);
        let free = |i: &usize| !claimed.contains(i);
        let exact = (0..active.len())
            .filter(free)
            .find(|&i| active[i] == spelled);
        let pair = |among: Vec<usize>| {
            let dims: Vec<DimId> = among.iter().map(|&i| active[i]).collect();
            self.flat.dims.pair(&[spelled], &dims, Pairing::Direct)[0].map(|i| among[i])
        };
        exact
            .or_else(|| pair((0..active.len()).filter(free).collect()))
            .or_else(|| pair((0..active.len()).collect()))
    }

    /// A dimension named for a subscript: where the equation is along it, or
    /// all of it.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a different thing, and a struct for them would have one use"
    )]
    fn dimension_subscript(
        &mut self,
        cx: &Context,
        v: VarId,
        d: Axis,
        (name, spelled): (Sym, DimId),
        read: Read,
        claimed: &mut Vec<usize>,
        span: Span,
    ) -> Lowered<Subscript> {
        let found = self.named_by(cx, spelled, claimed);
        if read == Read::Elements && found.is_none() {
            if spelled == d.dim {
                return Ok(Subscript::Star(Star::all(d)));
            }
            // The elements of the dimension it names, in that one's order. That
            // the numbers of a sort or a rank then count along that part, and
            // not along all of the dimension, is unverified: every run checked
            // in (test/test-models/tests/vector_order) is over a whole one.
            let map = self.flat.dims.read(d.dim, spelled, spelled, &self.names);
            let Some(map) = map.filter(|&m| !self.flat.dims.map(m).contains(&NONE)) else {
                return not_a_part(
                    self.names.str(name),
                    self.names.str(self.flat.dims.name(d.dim)),
                    span,
                );
            };
            let len = self.flat.dims.len(spelled);
            return Ok(Subscript::Star(Star {
                dim: spelled,
                len,
                map: Some(map),
                range: None,
            }));
        }
        if let Some(j) = found {
            claimed.push(j);
            let a = cx.active[j];
            let map = self.flat.dims.read(d.dim, spelled, a.dim, &self.names);
            return Ok(Subscript::At(self.index_on(cx, a, map, d, v, false, span)?));
        }
        let mut wrong = not_over(self.names.str(name), span);
        // What goes along an array can go along that one, by a star.
        if let Err(wrong) = &mut wrong
            && read == Read::Through
            && self.star_of(name, d, span).is_ok()
        {
            let part = if spelled == d.dim {
                String::new()
            } else {
                format!(":{}", self.names.str(name))
            };
            wrong.message += &format!(": write '*{part}' for all of its elements");
        }
        wrong
    }

    /// `*:Part`: the elements of another dimension that `d` has all of.
    fn star_of(&mut self, part: Sym, d: Axis, span: Span) -> Lowered<Subscript> {
        let Some(dim) = self.flat.dims.named(part) else {
            let message = format!("there is no dimension named '{}'", self.names.str(part));
            return fault(FindingKind::UnknownDimension, span, message);
        };
        if dim == d.dim {
            return Ok(Subscript::Star(Star::all(d)));
        }
        let len = self.flat.dims.len(dim);
        // One of numbered elements is the first of them, whether or not it is
        // declared to be a part.
        let numbered = self.flat.dims.is_numbered(dim) && len <= d.len;
        let map = self
            .flat
            .dims
            .within(dim, d.dim)
            .or_else(|| numbered.then(|| self.flat.dims.intern((0..len).collect())));
        match map {
            Some(m) => Ok(Subscript::Star(Star {
                dim,
                len,
                map: Some(m),
                range: None,
            })),
            None => not_a_part(
                self.names.str(part),
                self.names.str(self.flat.dims.name(d.dim)),
                span,
            ),
        }
    }

    fn range(
        &mut self,
        cx: &Context,
        d: Axis,
        from: NodeId,
        to: NodeId,
        read: Read,
        span: Span,
    ) -> Lowered<Subscript> {
        let (Some(from), Some(to)) = (self.fixed(d, from), self.fixed(d, to)) else {
            return self.moving_range(cx, d, [from, to], read, span);
        };
        if from > to || to >= d.len {
            return fault(
                FindingKind::Subscript,
                span,
                "this range is outside the dimension",
            );
        }
        let map = self.flat.dims.intern((from..=to).collect());
        Ok(Subscript::Star(Star {
            dim: d.dim,
            len: to + 1 - from,
            map: Some(map),
            range: Some((from, to + 1)),
        }))
    }

    /// A range whose ends are worked out: all of the dimension, of which the
    /// reduction takes what is between them ([`Lower::reduction`]).
    fn moving_range(
        &mut self,
        cx: &Context,
        d: Axis,
        ends: [NodeId; 2],
        read: Read,
        span: Span,
    ) -> Lowered<Subscript> {
        if !cx.alone {
            return fault(
                FindingKind::Unsupported,
                span,
                "a range whose ends change as the model runs is for SUM and its like, of one array by itself: give what it is in a variable of its own",
            );
        }
        let mut bounds = [0; 2];
        for (bound, n) in bounds.iter_mut().zip(ends) {
            *bound = match self.ast.node(n) {
                Node::Name(_) if let Some(at) = self.fixed(d, n) => {
                    self.flat.exprs.number(f64::from(at) + 1.0)
                }
                _ => self.in_subscript(cx, d.dim, n, read)?,
            };
            let each = self
                .axes
                .inner
                .through
                .iter()
                .fold(0, |set, &a| set | 1 << a);
            if self.flat.exprs.axes(*bound) & each != 0 {
                return fault(
                    FindingKind::Dimensions,
                    span,
                    "an end of a range is one number, and this is one for each of several elements",
                );
            }
        }
        let a = self.axis(d, span)?;
        self.axes.inner.through.push(a);
        self.axes.inner.ranges.push((a, bounds));
        Ok(Subscript::At(Index::Axis(a)))
    }

    /// An index that an expression gives: worked out now where only the
    /// equation's element decides it.
    fn computed(&mut self, x: ExprId, d: Axis) -> Index {
        // As the machine does it as the model runs (`Code::Place`).
        let position = |v: f64| {
            let at = v.floor();
            if at >= 1.0 && at <= f64::from(d.len) {
                (at as u32 - 1, false)
            } else {
                (NONE, at < 1.0)
            }
        };
        let axes = self.flat.exprs.axes(x);
        if axes.count_ones() <= 1 {
            let axis = axes.checked_ilog2().map(|a| a as AxisId);
            let len = axis.map_or(1, |a| self.axes[a].len);
            let at = |i| {
                let along = |a| (Some(a) == axis).then_some(i);
                let value = self.flat.exprs.value_at(x, &self.flat.dims, &along);
                value.map(position)
            };
            let known = (0..len).map(at).collect::<Option<Vec<(u32, bool)>>>();
            if let Some(known) = known {
                let (known, before): (Vec<u32>, Vec<bool>) = known.into_iter().unzip();
                let Some(a) = axis else {
                    self.before = (known[0] == NONE).then_some(before[0]);
                    return Index::At(known[0]);
                };
                let map = self.flat.dims.intern_worked_out(known, before);
                return Index::Map(a, map);
            }
        }
        Index::Computed(x)
    }

    /// The position, from 0 on, that a subscript written as a number or as an
    /// element's name is. It may be past the end, and 0 and less are the first.
    pub fn fixed(&self, d: Axis, n: NodeId) -> Option<u32> {
        match self.ast.node(n) {
            Node::Number(v) => {
                Some((v as i64).saturating_sub(1).clamp(0, i64::from(NONE) - 1) as u32)
            }
            Node::Name(s) => self
                .flat
                .dims
                .position(d.dim, s, &self.names)
                .or_else(|| self.flat.dims.qualified(self.names.str(s), &self.names)),
            _ => None,
        }
    }

    /// Which dimension of the equation each that a reference goes through lines up
    /// with: of those that its other subscripts have not named, if those will do or if
    /// it is to be `apart` from them. In `x[D,*]` over `D` twice the star is the
    /// second.
    pub fn pair_stars(
        &self,
        cx: &Context,
        source: &[DimId],
        claimed: &[usize],
        apart: bool,
    ) -> Vec<Option<usize>> {
        let active = active_dims(cx);
        let pair = |among: Vec<usize>| -> Vec<Option<usize>> {
            let dims: Vec<DimId> = among.iter().map(|&j| active[j]).collect();
            let pairs = self.flat.dims.pair(source, &dims, Pairing::Full);
            pairs.into_iter().map(|p| p.map(|i| among[i])).collect()
        };
        let pairs = pair((0..active.len()).filter(|j| !claimed.contains(j)).collect());
        if pairs.contains(&None) && !apart {
            return pair((0..active.len()).collect());
        }
        pairs
    }

    /// Puts what a reference goes through where the equation is, for one value. The
    /// `pairs` are those of [`Lower::pair_stars`].
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a different thing, and a struct for them would have one use"
    )]
    fn one_value(
        &mut self,
        cx: &Context,
        v: VarId,
        dims: &[Axis],
        stars: &[(usize, Star)],
        pairs: &[Option<usize>],
        indexes: &mut [Index],
        span: Span,
    ) -> Lowered<()> {
        for (k, ((i, star), pair)) in stars.iter().zip(pairs).enumerate() {
            // A range of another dimension is lined up by position, cut short or
            // missing at the end where it does not match (XMILE 1.0 section
            // 3.7.1.2).
            let by_position = star.range.is_some() && stars.len() == cx.active.len();
            let Some(j) = pair.or(by_position.then_some(k)) else {
                let without = stars.iter().zip(pairs).filter(|(_, p)| p.is_none());
                let without: Vec<DimId> = without.map(|((_, s), _)| s.dim).collect();
                return Err(self.not_one(cx, v, &without, span));
            };
            let by_name = self.by_name(star, cx.active[j].dim, pair.is_some(), span)?;
            indexes[*i] = self.star_at(cx, v, dims[*i], star, j, by_name, span)?;
        }
        Ok(())
    }

    /// Whether what a reference goes through is read by the names of the dimension
    /// that the equation is `over` there: where the two are `related`, and where a
    /// range has just its elements. A range that has others at the same places could
    /// be read by the names or by the order, and is refused: `a[d1:d2]` for `d2` and
    /// `d3` is `a[d2]` and nothing by the one, and `a[d1]` and `a[d2]` by the other.
    fn by_name(&mut self, star: &Star, over: DimId, related: bool, span: Span) -> Lowered<bool> {
        let dims = &mut self.flat.dims;
        let len = dims.len(over);
        let Some((start, end)) = star.range else {
            return Ok(related);
        };
        // Beside one that is longer, and that is related to all of the array's
        // dimension, only the names can be meant.
        if dims.is_numbered(over) || related && len != star.len {
            return Ok(related);
        }
        let Some(named) = dims.read(star.dim, over, over, &self.names) else {
            return Ok(related);
        };
        let named = dims.map(named);
        if len == star.len && named.iter().all(|at| (start..end).contains(at)) {
            return Ok(true);
        }
        if (start..).zip(named).all(|(at, &n)| n == NONE || n == at) {
            return Ok(related);
        }
        let over = self.names.str(self.flat.dims.name(over));
        let message = format!(
            "this range has other elements by the names of '{over}' than by their order: name '{over}' as the subscript for its names, or give each element an equation of its own"
        );
        fault(FindingKind::Dimensions, span, message)
    }

    /// Says that a reference goes through dimensions that no one element is of.
    fn not_one(&self, cx: &Context, v: VarId, without: &[DimId], span: Span) -> Box<Fault> {
        let over = without.iter().map(|&d| self.flat.dims.name(d));
        let over: Vec<String> = over.map(|n| format!("'{}'", self.names.str(n))).collect();
        let message = format!(
            "{} is an array over {} where one value belongs",
            self.name_in(cx.scope, v),
            listed(&over)
        );
        let wrong = Fault::of_all(FindingKind::Dimensions, message).at(span);
        self.unpaired(cx, v, without, wrong)
    }

    /// The index on `d` of what a reference goes through where the equation is along
    /// its `j`th dimension, `by_name` or by the order.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a different thing, and a struct for them would have one use"
    )]
    fn star_at(
        &mut self,
        cx: &Context,
        v: VarId,
        d: Axis,
        star: &Star,
        j: usize,
        by_name: bool,
        span: Span,
    ) -> Lowered<Index> {
        let a = cx.active[j];
        let dims = &mut self.flat.dims;
        let map = match star.range {
            // The equation's element by its name, where the range has it, else by
            // its position in the range.
            Some((start, end)) => {
                let named = by_name.then(|| dims.read(d.dim, a.dim, a.dim, &self.names));
                let inside = |at: u32| if (start..end).contains(&at) { at } else { NONE };
                Some(match named.flatten() {
                    Some(m) => dims.map(m).iter().map(|&at| inside(at)).collect(),
                    None => (start..start + dims.len(a.dim)).map(inside).collect(),
                })
            }
            None => dims.read(star.dim, a.dim, a.dim, &self.names).map(|m| {
                let on_star = dims.map(m);
                let Some(own) = star.map else {
                    return on_star.to_vec();
                };
                let own = dims.map(own);
                let on_own = |&at: &u32| own.get(at as usize).copied().unwrap_or(NONE);
                on_star.iter().map(on_own).collect::<Vec<u32>>()
            }),
        };
        let map = map.map(|m| dims.intern(m));
        self.index_on(cx, a, map, d, v, star.range.is_some(), span)
    }

    /// The axis of the reduction that one dimension a reference goes through is
    /// along: one that an earlier reference opened for the same dimension, or a
    /// new one. Two dimensions are two, though they be of one length: what an
    /// equation means is not to change with a length. `used` are the axes of
    /// the reference's other dimensions.
    pub fn go_along(&mut self, star: &Star, used: &mut Vec<AxisId>, span: Span) -> Lowered<AxisId> {
        let over = Axis {
            dim: star.dim,
            len: star.len,
        };
        let open = self
            .axes
            .inner
            .through
            .iter()
            .copied()
            .find(|a| !used.contains(a) && self.axes[*a] == over);
        let a = match open {
            Some(a) => a,
            None => {
                let a = self.axis(over, span)?;
                self.axes.inner.through.push(a);
                a
            }
        };
        used.push(a);
        Ok(a)
    }

    /// An axis to use until it is given back: one that was, or a new one.
    pub fn axis(&mut self, axis: Axis, span: Span) -> Lowered<AxisId> {
        let free = |a: &usize| self.axes.taken >> a & 1 == 0 && self.axes.all[*a] == axis;
        let a = match (0..self.axes.all.len()).find(free) {
            Some(a) => a,
            None => return self.new_axis(axis, span),
        };
        self.axes.taken |= 1 << a;
        Ok(a as AxisId)
    }

    /// A new axis, which comes after all there are.
    pub fn new_axis(&mut self, axis: Axis, span: Span) -> Lowered<AxisId> {
        if self.axes.all.len() + 1 >= AXES {
            return fault(FindingKind::Unsupported, span, too_many_axes());
        }
        self.axes.all.push(axis);
        let a = self.axes.all.len() - 1;
        self.axes.taken |= 1 << a;
        Ok(a as AxisId)
    }

    /// Gives back the axes of a reduction or an array function that is made.
    pub fn give_back(&mut self, axes: AxisSet) {
        self.axes.taken &= !axes;
    }

    /// Lowers under a reduction or an array function of its own, and gives what
    /// that goes through. Its axes are in use until it is made and they are
    /// given back.
    pub fn under(
        &mut self,
        lower: impl FnOnce(&mut Self) -> Lowered<ExprId>,
    ) -> Lowered<(ExprId, Inner)> {
        let around = std::mem::take(&mut self.axes.inner);
        let x = lower(self);
        let inner = std::mem::replace(&mut self.axes.inner, around);
        Ok((x?, inner))
    }
}

/// The dimensions an equation is over.
fn active_dims(cx: &Context) -> Vec<DimId> {
    cx.active.iter().map(|a| a.dim).collect()
}

/// `at`, if the dimension goes that far.
fn on_dimension(at: u32, d: Axis, span: Span) -> Lowered<u32> {
    if at < d.len {
        Ok(at)
    } else {
        fault(
            FindingKind::Subscript,
            span,
            format!("the dimension has {} elements", d.len),
        )
    }
}

/// What is said of a dimension's name where the equation is not at any position
/// along it.
pub fn not_over<T>(dim: &str, span: Span) -> Lowered<T> {
    fault(
        FindingKind::Dimensions,
        span,
        format!("the equation is not over the dimension '{dim}'"),
    )
}

fn not_a_part<T>(part: &str, whole: &str, span: Span) -> Lowered<T> {
    fault(
        FindingKind::Dimensions,
        span,
        format!("'{part}' is not a part of the dimension '{whole}'"),
    )
}
