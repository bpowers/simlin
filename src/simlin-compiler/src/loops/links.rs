// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Every causal link between places in a program's memory, and how each is
//! scored.
//!
//! A link is found from what the equations read, never from names. Variables
//! are grouped first, and only links between places that feed each other are
//! laid out, so an array that feeds no loop costs nothing.

use std::collections::{BTreeMap, BTreeSet};

use super::conveyors::{self, Conveyors, Unscored};
use super::split::{Role, Terms};
use crate::belt;
use crate::dims::NONE;
use crate::emit::Again;
use crate::ir::{
    AXES, Access, ArrayFunction, AxisId, AxisSet, Binary, ExprId, Index, Op, Reducer, VarId, bits,
    points,
};
use crate::lower::{Class, Equation, Flat, set_of};
use crate::order::groups;
use crate::program::{Code, Instruction, Program};

/// One place read by the equation of another.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Link {
    pub from: u32,
    pub to: u32,
    /// How much of a change of `from` is a change of `to`, where the equation
    /// adds its sources up; of a change of its terms, where it adds up more than
    /// sources.
    pub weight: f64,
    /// Which of the values that the equation's instructions give are to be
    /// looked at: a range of `Links::points`, of one but for terms.
    pub points: (u32, u32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    /// The target adds up its sources, each times its link's weight.
    Sum,
    /// The target is a stock and its source its net flow.
    Stock,
    /// The same of a conveyor. One that is full takes in what it lets go, but for
    /// rounding, which is no change ([`super::score::MOVES`]).
    Belt,
    /// The target is its source one step ago, or as long ago as the place this
    /// far past the target holds.
    Lag(Option<u32>),
    /// The target's equation is worked out with the sources moved. It is this
    /// one of `Links::again`.
    Run(u32),
    /// The target adds up terms, whose equation is worked out with the sources
    /// moved.
    Terms(u32),
    /// There is a link and no rule for its score ([`super::conveyors`]). Its weight is
    /// its sign, or no number where it has none.
    Unscored(Unscored),
}

/// Links scored together. Where an equation is worked out, no value of it reads
/// two of the sources, so doing it once answers for all.
#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub how: How,
    /// A range of `Links::links`, in the order of their sources.
    pub links: (u32, u32),
}

#[derive(Default)]
pub struct Links {
    pub links: Vec<Link>,
    pub moves: Vec<Move>,
    pub points: Vec<u32>,
    /// The equations that are worked out again ([`Found::again`]).
    pub equations: Vec<Vec<u32>>,
    /// For each place of a row, the group of places that feed each other it is
    /// in, or [`NONE`].
    pub group: Vec<u32>,
    /// About how many numbers it takes to score every link at one row.
    pub work: u64,
    /// Whether some equation was left out: there were more links than `MOST`,
    /// or it would take more than `HARD` to score them.
    pub cut: bool,
}

/// How many links are laid out. Two thousand elements that can each read any of
/// two thousand reach it.
const MOST: u64 = 4_000_000;
/// How much work one row may be. A sort of six thousand elements, run again for
/// each of them, reaches it.
const HARD: u64 = 40_000_000;

/// One element read by one, before they are links: `point` is which of the
/// values its equation gives reads it.
#[derive(Clone, Copy)]
struct Pair {
    from: u32,
    to: u32,
    point: u32,
    weight: f64,
    /// Whether it is a link that is wanted, and not only something else that
    /// changes when `from` does.
    wanted: bool,
}

/// A read of a variable by an equation.
#[derive(Clone, Copy)]
struct Read {
    of: VarId,
    access: Access,
    weight: f64,
    /// The axes of the equation along which every element it gives depends on
    /// every element read.
    across: AxisSet,
    /// Whether any element of the variable can be the one read, whatever the
    /// access says.
    any: bool,
}

/// The group of nodes that all reach each other each node is in, [`NONE`] for a
/// node in none.
pub fn grouped(n: usize, edges: impl Iterator<Item = (u32, u32)> + Clone) -> Vec<u32> {
    let out = By::new(n, edges.clone());
    let to: Vec<u32> = {
        let all: Vec<u32> = edges.map(|e| e.1).collect();
        out.list.iter().map(|&e| all[e as usize]).collect()
    };
    let mut group = vec![NONE; n];
    let mut next = 0;
    let roots = (0..n as u32).filter(|&v| !out.range(v).is_empty());
    for g in groups(n, roots, |v| out.range(v), &to) {
        if g.len() > 1 {
            g.iter().for_each(|&v| group[v as usize] = next);
            next += 1;
        }
    }
    group
}

