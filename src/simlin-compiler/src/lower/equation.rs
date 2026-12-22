// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A variable's clauses to its equations.

use super::models::VarKind;
use super::reference::Read;
use super::{
    Axes, Class, Equation, Failed, Fault, Flat, Lower, Lowered, Range, Target, Text, set_of,
};
use crate::finding::FindingKind;
use crate::ir::{
    AXES, Axis, AxisId, Binary, ExprId, Index, Op, Pin, Reducer, Renumber, VarId, points,
};
use simlin_base::dimensions::{DimId, NONE, Pairing};
use simlin_base::function::Function;
use simlin_base::names::Sym;
use simlin_base::parse::{Node, NodeId, Span};

/// Where an expression stands: what its names mean, and which element it is
/// for.
#[derive(Clone)]
pub struct Context {
    pub scope: u32,
    /// The variable whose equation it is in.
    pub me: VarId,
    /// Where an expansion is along the dimensions of the equation it is
    /// expanded in. They have no names here.
    pub outer: Vec<Index>,
    pub active: Vec<Active>,
    /// Inside `PREVIOUS`, where `SELF` is the variable itself.
    pub lagged: bool,
    /// Inside a subscript, the dimension it is for: a position there is a
    /// position on it.
    pub on: Option<DimId>,
    /// At a reference that is all a reduction is of, which alone can go along a
    /// range whose ends change as the model runs.
    pub alone: bool,
}

/// A dimension the equation is over, and where along it the equation is.
#[derive(Clone, Copy)]
pub struct Active {
    pub dim: DimId,
    pub at: Where,
}

#[derive(Clone, Copy)]
pub enum Where {
    Axis(AxisId),
    Element(u32),
}

impl Where {
    pub fn index(self) -> Index {
        match self {
            Where::Axis(a) => Index::Axis(a),
            Where::Element(e) => Index::At(e),
        }
    }
}

/// The tree of a clause's text that holds in a phase, and whether that is its
/// initial equation.
type Tree = (NodeId, bool);

