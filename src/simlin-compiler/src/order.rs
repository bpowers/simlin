// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What to compute when -- as the run starts, once a run, or at every step --
//! and in what order.

use crate::arrange::arrange;
use crate::finding::Limits;
use crate::ir::{
    AXES, Access, ArrayFunction, Axis, AxisId, Clock, Index, Op, Ternary, VarId, bits,
};
use crate::lower::{Class, Equation, Flat, OP, Range, Target, pin, point};
use simlin_base::dimensions::{DimId, NONE};
use simlin_base::names::Map;

/// How often a variable's value has to be computed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Often {
    /// It is a number written in the model.
    Never,
    /// Once, as the run starts: it depends on nothing that changes.
    Once,
    /// At every step.
    Step,
}

/// The equations in the order they are evaluated, as indexes into
/// `Flat::equations`. Those that are only a number are in none of the lists
/// ([`Flat::is_number`]).
#[derive(Clone, Default, Debug)]
pub struct Plan {
    /// For where the run starts.
    pub start: Vec<u32>,
    /// For what is computed once, after `start`.
    pub once: Vec<u32>,
    /// For each step.
    pub step: Vec<u32>,
    /// For each variable.
    pub often: Vec<Often>,
}

/// Why some variables have no order.
pub enum Unordered {
    /// Each of these waits for the next at one time, and the last is the first;
    /// and whether it is as the run starts and at no step after.
    Circle(Vec<VarId>, bool),
    /// There is no room to find an order among the elements of these.
    TooLarge(Vec<VarId>),
}

/// The step a phase is for: the first values, or any one after.
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Start,
    Step,
}

/// Puts the equations in order, taking apart those of variables whose elements
/// wait for each other, and keeps such arrays in an order that suits them.
pub fn order(flat: &mut Flat, limits: &Limits) -> Result<Plan, Vec<Unordered>> {
    let (mut plan, first) = in_place(flat, limits)?;
    arrange(flat, first);
    plan.leave_numbers_out(flat);
    Ok(plan)
}

/// The same for a project that was in order and has had its equations taken
/// apart since: every array stays as it is kept, so that an element has the
/// number that it had.
pub fn order_again(flat: &mut Flat, limits: &Limits) -> Result<Plan, Vec<Unordered>> {
    let (mut plan, _) = in_place(flat, limits)?;
    plan.leave_numbers_out(flat);
    Ok(plan)
}

/// Variables, and the dimensions their equations were put in order along.
type Along = Vec<(VarId, Vec<usize>)>;

fn in_place(flat: &mut Flat, limits: &Limits) -> Result<(Plan, Along), Vec<Unordered>> {
    let mut o = Order {
        flat,
        limits,
        first: Vec::new(),
        wrong: Vec::new(),
    };
    let of_class = |o: &Order, pick: &dyn Fn(Class) -> bool| {
        (0..o.flat.vars.len() as u32)
            .filter(|&v| pick(o.flat.vars[v as usize].class))
            .collect::<Vec<u32>>()
    };
    let states = of_class(&o, &|c| {
        matches!(
            c,
            Class::Stock | Class::Previous | Class::Delayed | Class::Belt | Class::Initial
        )
    });
    let values = of_class(&o, &|c| c == Class::Value);
    let mut start = Vec::new();
    o.phase(Phase::Start, &states, &mut |_, _, equations| {
        start.extend(equations)
    });
    let mut often = vec![Often::Step; o.flat.vars.len()];
    for (often, var) in often.iter_mut().zip(&o.flat.vars) {
        if var.class == Class::Initial {
            *often = Often::Once;
        }
    }
    let (mut once, mut step) = (Vec::new(), Vec::new());
    // Each group comes after all it reads, so how often those are computed is
    // known.
    o.phase(Phase::Step, &values, &mut |flat, group, equations| {
        let how = how_often(flat, group, &often);
        group.iter().for_each(|&v| often[v as usize] = how);
        (if how == Often::Step {
            &mut step
        } else {
            &mut once
        })
        .extend(equations);
    });
    if !o.wrong.is_empty() {
        return Err(o.wrong);
    }
    let plan = Plan {
        start,
        once,
        step,
        often,
    };
    Ok((plan, o.first))
}