/// Numbered pairs by the first of each.
pub struct By {
    at: Vec<u32>,
    list: Vec<u32>,
}

impl By {
    pub fn new(n: usize, pairs: impl Iterator<Item = (u32, u32)> + Clone) -> By {
        let mut at = vec![0u32; n + 2];
        pairs.clone().for_each(|(v, _)| at[v as usize + 2] += 1);
        (0..n + 1).for_each(|i| at[i + 1] += at[i]);
        let mut list = vec![0; at[n + 1] as usize];
        for (number, (v, _)) in pairs.enumerate() {
            list[at[v as usize + 1] as usize] = number as u32;
            at[v as usize + 1] += 1;
        }
        By { at, list }
    }

    fn range(&self, v: u32) -> std::ops::Range<usize> {
        self.at[v as usize] as usize..self.at[v as usize + 1] as usize
    }

    /// The numbers of the pairs that begin with one.
    pub fn of(&self, v: u32) -> &[u32] {
        &self.list[self.range(v)]
    }
}

/// The variables that can be on a loop: those in a group that feed each other.
/// `changes` says whether a computed value can from step to step.
pub fn on_loops(flat: &Flat, conveyors: &Conveyors, changes: &dyn Fn(VarId) -> bool) -> Vec<bool> {
    let moves = |v: VarId| match flat.var(v).class {
        Class::Value => changes(v),
        Class::Stock | Class::Previous | Class::Delayed => true,
        _ => false,
    };
    let mut edges = Vec::new();
    for v in (0..flat.vars.len() as u32).map(VarId).filter(|&v| moves(v)) {
        for e in flat.equations(flat.var(v).equations) {
            conveyors.reads(flat, e.x, &mut |r| {
                if moves(r) {
                    edges.push((r.0, v.0));
                }
            });
        }
    }
    conveyors.links(flat, &mut |from, to| edges.push((from.0, to.0)));
    let group = grouped(flat.vars.len(), edges.iter().copied());
    group.iter().map(|&g| g != NONE).collect()
}

/// Every variable that has a value, whether or not it changes as the model
/// runs.
pub fn all_values(flat: &Flat) -> Vec<bool> {
    let has_value = |c| {
        matches!(
            c,
            Class::Value | Class::Stock | Class::Previous | Class::Delayed
        )
    };
    flat.vars.iter().map(|var| has_value(var.class)).collect()
}

/// The equations that are worked out again to score links, in the order that
/// [`How`] has them, and the links themselves, found before those equations have
/// instructions.
pub struct Found {
    /// Indexes into `Flat::equations`: each equation last, after those of its
    /// [parts](Role::Part) in order.
    pub again: Vec<Vec<u32>>,
    families: Vec<(How, Vec<Pair>)>,
    group: Vec<u32>,
    cut: bool,
}

/// What links are found in: a flat project and what made each of its variables.
#[derive(Clone, Copy)]
pub struct Within<'a> {
    pub flat: &'a Flat,
    /// A program that has a place for each variable that `on` holds.
    pub p: &'a Program,
    pub roles: &'a [Role],
    pub conveyors: &'a Conveyors,
    pub on: &'a [bool],
}