impl Lower<'_> {
    /// Begins an equation of `me`: for every element of `dims`, or for one.
    pub fn start(&mut self, scope: u32, me: VarId, dims: &[Axis], element: Option<u32>) -> Context {
        let (all, at): (_, Vec<Where>) = match element {
            None => (
                dims.to_vec(),
                (0..dims.len()).map(|a| Where::Axis(a as AxisId)).collect(),
            ),
            Some(e) => (
                Vec::new(),
                point(e, dims).into_iter().map(Where::Element).collect(),
            ),
        };
        self.axes = Axes {
            taken: set_of(all.len()),
            all,
            ..Axes::default()
        };
        // A port of a module is in the module's scope and its equation in the
        // one around it: both are in one expansion.
        let outer = self.flat.scopes[self.flat.var(me).scope as usize]
            .outer
            .len();
        let active = at[outer..]
            .iter()
            .zip(&dims[outer..])
            .map(|(&at, d)| Active { dim: d.dim, at })
            .collect();
        let outer = at[..outer].iter().map(|at| at.index()).collect();
        Context {
            scope,
            me,
            outer,
            active,
            lagged: false,
            on: None,
            alone: false,
        }
    }

    /// The equation that was being lowered, for every element of `var` or for
    /// one.
    pub fn equation(&mut self, var: VarId, element: Option<u32>, x: ExprId) -> Equation {
        let outer = self.flat.var(var).dims.len() as u32;
        let (target, outer) = element.map_or((Target::All, outer), |e| (Target::One(e), 0));
        Equation {
            var,
            target,
            axes: self.axes.all.clone(),
            outer,
            x,
            written: false,
            text: self.text,
        }
    }

    pub fn keep(&mut self, equations: Vec<Equation>) -> Range {
        let first = self.flat.equations.len() as u32;
        self.flat.equations.extend(equations);
        (first, self.flat.equations.len() as u32)
    }

    /// Lowers the equations of a variable that a model has, or says what is
    /// wrong with it as it is written, whatever kind it is.
    ///
    /// But what nothing reads stops no model: the text of a variable that is
    /// bound to something outside, and a table that is none, of which it is
    /// said where it is used ([`Lower::table_access`]).
    pub fn lower_var(&mut self, v: VarId) {
        let var = self.flat.var(v);
        let s = &self.flat.scopes[var.scope as usize];
        let (model, i) = (s.model, (v.0 - s.first) as usize);
        if var.class == Class::Broken {
            return;
        }
        let is_bound = s.bound.contains(&(i as u32));
        let has_own = var.class == Class::Value && !is_bound;
        let is_table = var.class == Class::Table;
        let conveyors = &self.models[model].conveyors;
        let is_unread = is_bound || conveyors.is_unread(i as u32);
        let is_driven = conveyors.drive(i as u32);
        let stops = |(text, wrong): &&Failed| {
            !(is_unread && text.is_some() || is_table && wrong.kind == FindingKind::Table)
        };
        let faults = self.faults_of(v);
        let mut wrong: Vec<Failed> = faults.iter().filter(stops).cloned().collect();
        if is_driven {
            // Its conveyor has a use for its equation, and writes those that it
            // has then.
            if !is_unread {
                self.given(v);
            }
        } else if faults.is_empty() && has_own {
            wrong = self.equations_of(v, model, i).err().unwrap_or_default();
        }
        for (text, wrong) in wrong {
            self.report(v, text, &wrong);
        }
    }

    fn equations_of(&mut self, v: VarId, model: usize, i: usize) -> Result<(), Vec<Failed>> {
        let (class, (equations, initial)) = match &self.models[model].vars[i].kind {
            VarKind::Conveyor => return self.conveyor(v, model, i),
            VarKind::Stock(inflows, outflows) => {
                let (inflows, outflows) = (inflows.clone(), outflows.clone());
                let main = self.clauses(v, model, i, false);
                self.text = None;
                let net = self.net_flow(v, &inflows, &outflows);
                let net = net.map(|n| vec![n]).map_err(|f| vec![(None, f)]);
                (Class::Stock, self.keep_both(net, Some(main))?)
            }
            _ => (Class::Value, self.value_equations(v, model, i)?),
        };
        let var = &mut self.flat.vars[v.0 as usize];
        (var.class, var.equations, var.initial) = (class, equations, initial);
        Ok(())
    }

    /// The equations of a value, and those that hold as the run starts if they are
    /// others.
    pub fn value_equations(
        &mut self,
        v: VarId,
        model: usize,
        i: usize,
    ) -> Result<(Range, Range), Vec<Failed>> {
        let clauses = &self.models[model].vars[i].clauses;
        let has_initial = clauses.iter().any(|c| c.initial.is_some());
        let main = self.clauses(v, model, i, false);
        let initial = has_initial.then(|| self.clauses(v, model, i, true));
        self.keep_both(main, initial)
    }

    fn keep_both(
        &mut self,
        equations: Result<Vec<Equation>, Vec<Failed>>,
        initial: Option<Result<Vec<Equation>, Vec<Failed>>>,
    ) -> Result<(Range, Range), Vec<Failed>> {
        match (equations, initial.transpose()) {
            (Ok(equations), Ok(initial)) => {
                let equations = self.keep(equations);
                Ok((equations, initial.map_or((0, 0), |e| self.keep(e))))
            }
            (equations, initial) => {
                let mut wrong = equations.err().unwrap_or_default();
                wrong.extend(initial.err().unwrap_or_default());
                Err(wrong)
            }
        }
    }

    fn net_flow(&mut self, v: VarId, inflows: &[Sym], outflows: &[Sym]) -> Lowered<Equation> {
        let (scope, dims) = (self.flat.var(v).scope, self.flat.var(v).dims.clone());
        let cx = self.start(scope, v, &dims, None);
        let mut sides = [None, None];
        for (side, flows) in sides.iter_mut().zip([inflows, outflows]) {
            for &f in flows {
                let f = self.resolve(scope, f, Span::default())?;
                let x = if self.is_of_conveyor(f) {
                    self.all_of(&cx, f)?
                } else {
                    self.reference(&cx, f, None, Read::Each, Pairing::Full, Span::default())?
                };
                *side = Some(side.map_or(x, |sum| self.flat.exprs.binary(Binary::Add, sum, x)));
            }
        }
        let exprs = &mut self.flat.exprs;
        let x = match sides {
            [Some(i), None] => i,
            [Some(i), Some(o)] => exprs.binary(Binary::Sub, i, o),
            [None, Some(o)] => {
                let zero = exprs.number(0.0);
                exprs.binary(Binary::Sub, zero, o)
            }
            [None, None] => exprs.number(0.0),
        };
        Ok(self.equation(v, None, x))
    }

    /// What flows into an array of conveyors or out of one, as a stock takes it:
    /// over the stock's dimensions, and all of it along any that the stock has not.
    ///
    /// Stella lets such a flow join a stock that is not arrayed, as the infections
    /// and the deaths in test/conveyors/covid19_severity.stmx do. That it is summed is
    /// unverified: nothing says so, but nothing else keeps what flows. Of a flow with
    /// no conveyor at either end that is refused, as Vensim does.
    pub fn all_of(&mut self, cx: &Context, f: VarId) -> Lowered<ExprId> {
        let whole =
            |l: &mut Self| l.reference(cx, f, None, Read::Each, Pairing::Full, Span::default());
        // A flow over a dimension that the stock's is only a part of is over one
        // that the stock has, and is not to be added up.
        let own = self.flat.var(cx.me).dims.len();
        if self.flat.var(f).dims.len() <= own {
            return whole(self);
        }
        let (x, inner) = self
            .under(|l| l.reference(cx, f, None, Read::Through, Pairing::Full, Span::default()))?;
        let along = inner.axes();
        self.give_back(along);
        if along == 0 || self.flat.exprs.axes(x) & !along != set_of(own) {
            return whole(self);
        }
        Ok(self.flat.exprs.push(Op::Reduce(Reducer::Sum, along, x)))
    }

    /// The equations of a variable, or those that hold as the run starts: one
    /// for the whole of it where that is how it is written, else one for each
    /// element.
    pub fn clauses(
        &mut self,
        v: VarId,
        model: usize,
        i: usize,
        initial: bool,
    ) -> Result<Vec<Equation>, Vec<Failed>> {
        // What holds as the run starts is the equation where nothing else is
        // said.
        let pick = |c: &super::models::Clause| match c.initial {
            Some(n) if initial => Some((n, true)),
            _ => c.equation.map(|n| (n, false)),
        };
        let clauses: Vec<(Option<u32>, Option<Tree>)> = self.models[model].vars[i]
            .clauses
            .iter()
            .map(|c| (c.element, pick(c)))
            .collect();
        let var = self.flat.var(v);
        let (scope, dims, len, tables) = (var.scope, var.dims.clone(), var.len, var.tables);
        // One table with no points yet is as good as none: the equation stands.
        let tables = if self.is_one_empty(tables) {
            (0, 0)
        } else {
            tables
        };
        let all = clauses
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| c.0.is_none());
        let rest = all.and_then(|(k, c)| c.1.map(|(n, initial)| (n, (k, initial))));
        if clauses.iter().all(|c| c.0.is_none()) {
            let Some((n, text)) = rest else {
                let wrong = Fault::of_all(FindingKind::NoEquation, "the variable has no equation");
                return Err(vec![(None, wrong)]);
            };
            self.text = Some(text_of(v, text));
            let cx = self.start(scope, v, &dims, None);
            let mut x = self
                .expression(&cx, n, Read::Each)
                .map_err(|f| vec![(Some(text), f)])?;
            if tables.1 > 0 {
                let own: Vec<Index> = (0..dims.len()).map(|a| Index::Axis(a as AxisId)).collect();
                x = self.look_up_own(v, &own, x);
            }
            let written = tables.1 == 0 && self.has_no_call(n);
            if written && let Some(numbers) = self.numbers(v, x, &dims) {
                return Ok(numbers);
            }
            return Ok(vec![Equation {
                written,
                ..self.equation(v, None, x)
            }]);
        }
        // An expansion has the variable's own elements once for each of the
        // equation it is in.
        let own: u32 = self.models[model].vars[i]
            .dims
            .iter()
            .map(|d| d.len)
            .product();
        let mut chosen = vec![rest; own as usize];
        for (k, &(element, equation)) in clauses.iter().enumerate() {
            if let (Some(e), Some((n, initial))) = (element, equation) {
                chosen[e as usize] = Some((n, (k, initial)));
            }
        }
        let mut equations = Vec::with_capacity(len as usize);
        let mut wrong: Vec<Failed> = Vec::new();
        for e in 0..len {
            let cx = self.start(scope, v, &dims, Some(e));
            let of = chosen[(e % own) as usize];
            self.text = of.map(|(_, text)| text_of(v, text));
            let mut x = match of {
                // What is wrong with a text is said once, whatever it is for.
                Some((_, text)) if wrong.iter().any(|w| w.0 == Some(text)) => continue,
                Some((n, text)) => match self.expression(&cx, n, Read::Each) {
                    Ok(x) => x,
                    Err(f) => {
                        wrong.push((Some(text), f));
                        continue;
                    }
                },
                None => self.flat.exprs.number(0.0),
            };
            let table = if tables.1 == 1 { 0 } else { e };
            if tables.1 > 0 && !self.flat.tables[(tables.0 + table) as usize].x.is_empty() {
                let own: Vec<Index> = point(e, &dims).into_iter().map(Index::At).collect();
                x = self.look_up_own(v, &own, x);
            }
            equations.push(Equation {
                // An element with no equation is the number 0.
                written: chosen[(e % own) as usize].is_none_or(|(n, _)| self.has_no_call(n)),
                ..self.equation(v, Some(e), x)
            });
        }
        if let Some((n, text)) = rest
            && !chosen.iter().flatten().any(|c| c.1 == text)
            && let Some(f) = self.wrong_anywhere(v, n, text)
        {
            wrong.push((Some(text), f));
        }
        if wrong.is_empty() {
            Ok(equations)
        } else {
            Err(wrong)
        }
    }

    /// What is wrong with the equation for the elements that have none of their
    /// own, where each has one: it is no part of the model, but a person sees it.
    ///
    /// Which elements it would be for nobody says, and what it reads may have
    /// those alone (`x[Part]` in test/test-models/tests/except_multiple). So of
    /// its dimensions nothing is said, but of a name that nothing has, and of a
    /// call that no function takes.
    fn wrong_anywhere(&mut self, v: VarId, n: NodeId, text: (usize, bool)) -> Option<Box<Fault>> {
        let var = self.flat.var(v);
        let (scope, dims, len) = (var.scope, var.dims.clone(), var.len);
        self.text = Some(text_of(v, text));
        for e in 0..len {
            let flat = &self.flat;
            let made = (flat.vars.len(), flat.scopes.len(), flat.equations.len());
            let warnings = flat.warnings.len();
            let (todo, hidden, size) = (self.todo.len(), self.hidden, self.size);
            let cx = self.start(scope, v, &dims, Some(e));
            let x = self.expression(&cx, n, Read::Each);
            // Nothing uses what was made on the way, and what is told of a model that
            // runs is not told of what is no part of it.
            self.flat.warnings.truncate(warnings);
            self.flat.vars.truncate(made.0);
            self.flat.scopes.truncate(made.1);
            self.flat.equations.truncate(made.2);
            self.todo.truncate(todo);
            (self.hidden, self.size) = (hidden, size);
            let Err(wrong) = x else {
                return None;
            };
            if matches!(
                wrong.kind,
                FindingKind::UnknownVariable
                    | FindingKind::UnknownFunction
                    | FindingKind::UnknownDimension
                    | FindingKind::Arguments
            ) {
                return Some(wrong);
            }
        }
        None
    }

    /// Whether a tree has no call of a function in it. `MODULO` is an operator
    /// by another name, and `PI`, `INF` and the size of a dimension are numbers
    /// by theirs.
    fn has_no_call(&self, n: NodeId) -> bool {
        let all = |ns: &[NodeId]| ns.iter().all(|&n| self.has_no_call(n));
        match self.ast.node(n) {
            Node::Number(_) | Node::Name(_) | Node::Star | Node::StarOf(_) | Node::Position(_) => {
                true
            }
            Node::Negate(a) | Node::Plus(a) | Node::Not(a) | Node::Transpose(a) => all(&[a]),
            Node::Binary(..) => all(&self.ast.terms(n)),
            Node::Range(a, b) => all(&[a, b]),
            Node::If(a, b, c) => all(&[a, b, c]),
            Node::Index(_, subscripts) => all(self.ast.list(subscripts)),
            Node::List(_) => false,
            Node::Call(f, args) => match (Function::from_sym(f), self.ast.list(args)) {
                (Some(Function::Modulo | Function::Pi | Function::Inf), args) => all(args),
                (Some(Function::Size), &[of]) => {
                    matches!(self.ast.node(of), Node::Name(s) if self.flat.dims.named(s).is_some())
                }
                _ => false,
            },
        }
    }

    /// An equation for each element of an array where the one for all of them
    /// is a number at each, by the element's position: then every one is a number
    /// that is there from the start, and that a run may be given another of.
    fn numbers(&mut self, v: VarId, x: ExprId, dims: &[Axis]) -> Option<Vec<Equation>> {
        /// An array of more is worked out like any other. An equation for each
        /// element of a large one would be more memory than the array.
        const MOST: u64 = 10_000;
        if self.flat.exprs.axes(x) == 0 || points(dims, set_of(dims.len())) > MOST {
            return None;
        }
        let len = dims.iter().map(|d| d.len).product();
        let value = |e: u32| {
            let at = point(e, dims);
            let along = |a: AxisId| at.get(a as usize).copied();
            self.flat.exprs.value_at(x, &self.flat.dims, &along)
        };
        let numbers = (0..len).map(value).collect::<Option<Vec<f64>>>()?;
        let one = |(e, number): (usize, f64)| Equation {
            var: v,
            target: Target::One(e as u32),
            axes: Vec::new(),
            outer: 0,
            x: self.flat.exprs.number(number),
            written: true,
            text: self.text,
        };
        Some(numbers.into_iter().enumerate().map(one).collect())
    }

    /// Whether a variable's tables are one that has no points.
    pub fn is_one_empty(&self, tables: (u32, u32)) -> bool {
        tables.1 == 1 && self.flat.tables[tables.0 as usize].x.is_empty()
    }

    /// `x` looked up in the variable's own table, the one at an element where
    /// each has its own.
    fn look_up_own(&mut self, v: VarId, element: &[Index], x: ExprId) -> ExprId {
        let shared = self.flat.var(v).tables.1 == 1;
        let access = self.flat.exprs.access(if shared { &[] } else { element });
        self.flat.exprs.push(Op::Lookup(None, v, access, x))
    }
}