impl Plan {
    fn leave_numbers_out(&mut self, flat: &Flat) {
        for list in [&mut self.start, &mut self.once, &mut self.step] {
            list.retain(|&e| !flat.is_number(&flat.equations[e as usize]));
        }
    }
}

/// How often the variables of a group have to be computed, what they read being
/// known.
fn how_often(flat: &Flat, group: &[u32], often: &[Often]) -> Often {
    let equations = || {
        group
            .iter()
            .flat_map(|&v| flat.equations(flat.vars[v as usize].equations))
    };
    if equations().all(|e| flat.is_number(e)) {
        return Often::Never;
    }
    let moves = |e: &Equation| {
        flat.exprs.any(e.x, &mut |x| match flat.exprs.op(x) {
            Op::Clock(c) => c == Clock::Time,
            Op::Ternary(op, ..) => matches!(op, Ternary::Pulse | Ternary::Ramp),
            Op::Load(v, _) => !group.contains(&v.0) && often[v.0 as usize] == Often::Step,
            Op::Belt(..) => true,
            _ => false,
        })
    };
    if equations().any(moves) {
        Often::Step
    } else {
        Often::Once
    }
}

/// Takes a group of variables, and its equations in order.
type Give<'a> = &'a mut dyn FnMut(&Flat, &[u32], &[u32]);

struct Order<'a> {
    flat: &'a mut Flat,
    limits: &'a Limits,
    /// Variables whose equations were put in order along some of their
    /// dimensions, and which.
    first: Along,
    wrong: Vec<Unordered>,
}