/// The links between the variables that `on` holds: all of them, or only those a
/// loop can use. `plan` are the equations that give those values.
pub fn find(within: Within, plan: impl Iterator<Item = u32>, terms: &[Terms], all: bool) -> Found {
    let Within {
        flat,
        p,
        roles,
        conveyors,
        on,
    } = within;
    let mut f = Finder {
        flat,
        p,
        roles,
        conveyors,
        on,
        again: Vec::new(),
        families: Vec::new(),
        laid_out: 0,
        cut: false,
    };
    // The places whose equations are sums of terms.
    let mut summed = vec![false; p.next as usize];
    for t in terms {
        let (equation, terms) = (
            &flat.equations[t.of as usize],
            &flat.equations[t.terms as usize],
        );
        let own = p.slots[equation.var.0 as usize].at;
        let given = |point| match flat.element(equation, point) {
            NONE => NONE,
            element => own + element,
        };
        let to: Vec<u32> = (0..equation.points()).map(given).collect();
        let places = to.iter().filter(|&&to| to != NONE);
        places.for_each(|&to| summed[to as usize] = true);
        let mut reads = reads(flat, terms);
        reads.iter_mut().for_each(|r| r.weight = t.weight);
        let to = |point: u32| to[(point / t.each.max(1)) as usize];
        f.equation(terms, How::Terms(0), Some(t.terms), reads, &to);
    }
    for e in plan {
        let equation = &flat.equations[e as usize];
        let v = equation.var.0 as usize;
        let own = p.slots[v].at;
        let to = |point: u32| match flat.element(equation, point) {
            NONE => NONE,
            element => own + element,
        };
        let done = |point| to(point) == NONE || summed[to(point) as usize];
        // A part is no node: what it reads is read by the equation it is of.
        let is_node = on[v] && roles[v] != Role::Part;
        if !is_node || conveyors.is_content(equation.var) || (0..equation.points()).all(done) {
            continue;
        }
        if let Op::Belt(..) = flat.exprs.op(equation.x) {
            f.belt(equation, &to);
            continue;
        }
        let mut added = Vec::new();
        let is_net = roles[v] == Role::Net;
        if sum(flat, equation, equation.x, 1.0, is_net, &mut added)
            && !added.iter().any(|r| f.is_part(r))
        {
            f.equation(equation, How::Sum, None, added, &to);
        } else {
            f.equation(equation, How::Run(0), Some(e), reads(flat, equation), &to);
        }
    }
    for (v, var) in flat.vars.iter().enumerate().filter(|(v, _)| on[*v]) {
        let own = p.slots[v].at;
        let how = match var.class {
            Class::Stock => How::Stock,
            Class::Previous => How::Lag(None),
            Class::Delayed => How::Lag(Some(p.slots[var.tables.0 as usize].at - own)),
            _ => continue,
        };
        for equation in flat.equations(var.equations) {
            let to = |point| own + flat.element(equation, point);
            f.equation(equation, how, None, reads(flat, equation), &to);
        }
    }

    for equation in conveyors.contents.iter().filter(|e| on[e.var.0 as usize]) {
        let own = p.slots[equation.var.0 as usize].at;
        f.equation(equation, How::Belt, None, reads(flat, equation), &|point| {
            own + point
        });
    }

    let ends = f.families.iter().flat_map(|(_, pairs)| pairs);
    let group = grouped(p.next as usize, ends.map(|l| (l.from, l.to)));
    if !all {
        for (_, pairs) in &mut f.families {
            for l in pairs.iter_mut() {
                let (from, to) = (group[l.from as usize], group[l.to as usize]);
                l.wanted = from != NONE && from == to && l.from != l.to;
            }
            let mut some = pairs.chunk_by(|a, b| a.from == b.from);
            let wanted: Vec<Pair> = some
                .by_ref()
                .filter(|of_one| of_one.iter().any(|l| l.wanted))
                .flatten()
                .copied()
                .collect();
            *pairs = wanted;
        }
    }
    f.families.retain(|f| !f.1.is_empty());
    // Only what is left has to be worked out.
    let mut again: Vec<Vec<u32>> = Vec::new();
    for (how, _) in &mut f.families {
        if let How::Run(e) | How::Terms(e) = how {
            let equations = &f.again[*e as usize];
            if again.last() != Some(equations) {
                again.push(equations.clone());
            }
            *e = again.len() as u32 - 1;
        }
    }
    Found {
        again,
        families: f.families,
        group,
        cut: f.cut,
    }
}

struct Finder<'a> {
    flat: &'a Flat,
    p: &'a Program,
    roles: &'a [Role],
    conveyors: &'a Conveyors,
    on: &'a [bool],
    again: Vec<Vec<u32>>,
    families: Vec<(How, Vec<Pair>)>,
    laid_out: u64,
    cut: bool,
}

/// A [part](Role::Part) of an equation.
struct Part {
    /// Its own equation, an index into `Flat::equations`.
    equation: u32,
    /// Each of its elements with each point of the whole that depends on it, in
    /// order.
    wanted: Vec<(u32, u32)>,
}

