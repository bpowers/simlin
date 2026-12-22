// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Gives a variable of its own to each thing that counts as a step on the way
//! from one variable to another: a stock's net flow, a reduction inside an
//! equation, what a `PREVIOUS` takes.
//!
//! A reduction has to be a node, or a thousand elements read by a thousand
//! equations are a million links. The rest give every link one rule: a net flow
//! is a sum of its flows, and a state takes the value of one variable. The
//! equations keep their arithmetic, term for term, so a run gives the same bits.
//!
//! The terms of a sum are no nodes. A source that several of them read moves in
//! all of them at once, and is one link to the sum. But they are worked out by
//! themselves when it is scored, for then elements that are each read by a term
//! of their own can be moved together ([`Terms`]).

use crate::belt::Part;
use crate::ir::{
    AXES, Access, AxisId, AxisSet, ExprId, Op, Reducer, Renumber, VarId, bits, points,
};
use crate::lower::{Class, Equation, Flat, Target, Var, set_of};
use crate::order::Often;
use crate::project::ConveyorOption;
use crate::share::Values;
use simlin_base::function::Function;
use simlin_base::names::Map;

/// What made a variable, where it was not in the project as compiled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Any other variable of the compiled project, written or not.
    Model,
    /// A part of an equation that has a variable of its own: one that is too tall
    /// to be followed as one, or what each table gives of which one is picked. It
    /// is worked out with the equation that reads it, and is no step on any way.
    Part,
    /// The net flow of a stock.
    Net,
    /// What a state takes, where that is more than a variable, and a reduction
    /// inside a function.
    Taken,
    /// A reduction in an equation that a person wrote, by its function.
    Reducer(Function),
    /// An option of a conveyor.
    Option(ConveyorOption),
    /// What a conveyor keeps besides its belt.
    Kept,
}

/// An equation that is a sum or a mean of more than the elements of a variable:
/// what works out its terms.
pub struct Terms {
    /// The terms of each element the equation gives, in order, side by side: an
    /// index into `Flat::equations`.
    pub terms: u32,
    /// The equation, and how many of the terms are of one element.
    pub of: u32,
    pub each: u32,
    /// What a term counts for in the result.
    pub weight: f64,
}

/// How many terms there are in all, at most. To score more would take more than
/// there is time for.
const MOST: u64 = 2_000_000;

struct Split<'a> {
    flat: &'a mut Flat,
    roles: Vec<Role>,
    /// Reductions by the number of what they work out, so that one that is
    /// written twice is one node.
    known: Map<u32, VarId>,
    values: Values,
    /// For the numbers, which do not need to know.
    often: Vec<Often>,
    /// How many more terms there is room for.
    room: u64,
}

/// Splits the equations of the variables that `on` holds. Says what made each
/// variable there is then, and has the terms of the sums among them.
///
/// `given` are the roles of what was added to it already, and what of that is over an
/// equation of its own.
pub fn split(flat: &mut Flat, on: &[bool], given: &Map<VarId, Role>) -> (Vec<Role>, Vec<Terms>) {
    // What gives a whole array is made too, but is all of its equation.
    let is_array = |e: &Equation| matches!(flat.exprs.op(e.x), Op::Array(..));
    let is_part = |var: &Var| {
        let is_value = var.made && var.class == Class::Value;
        is_value && !flat.equations(var.equations).iter().any(is_array)
    };
    let role = |var| {
        if is_part(var) {
            Role::Part
        } else {
            Role::Model
        }
    };
    let mut s = Split {
        roles: {
            let all = (0..).map(VarId).zip(&flat.vars);
            all.map(|(v, var)| given.get(&v).copied().unwrap_or_else(|| role(var)))
                .collect()
        },
        known: Map::default(),
        values: Values::new(flat),
        often: vec![Often::Step; flat.vars.len()],
        room: MOST,
        flat,
    };
    for v in (0..on.len()).filter(|&v| on[v]) {
        let (class, (first, end)) = (s.flat.vars[v].class, s.flat.vars[v].equations);
        for e in first..end {
            s.split(class, e);
        }
    }
    let mut terms = Vec::new();
    for v in 0..s.flat.vars.len() {
        let (class, (first, end)) = (s.flat.vars[v].class, s.flat.vars[v].equations);
        if class == Class::Value && on.get(v).is_none_or(|on| *on) {
            terms.extend((first..end).filter_map(|e| s.terms(e)));
        }
    }
    (s.roles, terms)
}