impl Order<'_> {
    /// Orders the equations of `roots` and of all they read, and gives each
    /// group of variables that wait for each other with its equations in order,
    /// as it is reached.
    fn phase(&mut self, phase: Phase, roots: &[u32], give: Give) {
        let n = self.flat.vars.len();
        // In a step only values wait for each other; states hold still. As the
        // run starts, everything has to be found.
        let waits =
            |flat: &Flat, v: VarId| phase == Phase::Start || flat.var(v).class == Class::Value;
        let (mut at, mut to) = (Vec::with_capacity(n + 1), Vec::new());
        for v in 0..n as u32 {
            at.push(to.len());
            for e in self.flat.equations(equations_in(self.flat, v, phase)) {
                self.flat.exprs.reads(e.x, &mut |r, _| {
                    if waits(self.flat, r) {
                        to.push(r.0);
                    }
                });
            }
        }
        at.push(to.len());
        let edges = |v: u32| at[v as usize]..at[v as usize + 1];
        let mut equations = Vec::new();
        for group in groups(n, roots.iter().copied(), edges, &to) {
            let v = group[0];
            equations.clear();
            if group.len() == 1 && !to[edges(v)].contains(&v) {
                let (first, end) = equations_in(self.flat, v, phase);
                equations.extend(first..end);
            } else {
                match self.by_element(phase, &group) {
                    Ok(ordered) => equations = ordered,
                    Err(mut wrong) => {
                        if let Unordered::Circle(circle, _) = &mut wrong {
                            let first = self.least(circle.iter().map(|v| v.0));
                            let around = way_back(first, edges, &to);
                            *circle = around.into_iter().map(VarId).collect();
                        }
                        self.wrong.push(wrong);
                        continue;
                    }
                }
            }
            give(self.flat, &group, &equations);
        }
    }

    /// Variables that read each other may still have an order among their
    /// elements.
    fn by_element(&mut self, phase: Phase, group: &[u32]) -> Result<Vec<u32>, Unordered> {
        // Along a dimension that every equation reads at its own position, all the
        // elements can go at once.
        let along = self.shifted(phase, group);
        let flat = &self.flat;
        let wholes: Vec<DimId> = flat.dims.ids().map(|d| flat.dims.whole(d)).collect();
        let ordered = |d: DimId| along.contains(&wholes[d.0 as usize]);
        match self.apart(phase, group, &ordered) {
            Ok(equations) => {
                if phase == Phase::Step {
                    for &v in group {
                        let dims = self.flat.vars[v as usize].dims.iter().enumerate();
                        let first = dims
                            .filter(|(_, d)| ordered(d.dim))
                            .map(|(i, _)| i)
                            .collect();
                        self.first.push((VarId(v), first));
                    }
                }
                Ok(equations)
            }
            Err(Unordered::Circle(..)) => self.apart(phase, group, &|_| true),
            Err(too_large) => Err(too_large),
        }
    }

    /// The variable of a circle to begin with when it is told: one that a person
    /// wrote, the least deep in models in models, by its name.
    fn least(&self, circle: impl Iterator<Item = u32>) -> u32 {
        let flat = &self.flat;
        let key = |&v: &u32| {
            let var = flat.var(VarId(v));
            let is_not_written = !var.written || var.made;
            (is_not_written, flat.depth(VarId(v)), flat.name(VarId(v)))
        };
        circle.min_by_key(key).expect("a circle is of something")
    }

    /// The dimensions along which an equation of the group reads the group at
    /// an element that is not its own, each as the largest it is a part of. It
    /// is a guess at what to take equations apart along, which `apart` tries:
    /// one too many makes for more equations, and one too few for a circle,
    /// after which every dimension is taken.
    fn shifted(&self, phase: Phase, group: &[u32]) -> Vec<DimId> {
        let flat = &self.flat;
        let mut out = Vec::new();
        for &v in group {
            let own = &flat.vars[v as usize].dims;
            for e in flat.equations(equations_in(flat, v, phase)) {
                let axes = &e.axes[..e.outer as usize];
                flat.exprs.reads(e.x, &mut |w, access| {
                    if !group.contains(&w.0) {
                        return;
                    }
                    for (index, d) in flat.exprs.indexes(access).iter().zip(&flat.var(w).dims) {
                        let whole = flat.dims.whole(d.dim);
                        let Some(i) = own.iter().position(|o| flat.dims.whole(o.dim) == whole)
                        else {
                            continue;
                        };
                        // An equation for all elements reads its own position
                        // wherever it names its own axis.
                        let names_own = e.target == Target::All
                            && *index == Index::Axis(i as AxisId)
                            && d.dim == own[i].dim;
                        let is_own = |k: u32| {
                            let (element, at) = (flat.element(e, k), point(k, axes));
                            let read = match *index {
                                Index::At(p) => Some(p),
                                Index::Axis(a) => at.get(a as usize).copied(),
                                Index::Map(a, m) => {
                                    at.get(a as usize).map(|&p| flat.dims.map(m)[p as usize])
                                }
                                Index::Computed(_) => None,
                            };
                            let same = |r: u32| {
                                flat.dims.is_same_element(
                                    (d.dim, r),
                                    (own[i].dim, point(element, own)[i]),
                                )
                            };
                            element == NONE || read.is_some_and(same)
                        };
                        if !out.contains(&whole) && !names_own && !(0..e.points()).all(is_own) {
                            out.push(whole);
                        }
                    }
                });
            }
        }
        out
    }

    /// The group's equations in order, each taken apart along the dimensions
    /// that `along` picks, or the variables of a circle there still is.
    fn apart(
        &mut self,
        phase: Phase,
        group: &[u32],
        along: &dyn Fn(DimId) -> bool,
    ) -> Result<Vec<u32>, Unordered> {
        let too_large = || Unordered::TooLarge(group.iter().map(|&v| VarId(v)).collect());
        let fits = |flat: &Flat, numbers: usize, limits: &Limits| {
            numbers as u64 + flat.exprs.len() as u64 * OP <= limits.numbers
        };
        let mut equations: Vec<Equation> = Vec::new();
        // Where in `of` each variable's elements start, and the equation of
        // each element that has one.
        let mut first: Map<u32, u32> = Map::default();
        let mut of: Vec<u32> = Vec::new();
        for &v in group {
            let from = of.len();
            first.insert(v, from as u32);
            of.resize(from + self.flat.vars[v as usize].len as usize, NONE);
            let (a, b) = equations_in(self.flat, v, phase);
            for e in a..b {
                let equation = self.flat.equations[e as usize].clone();
                let axes = &equation.axes[..equation.outer as usize];
                // An array function gives its array whole; a map by offsets
                // gives each element by itself.
                let whole = match self.flat.exprs.op(equation.x) {
                    Op::Array(f, result, _) if f != ArrayFunction::ElmMap => result,
                    _ => 0,
                };
                let fixed: Vec<Option<Axis>> = axes
                    .iter()
                    .enumerate()
                    .map(|(a, d)| Some(*d).filter(|d| along(d.dim) && whole >> a & 1 == 0))
                    .collect();
                let over: Vec<Axis> = fixed.iter().flatten().copied().collect();
                for k in 0..over.iter().map(|a| a.len).product() {
                    let mut at = point(k, &over).into_iter();
                    let at: Vec<u32> = fixed
                        .iter()
                        .map(|f| f.and_then(|_| at.next()).unwrap_or(NONE))
                        .collect();
                    let one = if over.is_empty() {
                        equation.clone()
                    } else {
                        pin(self.flat, &equation, &at)
                    };
                    if !fits(self.flat, of.len(), self.limits) {
                        return Err(too_large());
                    }
                    let given: Vec<u32> = (0..one.points())
                        .map(|k| self.flat.element(&one, k))
                        .filter(|&e| e != NONE)
                        .collect();
                    given
                        .iter()
                        .for_each(|&e| of[from + e as usize] = equations.len() as u32);
                    equations.extend((!given.is_empty()).then_some(one));
                }
            }
        }
        let (mut at, mut to) = (Vec::with_capacity(equations.len() + 1), Vec::<u32>::new());
        for e in &equations {
            let from = to.len();
            at.push(from);
            if !fits(self.flat, from, self.limits) {
                return Err(too_large());
            }
            self.waits_for(e, &first, &mut |element| {
                let other = of[element as usize];
                // Element after element of one equation is one thing to wait
                // for.
                if other != NONE && to[from..].last() != Some(&other) {
                    to.push(other);
                }
            });
        }
        at.push(to.len());
        let edges = |e: u32| at[e as usize]..at[e as usize + 1];
        let groups = groups(equations.len(), 0..equations.len() as u32, edges, &to);
        if let Some(g) = groups
            .iter()
            .find(|g| g.len() > 1 || to[edges(g[0])].contains(&g[0]))
        {
            let vars = g.iter().map(|&e| equations[e as usize].var);
            return Err(Unordered::Circle(vars.collect(), phase == Phase::Start));
        }
        let from = self.flat.equations.len() as u32;
        self.flat
            .equations
            .extend(groups.iter().map(|g| equations[g[0] as usize].clone()));
        Ok((from..self.flat.equations.len() as u32).collect())
    }

    /// Calls `f` for every element of some variables that an equation can read,
    /// the elements being counted from the number `first` has for each of them.
    fn waits_for(&self, e: &Equation, first: &Map<u32, u32>, f: &mut dyn FnMut(u32)) {
        let exprs = &self.flat.exprs;
        // The offsets of a map can lead to any element of what it reads from.
        let source = match exprs.op(e.x) {
            Op::Array(ArrayFunction::ElmMap, _, args) => Some(exprs.op(exprs.args(args)[0])),
            _ => None,
        };
        exprs.reads(e.x, &mut |v, access| {
            let Some(&from) = first.get(&v.0) else { return };
            if source == Some(Op::Load(v, access)) {
                (from..from + self.flat.var(v).len).for_each(&mut *f);
            } else {
                elements(self.flat, e, v, access, &mut |element| f(from + element));
            }
        });
    }
}