impl Part {
    /// The points of the whole that depend on an element.
    fn wanted(&self, element: u32) -> impl Iterator<Item = u32> + '_ {
        let first = self.wanted.partition_point(|w| w.0 < element);
        let same = self.wanted[first..].iter();
        same.take_while(move |w| w.0 == element).map(|w| w.1)
    }
}

impl<'a> Finder<'a> {
    fn is_part(&self, read: &Read) -> bool {
        self.roles[read.of.0 as usize] == Role::Part
    }

    /// The parts of an equation that can be on a loop, each before those that it
    /// has itself, given what the equation reads. What they read is added to that,
    /// with the number of the one that does, from one on. It counts for as much as
    /// they do, which is the same for all: an equation with parts is no plain sum.
    fn parts(&self, equation: &'a Equation, all: &mut Vec<(usize, Read)>) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        // A part is made after those that it has, so whatever reads the last of
        // them is known.
        let mut open: BTreeMap<VarId, Vec<(u32, u32)>> = BTreeMap::new();
        let mut seen = 0;
        loop {
            let is_open = |r: &Read| self.is_part(r) && self.on[r.of.0 as usize];
            for (by, read) in all[seen..].iter().filter(|(_, r)| is_open(r)) {
                let wanted = open.entry(read.of).or_default();
                match by.checked_sub(1).map(|by| &parts[by]) {
                    None => pairs(self.flat, equation, read, &mut |point, element| {
                        wanted.push((element, point));
                    }),
                    Some(by) => {
                        let equation = &self.flat.equations[by.equation as usize];
                        pairs(self.flat, equation, read, &mut |own, element| {
                            wanted.extend(by.wanted(own).map(|point| (element, point)));
                        });
                    }
                }
            }
            seen = all.len();
            let (Some((v, mut wanted)), Some(weight)) =
                (open.pop_last(), all.first().map(|r| r.1.weight))
            else {
                return parts;
            };
            wanted.sort_unstable();
            wanted.dedup();
            let equation = self.flat.var(v).equations.0;
            parts.push(Part { equation, wanted });
            let more = reads(self.flat, &self.flat.equations[equation as usize]);
            all.extend(
                more.into_iter()
                    .map(|r| (parts.len(), Read { weight, ..r })),
            );
        }
    }

    /// Adds the links into what a belt is asked, which is all of an equation.
    fn belt(&mut self, equation: &'a Equation, to: &dyn Fn(u32) -> u32) {
        let exprs = &self.flat.exprs;
        let Op::Belt(part, of, access, args) = exprs.op(equation.x) else {
            return;
        };
        // That is of the leak ([`Conveyors::is_beside`]).
        if part == belt::Part::Last {
            return;
        }
        let read = |of, access, weight| Read {
            of,
            access,
            weight,
            across: 0,
            any: false,
        };
        let args = exprs.args(args);
        let port = args.first().map(|&x| exprs.op(x));
        let mut unscored = Vec::new();
        let mut by = Unscored::Slats;
        if part == belt::Part::Out && port == Some(Op::Const(0.0)) {
            let mixed = self.conveyors.mixed(self.flat, of);
            self.equation(
                equation,
                How::Stock,
                None,
                vec![read(mixed, access, 1.0)],
                to,
            );
            let c = &self.flat.conveyors[self.flat.var(of).tables.0 as usize];
            unscored.extend(c.sample.map(|v| read(v, access, f64::NAN)));
        } else {
            let conveyor = self.flat.of_belt(of);
            unscored.push(read(conveyor, access, conveyors::sign_of(part)));
            if part == belt::Part::Out {
                by = Unscored::Leak;
            }
        }
        for (k, &x) in args.iter().enumerate() {
            // The more a leak's own fraction is, the more it takes.
            let is_own = port == Some(Op::Const(k as f64));
            let weight = if is_own { 1.0 } else { f64::NAN };
            exprs.reads(x, &mut |of, access| unscored.push(read(of, access, weight)));
        }
        self.equation(equation, How::Unscored(by), None, unscored, to);
    }