impl Split<'_> {
    fn split(&mut self, class: Class, e: u32) {
        let x = self.flat.equations[e as usize].x;
        self.inside(e, x);
        // A written variable that is a reduction and no more is its node
        // already, unless it is one for many elements.
        let equation = &self.flat.equations[e as usize];
        let one_for_each = self.flat.exprs.axes(x) == set_of(equation.outer as usize);
        let is_written = self.flat.var(equation.var).written;
        let is_node = class == Class::Value && one_for_each && is_written;
        let role = match (class, self.flat.exprs.op(x)) {
            (_, op) if of_its_own(op).is_some() && !is_node => of_its_own(op),
            (Class::Value, _) | (_, Op::Const(_) | Op::Nowhere(..)) => None,
            (_, Op::Load(v, a)) if self.is_place(v, a) => None,
            (Class::Stock, _) => Some(Role::Net),
            _ => Some(Role::Taken),
        };
        if let Some(role) = role {
            self.hoist(e, x, role);
        }
    }

    /// Whether a read is of places that are nodes, known as they stand.
    fn is_place(&self, v: VarId, access: Access) -> bool {
        self.roles[v.0 as usize] != Role::Part && !self.flat.exprs.is_computed(access)
    }

    /// Hoists the reductions in `x`, the innermost first, but not `x`.
    fn inside(&mut self, e: u32, x: ExprId) {
        let mut parts = Vec::new();
        self.flat.exprs.parts(x, &mut |x| parts.push(x));
        for x in parts {
            self.inside(e, x);
            if let Some(role) = of_its_own(self.flat.exprs.op(x)) {
                self.hoist(e, x, role);
            }
        }
    }

    /// Moves `x`, a part of an equation, to a variable over the axes it depends
    /// on, and reads it there.
    fn hoist(&mut self, e: u32, x: ExprId, role: Role) {
        let mut equation = self.apart(e, x);
        // Only a reduction can be written twice: a net flow is its stock's, and
        // the rest are one equation's.
        let number = matches!(role, Role::Reducer(_)).then(|| {
            let (values, often) = (&mut self.values, &self.often);
            values.visit(self.flat, often, &equation, equation.x)
        });
        let known = number.and_then(|n| self.known.get(&n).copied());
        let v = known.unwrap_or_else(|| {
            let v = VarId(self.flat.vars.len() as u32);
            let owner = self.flat.var(equation.var);
            let dims = equation.axes[..equation.outer as usize].to_vec();
            let role = match role {
                Role::Reducer(_) if self.flat.is_inside(equation.var) => Role::Taken,
                role => role,
            };
            let var = Var {
                scope: 0,
                // It is `made`, so nothing is ever found by it.
                name: owner.name,
                class: Class::Value,
                len: dims.iter().map(|d| d.len).product(),
                dims,
                equations: (0, 0),
                initial: (0, 0),
                tables: (0, 0),
                written: false,
                made: true,
                owner: owner.owner,
                declared: Vec::new(),
            };
            equation.var = v;
            let at = self.push(equation);
            self.flat.vars.push(Var {
                equations: (at, at + 1),
                ..var
            });
            self.roles.push(role);
            self.often.push(Often::Step);
            if let Some(n) = number {
                self.known.insert(n, v);
            }
            v
        });
        self.flat.exprs.read_from(x, v);
    }

    /// What works out the terms of an equation, if it is one that adds them up.
    fn terms(&mut self, e: u32) -> Option<Terms> {
        let (exprs, equation) = (&self.flat.exprs, &self.flat.equations[e as usize]);
        let Op::Reduce(reducer @ (Reducer::Sum | Reducer::Mean), along, of) = exprs.op(equation.x)
        else {
            return None;
        };
        // The elements of a variable as they are are scored by their weights.
        match exprs.op(of) {
            Op::Const(_) | Op::Nowhere(..) => return None,
            Op::Load(v, a) if self.is_place(v, a) => return None,
            _ => {}
        }
        let own = exprs.axes(of);
        let size = |set: AxisSet| points(&equation.axes, set);
        let (each, all) = (size(own & along), size(along));
        self.room = self.room.checked_sub(size(own))?;
        // Along an axis they do not depend on, each of them is there again at
        // every position.
        let again = (all / each.max(1)) as f64;
        let weight = if reducer == Reducer::Mean {
            again / all as f64
        } else {
            again
        };
        let terms = self.apart(e, of);
        Some(Terms {
            terms: self.push(terms),
            of: e,
            each: each as u32,
            weight,
        })
    }

    /// An equation for a part of another, over the axes that it depends on.
    fn apart(&mut self, e: u32, x: ExprId) -> Equation {
        let equation = &self.flat.equations[e as usize];
        let (var, axes, own) = (equation.var, equation.axes.clone(), self.flat.exprs.axes(x));
        let mut used = own;
        self.flat.exprs.each(x, &mut |x| {
            used |= self.flat.exprs.axes(x);
            if let Op::Reduce(_, along, _) | Op::Select(along, _) = self.flat.exprs.op(x) {
                used |= along;
            }
        });
        let mut renumber = Renumber([0; AXES]);
        let order: Vec<AxisId> = bits(own).chain(bits(used & !own)).collect();
        for (new, &a) in order.iter().enumerate() {
            renumber.0[a as usize] = new as AxisId;
        }
        Equation {
            var,
            target: Target::All,
            axes: order.iter().map(|&a| axes[a as usize]).collect(),
            outer: own.count_ones(),
            x: self.flat.exprs.copy(x, &mut renumber),
            written: false,
            text: None,
        }
    }

    fn push(&mut self, equation: Equation) -> u32 {
        self.flat.equations.push(equation);
        self.flat.equations.len() as u32 - 1
    }
}

/// What a part of an equation is that is a step of its own: one that makes one value
/// of many, or that asks something of a conveyor's belt.
fn of_its_own(op: Op) -> Option<Role> {
    if let Op::Belt(Part::Out | Part::Slat, ..) = op {
        return Some(Role::Taken);
    }
    reduction(op).map(Role::Reducer)
}

/// The function that an operation makes one value of many by.
fn reduction(op: Op) -> Option<Function> {
    let reducer = match op {
        Op::Select(..) => return Some(Function::VectorSelect),
        Op::Belt(Part::Size, ..) => return Some(Function::Size),
        Op::Reduce(reducer, ..) | Op::Belt(Part::Each(reducer), ..) => reducer,
        _ => return None,
    };
    Some(match reducer {
        Reducer::Sum => Function::Sum,
        Reducer::Product => Function::Prod,
        Reducer::Mean => Function::Mean,
        Reducer::Max => Function::Max,
        Reducer::Min => Function::Min,
        Reducer::Stddev => Function::Stddev,
    })
}