/// The equations that hold for a variable in a phase.
fn equations_in(flat: &Flat, v: u32, phase: Phase) -> Range {
    let var = &flat.vars[v as usize];
    if phase == Phase::Start && var.initial != (0, 0) {
        var.initial
    } else {
        var.equations
    }
}

/// Calls `f` for every element of `v` that an access can read from the equation
/// `e`.
fn elements(flat: &Flat, e: &Equation, v: VarId, access: Access, f: &mut dyn FnMut(u32)) {
    let dims = &flat.var(v).dims;
    let indexes = flat.exprs.indexes(access);
    let axes = indexes.iter().fold(0, |set, i| match *i {
        Index::Axis(a) | Index::Map(a, _) => set | 1u32 << a,
        _ => set,
    });
    let over: Vec<(AxisId, Axis)> = bits(axes).map(|a| (a, e.axes[a as usize])).collect();
    let lens: Vec<Axis> = over.iter().map(|o| o.1).collect();
    let mut at = [0u32; AXES];
    let mut found = Vec::new();
    for k in 0..lens.iter().map(|a| a.len).product() {
        over.iter()
            .zip(point(k, &lens))
            .for_each(|(o, p)| at[o.0 as usize] = p);
        found.clear();
        found.push(0u32);
        for (index, d) in indexes.iter().zip(dims) {
            let position = match *index {
                Index::At(p) => p,
                Index::Axis(a) => at[a as usize],
                Index::Map(a, m) => flat.dims.map(m)[at[a as usize] as usize],
                // Any element there is.
                Index::Computed(_) => {
                    found = found
                        .iter()
                        .flat_map(|&f| (0..d.len).map(move |p| f * d.len + p))
                        .collect();
                    continue;
                }
            };
            if position == NONE {
                found.clear();
            }
            found.iter_mut().for_each(|f| *f = *f * d.len + position);
        }
        found.iter().for_each(|&element| f(element));
    }
}