    /// Adds an equation's links, those from one variable together. `to` is the
    /// place that what it gives at a point goes to, or is a part of, and each link
    /// counts for as much as what is read.
    fn equation(
        &mut self,
        equation: &'a Equation,
        how: How,
        again: Option<u32>,
        reads: Vec<Read>,
        to: &dyn Fn(u32) -> u32,
    ) {
        let mut reads: Vec<(usize, Read)> = reads.into_iter().map(|r| (0, r)).collect();
        let parts = self.parts(equation, &mut reads);
        reads.retain(|(_, r)| self.on[r.of.0 as usize] && !self.is_part(r));
        if reads.is_empty() {
            return;
        }
        let number = self.again.len() as u32;
        if let Some(own) = again {
            let parts = parts.iter().rev().map(|p| p.equation);
            self.again.push(parts.chain([own]).collect());
        }
        let how = match how {
            How::Run(_) => How::Run(number),
            How::Terms(_) => How::Terms(number),
            how => how,
        };
        reads.sort_by_key(|(_, r)| r.of);
        let part = |by: usize| by.checked_sub(1).map(|by| &parts[by]);
        let by_whom =
            |by: usize| part(by).map_or(equation, |p| &self.flat.equations[p.equation as usize]);
        for same in reads.chunk_by(|a, b| a.1.of == b.1.of) {
            let many = |(by, r): &(usize, Read)| {
                let reader = by_whom(*by);
                let each = part(*by).map_or(1, |p| {
                    (p.wanted.len() as u64).div_ceil(u64::from(reader.points().max(1)))
                });
                each * many(self.flat, reader, r)
            };
            let more: u64 = same.iter().map(many).sum();
            if self.laid_out + more > MOST {
                self.cut = true;
                continue;
            }
            self.laid_out += more;
            let from = self.p.slots[same[0].1.of.0 as usize].at;
            let mut found: Vec<Pair> = Vec::with_capacity(more as usize);
            for (by, read) in same {
                let mut add = |point, element| {
                    let to = to(point);
                    if to != NONE {
                        found.push(Pair {
                            from: from + element,
                            to,
                            point,
                            weight: read.weight,
                            wanted: true,
                        });
                    }
                };
                match part(*by) {
                    None => pairs(self.flat, equation, read, &mut add),
                    Some(part) => pairs(self.flat, by_whom(*by), read, &mut |own, element| {
                        part.wanted(own).for_each(|point| add(point, element));
                    }),
                }
            }
            found.sort_by_key(|l| (l.from, l.to, l.point));
            // A place that is read twice is one link: every read of it moves
            // together. Where only weights say what a source does, it does it
            // twice.
            found.dedup_by(|next, kept| {
                let same = (next.from, next.point) == (kept.from, kept.point);
                if same && matches!(how, How::Sum) {
                    kept.weight += next.weight;
                }
                same
            });
            let of = same[0].1.of;
            let is_beside = self.conveyors.is_beside(of, equation.var);
            let by = is_beside.then_some((Unscored::Leak, 1.0));
            let how = match (how, self.conveyors.unscored(of).or(by)) {
                (_, None) => how,
                (How::Unscored(_), Some((by, _))) => How::Unscored(by),
                (_, Some((by, sign))) => {
                    found.iter_mut().for_each(|l| l.weight = sign);
                    How::Unscored(by)
                }
            };
            self.families.push((how, found));
        }
    }
}

impl Found {
    /// The links, given the instructions of the equations worked out again.
    pub fn links(self, again: &Again) -> Links {
        let mut out = Links {
            equations: self.again,
            group: self.group,
            cut: self.cut,
            ..Links::default()
        };
        for (how, pairs) in self.families {
            let (How::Run(e) | How::Terms(e)) = how else {
                out.work += pairs.len() as u64;
                out.add(how, &pairs);
                continue;
            };
            let (code, n) = &again.equations[e as usize];
            let shares = apart(pairs, *n);
            let more = (shares.len() as u64 + 1) * work(code);
            if out.work + more > HARD {
                out.cut = true;
                continue;
            }
            out.work += more;
            shares.iter().for_each(|pairs| out.add(how, pairs));
        }
        out
    }
}