/// One of the texts of a variable: a clause, and whether its initial equation.
fn text_of(var: VarId, (clause, initial): (usize, bool)) -> Text {
    Text {
        var,
        clause: clause as u32,
        initial,
    }
}

/// The position along each dimension of an element of the whole.
pub fn point(mut element: u32, dims: &[Axis]) -> Vec<u32> {
    let mut at = vec![0; dims.len()];
    for (at, d) in at.iter_mut().zip(dims).rev() {
        *at = element % d.len;
        element /= d.len;
    }
    at
}

/// An equation with outer axes fixed at a position each, `NONE` for one that goes
/// on being iterated: an equation for the elements that are left.
pub fn pin(flat: &mut Flat, equation: &Equation, at: &[u32]) -> Equation {
    let mut rest = Renumber([0; AXES]);
    let mut axes = Vec::new();
    // Where on the equation's outer axes each point that is left is.
    let mut left = vec![0];
    for (a, axis) in equation.axes.iter().enumerate() {
        let position = at.get(a).copied().unwrap_or(NONE);
        if position == NONE {
            rest.0[a] = axes.len() as AxisId;
            axes.push(*axis);
        }
        if a < at.len() {
            let len = axis.len;
            left = match position {
                NONE => left
                    .iter()
                    .flat_map(|p| (0..len).map(move |i| p * len + i))
                    .collect(),
                i => left.iter().map(|p| p * len + i).collect(),
            };
        }
    }
    let x = flat.exprs.copy(
        equation.x,
        &mut Pin {
            at,
            rest,
            dims: &flat.dims,
        },
    );
    let elements: Vec<u32> = left
        .into_iter()
        .map(|p| flat.element(equation, p))
        .collect();
    let outer = at.iter().filter(|&&p| p == NONE).count() as u32;
    let target = if outer == 0 {
        Target::One(elements[0])
    } else {
        flat.parts.push(elements);
        Target::Part(flat.parts.len() as u32 - 1)
    };
    Equation {
        var: equation.var,
        target,
        axes,
        outer,
        x,
        written: false,
        text: equation.text,
    }
}