/// The shortest way from one of a circle back to it, along what each depends on,
/// with it at both ends.
fn way_back(from: u32, edges: impl Fn(u32) -> std::ops::Range<usize>, to: &[u32]) -> Vec<u32> {
    // What each was reached from.
    let mut reached: Map<u32, u32> = Map::default();
    let mut next = std::collections::VecDeque::from([from]);
    while let Some(v) = next.pop_front() {
        for &w in &to[edges(v)] {
            if w == from {
                let mut way = vec![from, v];
                let mut at = v;
                while at != from {
                    at = reached[&at];
                    way.push(at);
                }
                way.dedup();
                if way.len() == 1 {
                    way.push(from);
                }
                way.reverse();
                return way;
            }
            reached.entry(w).or_insert_with(|| {
                next.push_back(w);
                v
            });
        }
    }
    vec![from, from]
}

/// Groups that depend on each other, each group after those it depends on
/// (Tarjan's algorithm, without recursion). `edges(v)` is where in `to` what
/// `v` depends on is.
pub fn groups(
    n: usize,
    roots: impl Iterator<Item = u32>,
    edges: impl Fn(u32) -> std::ops::Range<usize>,
    to: &[u32],
) -> Vec<Vec<u32>> {
    // When each was reached, from 1 on, and the first reached that it leads
    // back to.
    let (mut reached, mut low) = (vec![0u32; n], vec![0u32; n]);
    let mut open = vec![false; n];
    let (mut stack, mut work, mut out) = (Vec::new(), Vec::new(), Vec::new());
    let mut next = 1;
    for root in roots {
        if reached[root as usize] != 0 {
            continue;
        }
        let mut found = Some(root);
        loop {
            if let Some(v) = found.take() {
                (reached[v as usize], low[v as usize], open[v as usize]) = (next, next, true);
                next += 1;
                stack.push(v);
                work.push((v, edges(v)));
            }
            let Some((v, rest)) = work.last_mut() else {
                break;
            };
            let v = *v as usize;
            if let Some(e) = rest.next() {
                let w = to[e] as usize;
                if reached[w] == 0 {
                    found = Some(w as u32);
                } else if open[w] {
                    low[v] = low[v].min(reached[w]);
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                low[parent as usize] = low[parent as usize].min(low[v]);
            }
            if low[v] == reached[v] {
                let at = stack
                    .iter()
                    .rposition(|&w| w as usize == v)
                    .expect("it is on the stack until its group is");
                let group = stack.split_off(at);
                group.iter().for_each(|&w| open[w as usize] = false);
                out.push(group);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_come_after_what_they_depend_on() {
        // 0 -> 1 -> 2 -> 1, 2 -> 3, 4 -> 4, 5
        let lists: [&[u32]; 6] = [&[1], &[2], &[1, 3], &[], &[4], &[]];
        let to: Vec<u32> = lists.concat();
        let edges = |v: u32| {
            let from = lists[..v as usize].iter().map(|l| l.len()).sum::<usize>();
            from..from + lists[v as usize].len()
        };
        let mut found = groups(6, 0..6, edges, &to);
        found.iter_mut().for_each(|g| g.sort_unstable());
        assert_eq!(found, [vec![3], vec![1, 2], vec![0], vec![4], vec![5]]);
    }
}