impl Links {
    /// What the links that have no score go by, each once.
    pub fn unscored(&self) -> Vec<Unscored> {
        let some = self.moves.iter().filter(|m| m.links.0 < m.links.1);
        let by = some.filter_map(|m| match m.how {
            How::Unscored(by) => Some(by),
            _ => None,
        });
        by.collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Adds links to be scored together, from pairs in the order of their
    /// sources and then their targets.
    fn add(&mut self, how: How, pairs: &[Pair]) {
        let first = self.links.len() as u32;
        let links = pairs.chunk_by(|a, b| (a.from, a.to) == (b.from, b.to));
        for same in links.filter(|same| same[0].wanted) {
            let at = self.points.len() as u32;
            self.points.extend(same.iter().map(|p| p.point));
            self.links.push(Link {
                from: same[0].from,
                to: same[0].to,
                weight: same[0].weight,
                points: (at, self.points.len() as u32),
            });
        }
        let links = (first, self.links.len() as u32);
        self.moves.push(Move { how, links });
    }
}

/// What an equation reads. An array function's elements depend on others than
/// their own.
fn reads(flat: &Flat, equation: &Equation) -> Vec<Read> {
    let mut out = Vec::new();
    let mut read = |x: ExprId, across: AxisSet, any: bool| {
        flat.exprs.reads(x, &mut |of, access| {
            out.push(Read {
                of,
                access,
                weight: 1.0,
                across,
                any,
            })
        })
    };
    match flat.exprs.op(equation.x) {
        // The source is read wherever the offsets say, and each offset is of
        // one element.
        Op::Array(ArrayFunction::ElmMap, _, args) => {
            let args = flat.exprs.args(args);
            read(args[0], 0, true);
            read(args[1], 0, false);
        }
        Op::Array(_, line, args) => {
            let args = flat.exprs.args(args).iter();
            args.for_each(|&x| read(x, line, false));
        }
        _ => read(equation.x, 0, false),
    }
    out
}

/// What an equation reads that only adds up places, each with its weight;
/// `false` where it does more. Sums that a person wrote out are worked out like
/// anything else: only a `net` flow and a reduction are read as one.
fn sum(
    flat: &Flat,
    equation: &Equation,
    x: ExprId,
    weight: f64,
    net: bool,
    out: &mut Vec<Read>,
) -> bool {
    let term = |of, access, weight| Read {
        of,
        access,
        weight,
        across: 0,
        any: false,
    };
    let exprs = &flat.exprs;
    match exprs.op(x) {
        Op::Load(v, a) if net => out.push(term(v, a, weight)),
        Op::Const(_) | Op::Nowhere(..) if net => {}
        Op::Binary(op @ (Binary::Add | Binary::Sub), a, b) if net => {
            let sign = if op == Binary::Add { 1.0 } else { -1.0 };
            return sum(flat, equation, a, weight, net, out)
                && sum(flat, equation, b, sign * weight, net, out);
        }
        Op::Reduce(reducer @ (Reducer::Sum | Reducer::Mean), along, of) => match exprs.op(of) {
            Op::Load(v, a) if !exprs.is_computed(a) => {
                let size = |set| points(&equation.axes, set) as f64;
                // Read once for each point of the axes the array does not have.
                let again = size(along & !exprs.axes(of));
                let one = if reducer == Reducer::Mean {
                    size(along)
                } else {
                    1.0
                };
                out.push(term(v, a, weight * again / one));
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// How many pairs of elements a read is.
fn many(flat: &Flat, equation: &Equation, read: &Read) -> u64 {
    let var = flat.var(read.of);
    if read.any {
        return u64::from(var.len) * u64::from(equation.points());
    }
    let (mut n, mut axes) = (1, set_of(equation.outer as usize));
    for (i, d) in flat.exprs.indexes(read.access).iter().zip(&var.dims) {
        match *i {
            Index::Axis(a) | Index::Map(a, _) => axes |= 1 << a,
            Index::Computed(_) => n *= u64::from(d.len),
            Index::At(_) => {}
        }
    }
    let size = |set| points(&equation.axes, set);
    n * size(axes) * size(read.across)
}

/// Calls `f` with each point of an equation and element of a variable that a
/// read pairs; one by a computed index can be any.
fn pairs(flat: &Flat, equation: &Equation, read: &Read, f: &mut dyn FnMut(u32, u32)) {
    let var = flat.var(read.of);
    let indexes = flat.exprs.indexes(read.access);
    let own = set_of(equation.outer as usize);
    let axes = indexes.iter().fold(own & !read.across, |set, i| match *i {
        Index::Axis(a) | Index::Map(a, _) => set | 1 << a,
        _ => set,
    });
    let len = |a: AxisId| equation.axes[a as usize].len;
    let mut at = [0u32; AXES];
    let (mut from, mut to): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    // One more dimension, of `len` elements, at one of them or at each.
    let step = |numbers: &mut Vec<u32>, len: u32, at: Option<u32>| match at {
        Some(NONE) => numbers.clear(),
        Some(e) => numbers.iter_mut().for_each(|n| *n = *n * len + e),
        None => {
            let all = numbers.iter();
            *numbers = all
                .flat_map(|&n| (0..len).map(move |e| n * len + e))
                .collect();
        }
    };
    for _ in 0..points(&equation.axes, axes) {
        from.clear();
        from.push(0);
        for (index, d) in indexes.iter().zip(&var.dims) {
            let position = match *index {
                Index::At(e) => Some(e),
                Index::Axis(a) => Some(at[a as usize]),
                Index::Map(a, m) => Some(flat.dims.map(m)[at[a as usize] as usize]),
                Index::Computed(_) => None,
            };
            // From nowhere there is no other element either.
            let position = position.filter(|&p| !read.any || p == NONE);
            step(&mut from, d.len, position);
        }
        to.clear();
        to.push(0);
        for a in bits(own) {
            let fixed = read.across >> a & 1 == 0;
            step(&mut to, len(a), fixed.then_some(at[a as usize]));
        }
        for &point in &to {
            from.iter().for_each(|&element| f(point, element));
        }
        for a in bits(axes).collect::<Vec<_>>().into_iter().rev() {
            at[a as usize] += 1;
            if at[a as usize] < len(a) {
                break;
            }
            at[a as usize] = 0;
        }
    }
}

/// About how many numbers instructions read, loops and all.
fn work(code: &[Instruction]) -> u64 {
    // What those before each one come to.
    let mut done = vec![0u64];
    for i in code {
        let before = done[done.len() - 1];
        let one = match i.code {
            Code::Reduce(_) | Code::Fold(_) | Code::Select | Code::Array(_) => {
                u64::from(i.n) * u64::from(i.c)
            }
            Code::Again => {
                let once = before - done[done.len() - i.b as usize];
                1 + once * u64::from(i.c).saturating_sub(1)
            }
            _ => u64::from(i.n),
        };
        done.push(before.saturating_add(one));
    }
    done[done.len() - 1]
}

/// Shares pairs out so that none of the `n` values has two sources in one share,
/// wanted or not, in as few shares as going in order finds. An equation read element by element
/// takes one; one whose every element reads the whole array, one for each.
fn apart(pairs: Vec<Pair>, n: u32) -> Vec<Vec<Pair>> {
    let mut shares: Vec<(Vec<u64>, Vec<Pair>)> = Vec::new();
    // The first share each value is not in: where many sources have one reader,
    // it is no use to try those before.
    let mut open = vec![0u32; n as usize];
    let bit = |l: &Pair| (l.point as usize / 64, 1u64 << (l.point % 64));
    let has = |taken: &[u64], l: &Pair| {
        let (word, bit) = bit(l);
        taken.get(word).is_some_and(|w| w & bit != 0)
    };
    for from in pairs.chunk_by(|a, b| a.from == b.from) {
        let least = from.iter().map(|l| open[l.point as usize]).max();
        let free = |taken: &[u64]| !from.iter().any(|l| has(taken, l));
        let found = (least.unwrap_or(0) as usize..shares.len()).find(|&i| free(&shares[i].0));
        let i = found.unwrap_or_else(|| {
            shares.push((Vec::new(), Vec::new()));
            shares.len() - 1
        });
        for l in from {
            let (word, bit) = bit(l);
            if shares[i].0.len() <= word {
                shares[i].0.resize(word + 1, 0);
            }
            shares[i].0[word] |= bit;
            let open = &mut open[l.point as usize];
            while shares.get(*open as usize).is_some_and(|s| has(&s.0, l)) {
                *open += 1;
            }
        }
        shares[i].1.extend_from_slice(from);
    }
    shares.into_iter().map(|s| s.1).collect()
}
