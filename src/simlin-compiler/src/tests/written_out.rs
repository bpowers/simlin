// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The same model twice: with arrays, and written out with a variable for each
//! element, which has no array in it anywhere.
//!
//! The models are random and small. Between them they have what makes arrays
//! hard: elements that wait for each other, in one variable or through others
//! or by a second name; equations for each element, in one form and not;
//! subscripts that move, reductions in reductions, and functions with a state.
//! Many go round in a circle, and then both have to be refused for that. In some
//! a variable is in a module, or an expression in a function that is called,
//! which written out is all the same. One in four has conveyors, each with its
//! options and some fed by another.

use std::cell::RefCell;

use super::*;

/// Numbers that look random and are the same every time.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }

    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

type Element = &'static str;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dim {
    D,
    E,
    /// A part of `D`.
    P,
    /// The elements of `D` in another order.
    F,
    /// Of other elements, each mapped to one of `D`.
    G,
    /// Of numbered elements, another of as many, and a part of the first.
    N,
    O,
    M,
}

use Dim::{D, E, F, G, M, N, O, P};

impl Dim {
    fn elements(self) -> &'static [Element] {
        match self {
            D => &["a", "b", "c"],
            E => &["p", "q"],
            P => &["b", "c"],
            F => &["c", "a", "b"],
            G => &["i", "j", "k"],
            N | O => &["1", "2", "3"],
            M => &["1", "2"],
        }
    }

    fn place(self, e: Element) -> usize {
        let at = self.elements().iter().position(|x| *x == e);
        at.expect("only what the dimension has is asked for")
    }

    /// Whether every element of this is one of another's too.
    fn is_in(self, other: Dim) -> bool {
        self.elements().iter().all(|e| other.elements().contains(e))
    }

    /// The element of this one of the equation's that a star over another dimension
    /// is lined up with at `e`: that of its name, or that it is mapped to.
    fn lined_up(self, other: Dim, e: Element) -> Option<Element> {
        const MAPPED: [(Element, Element); 3] = [("i", "b"), ("j", "c"), ("k", "a")];
        let element = match (self, other) {
            (D | P | F, G) => MAPPED.iter().find(|m| m.1 == e)?.0,
            (G, D) => MAPPED.iter().find(|m| m.0 == e)?.1,
            (D | F, D | F) | (N | O, N | O) => e,
            _ if self == other => e,
            _ => return None,
        };
        Some(element)
    }

    fn goes_with(self, other: Dim) -> bool {
        self.lined_up(other, self.elements()[0]).is_some()
    }

    fn next(self, e: Element, by: i32) -> Option<Element> {
        let at = self.place(e).checked_add_signed(by as isize)?;
        self.elements().get(at).copied()
    }
}

/// How a read finds its element along one dimension.
#[derive(Clone, Debug)]
enum Ix {
    /// By an axis of the equation.
    Own(usize),
    /// A star where one value belongs, over a dimension that goes with an axis of
    /// the equation: at the element that goes with the equation's.
    Lined(usize, Dim),
    Beside(usize, i32),
    /// Each, in a reduction.
    Each(Dim),
    At(Element),
    /// By a number that is worked out as the model runs.
    Found(Box<X>),
}

#[derive(Clone, Debug)]
enum X {
    Text(String),
    /// The place of an axis of the equation.
    Place(usize),
    Read(usize, Vec<Ix>),
    /// An operator, or a function with what comes after its argument.
    Two(&'static str, Box<[X; 2]>),
    Call(&'static str, Box<X>, &'static str),
    /// One or the other as the first is more than the second.
    If(Box<[X; 4]>),
    Reduce(&'static str, Box<X>),
    /// What a slat of a conveyor holds, by its number.
    Slat(usize, Vec<Ix>, usize),
    /// A reduction of a read, which goes along the dimension at a place of its
    /// subscripts from one end to another that the model works out.
    Ranged(&'static str, usize, Vec<Ix>, usize, Box<[X; 2]>),
    /// `VECTOR SELECT` of a value where another is more than 1.
    Select(Box<[X; 2]>),
    /// `VECTOR ELM MAP` from an element of a variable, which in a reduction can
    /// be another for each term.
    Offset(usize, Vec<Ix>, Box<X>),
    /// `RANK` of an expression along the equation's last dimension, or in a
    /// reduction of a read along the last that it goes through.
    Rank(Box<X>, Option<Dim>),
    /// `VECTOR SORT ORDER` of an expression along the equation's last dimension.
    Sort(Box<X>),
}

fn two(op: &'static str, a: X, b: X) -> X {
    X::Two(op, Box::new([a, b]))
}

struct Var {
    name: String,
    dims: Vec<Dim>,
    /// An equation for each element, or one for all, and maybe another that
    /// holds as the run starts.
    equations: Vec<X>,
    initial: Option<X>,
    belt: Option<Belt>,
}

/// What a conveyor has. The variables after it are what it starts with, what flows
/// in, its leak and what flows out.
struct Belt {
    /// Where its own inflow is put, and what is so of its leak.
    marks: [&'static str; 2],
    /// What another conveyor lets go and this one takes, and where that is put.
    fed: Option<(usize, &'static str)>,
    /// The options that are equations, and then those that are not.
    options: Vec<(&'static str, X)>,
    others: Vec<&'static str>,
}

/// Where a written-out equation is: at an element of each of the equation's
/// axes, and in a reduction at one of each of those that it goes along.
#[derive(Clone, Default)]
struct Point {
    own: Vec<Element>,
    each: Vec<(Dim, Element)>,
}

struct Model {
    random: Random,
    clock: String,
    vars: Vec<Var>,
    stocks: Vec<usize>,
    /// What is written out for 0 where arrays have a condition of their own.
    /// With `zero`, a variable, everything is waited for that arrays wait for:
    /// an arm that a condition on numbers never takes is not, and an array
    /// function waits for all it is given.
    zero: &'static str,
    /// Whether `P` is declared to be of `D`, and its elements have the numbers
    /// they have there.
    of_whole: bool,
    /// The variable that is in a module.
    in_module: Option<usize>,
    /// Whether what is made now is part of a line that a function sorts or ranks.
    in_line: bool,
    /// Reductions that are to be variables of their own, by what they are
    /// written out as, and their names.
    nodes: Option<RefCell<Vec<(String, String)>>>,
    /// Whether it is made for its loops: with more stocks, which anything can
    /// read, and without what is not scored as it is written out
    /// ([`X::is_scored_as_written`]).
    for_loops: bool,
}

/// Every way to take one element of each of some dimensions, the last fastest.
fn points(dims: &[Dim]) -> Vec<Vec<Element>> {
    dims.iter().fold(vec![vec![]], |all, d| {
        let with = |p: &Vec<Element>| {
            let p = p.clone();
            d.elements().iter().map(move |e| [&p[..], &[*e]].concat())
        };
        all.iter().flat_map(with).collect()
    })
}

/// The dimensions a reduction of `x` goes along, in the order they are met.
fn along(x: &X, out: &mut Vec<Dim>) {
    match x {
        X::Text(_) | X::Place(_) | X::Reduce(..) | X::Ranged(..) | X::Select(_) | X::Sort(_) => {}
        X::Read(_, ix) | X::Offset(_, ix, _) | X::Slat(_, ix, _) => {
            for i in ix {
                match i {
                    Ix::Each(d) if !out.contains(d) => out.push(*d),
                    Ix::Found(x) => along(x, out),
                    _ => {}
                }
            }
            if let X::Offset(_, _, by) = x {
                along(by, out);
            }
        }
        X::Rank(x, _) => along(x, out),
        X::Two(_, xs) => xs.iter().for_each(|x| along(x, out)),
        X::If(xs) => xs.iter().for_each(|x| along(x, out)),
        X::Call(_, x, _) => along(x, out),
    }
}

impl Model {
    fn new(seed: u64, for_loops: bool) -> Model {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let dt = random.pick(&["1", "0.5"]);
        let has_belts = !for_loops && random.one_in(4);
        // What is on a conveyor goes from step to step, by Euler's method alone.
        let methods = if has_belts { 1 } else { 4 };
        let method = ["", "", " rk2", " rk4"][random.below(methods)];
        let of_whole = random.one_in(2);
        let mut m = Model {
            random,
            clock: format!("run 0 to 3 by {dt}{method}"),
            vars: Vec::new(),
            stocks: Vec::new(),
            zero: "0",
            of_whole,
            in_module: None,
            in_line: false,
            nodes: for_loops.then(RefCell::default),
            for_loops,
        };
        // First the variables there are, so that an equation can read any.
        let add = |m: &mut Model, name: String, dims: &[Dim]| {
            m.vars.push(Var {
                name,
                dims: dims.to_vec(),
                equations: Vec::new(),
                initial: None,
                belt: None,
            });
        };
        add(&mut m, "k".into(), &[]);
        add(&mut m, "c".into(), &[D]);
        let shapes: [&[Dim]; 19] = [
            &[],
            &[],
            &[],
            &[D],
            &[D],
            &[D],
            &[E],
            &[P],
            &[F],
            &[G],
            &[N],
            &[O],
            &[M],
            &[D, E],
            &[E, D],
            &[E, D],
            &[E, G],
            &[E, N],
            &[E, M],
        ];
        for i in 0..3 + m.random.below(4) {
            let dims = m.random.pick(&shapes);
            if has_belts && m.random.one_in(3) {
                for name in ["belt", "load", "in", "lost", "out"] {
                    add(&mut m, format!("{name}{i}"), dims);
                }
            } else if m.random.one_in(if for_loops { 2 } else { 5 }) {
                m.stocks.push(m.vars.len());
                add(&mut m, format!("s{i}"), dims);
                add(&mut m, format!("start{i}"), dims);
                add(&mut m, format!("flow{i}"), dims);
            } else {
                add(&mut m, format!("v{i}"), dims);
                if dims.len() == 1 && m.random.one_in(3) {
                    add(&mut m, format!("first{i}"), &[]);
                }
            }
        }
        for v in 0..m.vars.len() {
            m.vars[v].equations = match v {
                0 => vec![m.number()],
                1 => (0..3).map(|_| m.number()).collect(),
                _ if m.stocks.contains(&v) => Vec::new(),
                // What a stock starts at waits for none.
                _ if for_loops && m.vars[v].name.starts_with("start") => {
                    let c = X::Read(1, vec![Ix::At(m.random.pick(D.elements()))]);
                    vec![two("+", c, m.number())]
                }
                _ if m.vars[v].name.starts_with("out") => Vec::new(),
                _ if m.vars[v].name.starts_with("belt") => {
                    m.vars[v].belt = Some(m.belt(v));
                    Vec::new()
                }
                // There is never less than nothing on a conveyor, and nothing is
                // known of what goes on where there is no end of it.
                _ if ["load", "in"].iter().any(|n| m.vars[v].name.starts_with(n)) => {
                    let some =
                        |x| X::Call("MIN", Box::new(X::Call("ABS", Box::new(x), "")), ", 99");
                    m.equations(v).into_iter().map(some).collect()
                }
                _ => m.equations(v),
            };
            // What another is by a second name is that as the run starts too.
            let is_as_it_is = ["first", "load", "in"]
                .iter()
                .any(|n| m.vars[v].name.starts_with(n));
            if v > 1 && !is_as_it_is && m.vars[v].equations.len() == 1 && m.random.one_in(8) {
                m.vars[v].initial = Some(m.expression(v, 1, false));
            }
        }
        if !for_loops && m.random.one_in(4) {
            // A module is given what a conveyor holds, and not its slats.
            let has_slat =
                |var: &Var| format!("{:?}", (&var.equations, &var.initial)).contains("Slat");
            let fits = |v: &usize| m.vars[*v].name.starts_with('v') && !has_slat(&m.vars[*v]);
            m.in_module = (0..m.vars.len()).rfind(fits);
        }
        m
    }

    fn belt(&mut self, v: usize) -> Belt {
        // One or the other, and always some number, so that no run is stopped.
        let either = |m: &mut Model, more: &str, less: &str| {
            let x = m.expression(v, 1, false);
            let [one, more, less] = ["1", more, less].map(|t| X::Text(t.into()));
            X::If(Box::new([x, one, more, less]))
        };
        let length = two("+", either(self, "2", "1"), either(self, "1.5", "0"));
        let mut options = vec![("len", length)];
        for name in ["capacity", "limit"] {
            if self.random.one_in(3) {
                options.push((name, self.expression(v, 1, false)));
            }
        }
        // What leaves another conveyor of the same shape, and goes nowhere else.
        let is_fed = |b: usize| {
            let mut all = self.vars.iter().filter_map(|var| var.belt.as_ref()?.fed);
            all.any(|(from, _)| (b..b + 5).contains(&from))
        };
        let dims = &self.vars[v].dims;
        let mut before =
            (0..v).filter(|&b| self.vars[b].belt.is_some() && self.vars[b].dims == *dims);
        let fed = before
            .find(|&b| !is_fed(b))
            .map(|b| match self.random.below(3) {
                0 => (b + 3, "@source"),
                1 => (b + 3, ""),
                _ => (b + 4, ""),
            });
        if self.random.one_in(5) {
            options.push(("sample", either(self, "1", "0")));
        }
        if fed.is_none() && self.random.one_in(5) {
            options.push(("arrest", either(self, "1", "0")));
        }
        let others = ["discrete", "exponential", "ignore"];
        Belt {
            marks: [
                self.random.pick(&["", "", "@even", "@content"]),
                self.random
                    .pick(&["!", "!", "!0.5..1", "!0..0.4", "!whole"]),
            ],
            fed,
            options,
            others: others
                .into_iter()
                .filter(|_| self.random.one_in(4))
                .collect(),
        }
    }

    /// A conveyor as a person writes it, over its dimensions or at one element of
    /// each.
    fn conveyor(&self, v: usize, belt: &Belt, over: &[Dim], at: Option<&Point>) -> String {
        let own = at.map(|at| &at.own[..]).unwrap_or_default();
        let name = |v: usize| {
            own.iter()
                .fold(self.vars[v].name.clone(), |n, e| n + "_" + e)
        };
        let mut out = format!("{} + {}{}", name(v + 1), name(v + 2), belt.marks[0]);
        if let Some((from, mark)) = belt.fed {
            out += &format!(" + {}{mark}", name(from));
        }
        out += &format!(" - {} - {}{}", name(v + 4), name(v + 3), belt.marks[1]);
        for (option, x) in &belt.options {
            out += &format!(" | {option} {}", self.text(x, over, at));
        }
        out + &belt
            .others
            .iter()
            .map(|o| format!(" | {o}"))
            .collect::<String>()
    }

    fn number(&mut self) -> X {
        X::Text(self.random.pick(&["0", "0.5", "1", "2", "3", "7"]).into())
    }

    /// The equations of a variable: one for all, or one for each element.
    fn equations(&mut self, v: usize) -> Vec<X> {
        let dims = self.vars[v].dims.clone();
        if self.vars[v].name.starts_with("first") {
            let first = self.vars[v - 1].dims[0].elements()[0];
            return vec![X::Read(v - 1, vec![Ix::At(first)])];
        }
        // A second name for what another has, or for a part of it.
        if !dims.is_empty()
            && self.random.one_in(10)
            && let Some(w) = self.with_all_of(v, &dims)
        {
            return vec![X::Read(w, (0..dims.len()).map(Ix::Own).collect())];
        }
        let deep = 1 + self.random.below(3);
        if dims.is_empty() {
            return vec![self.expression(v, deep, false)];
        }
        match self.random.below(8) {
            // Each in one form, with what it reads its own.
            0..=2 if dims.len() == 1 => {
                let n = dims[0].elements().len();
                let form = self.random.below(4);
                let mut one = |e: usize| {
                    let mut x = || self.cell(v, e);
                    match form {
                        0 => two("*", x(), x()),
                        1 => two("+", two("*", x(), x()), x()),
                        2 => two("+", X::Call("ABS", Box::new(x()), ""), x()),
                        _ => X::If(Box::new([x(), x(), x(), x()])),
                    }
                };
                (0..n).map(&mut one).collect()
            }
            // The first, and then each by the one before or all of the row, along
            // one dimension or the other.
            3 | 4 if dims[0] != F => {
                let (first, other) = (
                    self.expression(v, deep, false),
                    self.expression(v, 1, false),
                );
                let k = self.random.below(dims.len());
                let mut ix: Vec<Ix> = (0..dims.len()).map(Ix::Own).collect();
                ix[k] = Ix::Beside(k, -1);
                let before = if dims.len() == 2 && self.random.one_in(2) {
                    ix[1 - k] = Ix::Each(dims[1 - k]);
                    X::Reduce(self.reducer(), Box::new(X::Read(v, ix)))
                } else {
                    X::Read(v, ix)
                };
                let by = two("+", two("*", before, X::Text("0.5".into())), other);
                let first_of = self.number_of(dims[k], dims[k].elements()[0]);
                let start = X::Text(first_of.to_string());
                vec![X::If(Box::new([X::Place(k), start, by, first]))]
            }
            5 if self.for_loops || self.random.one_in(2) => {
                let by = if self.random.one_in(2) {
                    self.cell(1, 0)
                } else {
                    self.read(v, false)
                };
                let by = X::Call("INT", Box::new(by), "");
                let by = self.near(by);
                vec![self.offset(v, false, by)]
            }
            5 => vec![self.ranged(v)],
            6 => match self.that_goes_with(v, &dims) {
                // Of something that is not the same for every element, and has
                // the equation's dimensions in their order, or others that go with
                // them.
                Some(w) => {
                    let over = self.vars[w].dims.clone();
                    let ix = over.iter().enumerate().map(|(axis, d)| {
                        if dims[axis] == *d && !self.random.one_in(3) {
                            Ix::Own(axis)
                        } else {
                            Ix::Lined(axis, *d)
                        }
                    });
                    let ix = ix.collect();
                    let own = self.called(X::Read(w, ix));
                    let is_sorted = !self.for_loops && self.random.one_in(3);
                    self.in_line = true;
                    let more = self.expression(v, if is_sorted { 0 } else { deep - 1 }, false);
                    self.in_line = false;
                    let line = Box::new(two("+", own, more));
                    vec![if is_sorted {
                        X::Sort(line)
                    } else {
                        X::Rank(line, None)
                    }]
                }
                None => vec![self.expression(v, deep, false)],
            },
            _ => vec![self.expression(v, deep, false)],
        }
    }

    /// A reduction of a read over a range that has the equation's element, or a
    /// number that changes, at an end.
    fn ranged(&mut self, me: usize) -> X {
        let X::Read(v, mut ix) = self.read(me, true) else {
            unreachable!("a read is one");
        };
        let at = self.random.below(ix.len());
        let d = self.vars[v].dims[at];
        ix[at] = Ix::Each(d);
        let own = self.vars[me].dims.iter().position(|own| *own == d);
        let mut end = |kinds| match (self.random.below(kinds), own) {
            (0 | 1, Some(axis)) => X::Place(axis),
            (0..=2, _) => two("+", X::Read(0, vec![]), X::Text("TIME".into())),
            _ => X::Text(self.random.pick(&["0", "1", "2.5", "9"]).into()),
        };
        // One that is written as two numbers does not change.
        let mut ends = Box::new([end(3), end(5)]);
        if self.random.one_in(2) {
            ends.swap(0, 1);
        }
        let f = self
            .random
            .pick(&["SUM", "MEAN", "MAX", "MIN", "STDDEV", "PROD", "SIZE"]);
        X::Ranged(f, v, ix, at, ends)
    }

    /// `x`, or a function of it that has a value for each element that it has.
    fn called(&mut self, x: X) -> X {
        match self.random.below(8) {
            0 => X::Call("PREVIOUS", Box::new(x), ""),
            1 => X::Call("INIT", Box::new(x), ""),
            2 => X::Call("SMTH1", Box::new(x), ", 2"),
            3 => X::Call("-ABS", Box::new(x), ""),
            4 => X::Call("MAX", Box::new(x), ", 2"),
            _ => x,
        }
    }

    /// `by`, or what is halfway to the number before it, which a map takes for
    /// the one that is further from 0.
    fn near(&mut self, by: X) -> X {
        if self.random.one_in(3) {
            two("-", by, X::Text("0.5".into()))
        } else {
            by
        }
    }

    /// A variable before `me` each of whose dimensions goes with one of these, the last
    /// with as many elements: a line is along that one.
    fn that_goes_with(&mut self, me: usize, dims: &[Dim]) -> Option<usize> {
        let goes = |w: &usize| {
            let own = &self.vars[*w].dims;
            let len = |dims: &[Dim]| dims.last().map(|d| d.elements().len());
            own.len() == dims.len()
                && len(own) == len(dims)
                && dims.iter().zip(own).all(|(d, own)| d.goes_with(*own))
        };
        let all: Vec<usize> = (0..me).filter(goes).collect();
        (!all.is_empty()).then(|| self.random.pick(&all))
    }

    /// The ranks of a variable of the equation's dimensions, where there is one,
    /// at the equation's element.
    fn own_row(&mut self, me: usize) -> X {
        let dims = self.vars[me].dims.clone();
        let of = (0..me).find(|&w| !dims.is_empty() && self.vars[w].dims == dims);
        let Some(w) = of else {
            return self.number();
        };
        let row = self.called(X::Read(w, (0..dims.len()).map(Ix::Own).collect()));
        X::Rank(Box::new(row), None)
    }

    /// Whether what is read has nothing to do with the last dimension of the equation
    /// of `me`, by that dimension's name.
    fn is_beside(&self, me: usize, read: &X) -> bool {
        let dims = &self.vars[me].dims;
        let last = dims.len() - 1;
        matches!(read, X::Read(_, ix) if ix.iter().all(|i| match i {
            Ix::Own(a) | Ix::Beside(a, _) => *a != last,
            Ix::Each(d) => *d != dims[last],
            _ => true,
        }))
    }

    /// A map by some offsets from the element that a read of a variable finds,
    /// which is the same at every time.
    fn offset(&mut self, me: usize, reduced: bool, by: X) -> X {
        let X::Read(v, mut ix) = self.read(me, reduced) else {
            unreachable!("a read is one");
        };
        for (i, d) in ix.iter_mut().zip(self.vars[v].dims.clone()) {
            if let Ix::Found(_) | Ix::Lined(..) = i {
                *i = Ix::At(self.random.pick(d.elements()));
            }
        }
        X::Offset(v, ix, Box::new(by))
    }

    /// A variable before `me` that has each of some dimensions in their order,
    /// or one that they are parts of.
    fn with_all_of(&mut self, me: usize, dims: &[Dim]) -> Option<usize> {
        let has = |w: &usize| {
            let own = &self.vars[*w].dims;
            own.len() == dims.len() && dims.iter().zip(own).all(|(d, own)| d.is_in(*own))
        };
        let all: Vec<usize> = (0..me).filter(has).collect();
        (!all.is_empty()).then(|| self.random.pick(&all))
    }

    /// The number of a dimension's element, read as a value.
    fn number_of(&self, d: Dim, e: Element) -> usize {
        let of = if d == P && self.of_whole { D } else { d };
        of.place(e) + 1
    }

    /// A variable to read from the equations of `me`: most of the time one that
    /// comes before it, so that not everything is a circle.
    fn pick_var(&mut self, me: usize, fits: impl Fn(&Model, usize) -> bool) -> usize {
        let end = if !self.for_loops && self.random.one_in(10) {
            self.vars.len()
        } else {
            me
        };
        let mut all: Vec<usize> = (0..end).filter(|&v| fits(self, v)).collect();
        if self.for_loops {
            let stocks = self.stocks.iter().copied();
            let stocks: Vec<usize> = stocks.filter(|&v| fits(self, v)).collect();
            // As often as all the others.
            let again = (all.len() / stocks.len().max(1)).max(1);
            (0..again).for_each(|_| all.extend(&stocks));
        }
        self.random.pick(&all)
    }

    /// One value for the equation of element `e` of `me`: often an element of
    /// its own that comes before, by itself or by a second name.
    fn cell(&mut self, me: usize, e: usize) -> X {
        match self.random.below(6) {
            0 => X::Text("TIME".into()),
            1 => self.number(),
            2 if e > 0
                && self.vars[me + 1..]
                    .first()
                    .is_some_and(|v| v.name.starts_with("first")) =>
            {
                X::Read(me + 1, vec![])
            }
            2 | 3 if e > 0 => {
                let own = self.vars[me].dims[0].elements();
                X::Read(me, vec![Ix::At(own[self.random.below(e)])])
            }
            _ => {
                let v = self.pick_var(me, |_, _| true);
                let dims = self.vars[v].dims.clone();
                let at = |d: &Dim| Ix::At(self.random.pick(d.elements()));
                X::Read(v, dims.iter().map(at).collect())
            }
        }
    }

    /// A read of some variable at each point of the equation of `me`, or in a
    /// reduction of some of its dimensions.
    fn read(&mut self, me: usize, reduced: bool) -> X {
        let over = self.vars[me].dims.clone();
        let v = self.pick_var(me, |m, v| !reduced || !m.vars[v].dims.is_empty());
        let mut ix = Vec::new();
        for d in self.vars[v].dims.clone() {
            let own: Vec<usize> = (0..over.len()).filter(|&a| over[a].is_in(d)).collect();
            let same = own.iter().copied().find(|&a| over[a] == d);
            // Beside a line there is as much of it as there is of the line.
            let fits = |a: usize| {
                let is_line = self.in_line && a + 1 == over.len();
                !is_line || over[a].elements().len() == d.elements().len()
            };
            let lined = (0..over.len()).find(|&a| !reduced && over[a].goes_with(d) && fits(a));
            ix.push(match self.random.below(10) {
                0..=4 if reduced => Ix::Each(match d {
                    D if self.random.one_in(3) => P,
                    N if self.random.one_in(3) => M,
                    _ => d,
                }),
                5 if same.is_some() => {
                    Ix::Beside(same.unwrap_or_default(), self.random.pick(&[-1, 1]))
                }
                6 => {
                    let by = [
                        two("+", X::Text("TIME".into()), X::Text("0.5".into())),
                        X::Read(0, vec![]),
                    ];
                    Ix::Found(Box::new(by[self.random.below(2)].clone()))
                }
                7 if let Some(a) = lined => Ix::Lined(a, d),
                0..=8 if !own.is_empty() => Ix::Own(self.random.pick(&own)),
                0..=8 if let Some(a) = lined => Ix::Lined(a, d),
                _ => Ix::At(self.random.pick(d.elements())),
            });
        }
        X::Read(v, ix)
    }

    /// Whether to read a slat, where what is read is a conveyor that does not
    /// change as the model runs.
    fn is_slat(&mut self, v: usize, ix: &[Ix]) -> bool {
        self.vars[v].name.starts_with("belt")
            && !ix.iter().any(|i| matches!(i, Ix::Found(_)))
            && self.random.one_in(3)
    }

    fn reducer(&mut self) -> &'static str {
        self.random
            .pick(&["SUM", "SUM", "MEAN", "MAX", "MIN", "STDDEV", "PROD"])
    }

    fn expression(&mut self, me: usize, deep: usize, reduced: bool) -> X {
        let places = self.vars[me].dims.iter().filter(|d| **d != F).count();
        if deep == 0 {
            return match self.random.below(8) {
                0 => X::Text("TIME".into()),
                1 => self.number(),
                2 if places == self.vars[me].dims.len() && places > 0 => {
                    X::Place(self.random.below(places))
                }
                _ => match self.read(me, reduced) {
                    X::Read(v, ix) if self.is_slat(v, &ix) => {
                        X::Slat(v, ix, 1 + self.random.below(4))
                    }
                    read => read,
                },
            };
        }
        let go = |m: &mut Model| m.expression(me, deep - 1, reduced);
        // Its loops are only what they are written out as without some of these.
        let kind = match self.random.below(14) {
            6..=10 if self.for_loops && reduced => 3,
            kind => kind,
        };
        if self.for_loops && kind < 3 {
            return two(self.random.pick(&["+", "-"]), go(self), go(self));
        }
        match kind {
            0..=2 => two(self.random.pick(&["+", "-", "plus"]), go(self), go(self)),
            3 | 4 => two("*", go(self), go(self)),
            5 => {
                let x = X::If(Box::new([go(self), go(self), go(self), go(self)]));
                // What is never taken is no part of a node.
                let taken = x.taken().filter(|_| self.for_loops).cloned();
                taken.unwrap_or(x)
            }
            6 if !self.for_loops && self.random.one_in(4) => X::Call("lag", Box::new(go(self)), ""),
            6 => X::Call("PREVIOUS", Box::new(go(self)), ", 2"),
            7 => X::Call("INIT", Box::new(go(self)), ""),
            8 => X::Call("SMTH1", Box::new(go(self)), ", 2"),
            9 => X::Call("EXP", Box::new(X::Call("-ABS", Box::new(go(self)), "")), ""),
            10 => {
                let by = [self.read(me, true), self.expression(me, deep - 1, true)];
                let mut dims = Vec::new();
                along(&by[0], &mut dims);
                if dims.is_empty() {
                    self.read(me, reduced)
                } else {
                    X::Select(Box::new(by))
                }
            }
            _ => {
                let x = match self.random.below(7) {
                    0 => {
                        let by = X::Call("INT", Box::new(self.read(me, true)), "");
                        let by = self.near(by);
                        self.offset(me, true, by)
                    }
                    2 => {
                        // Along the equation's last dimension, in a reduction
                        // that may be over the same one.
                        let row = self.own_row(me);
                        let each = self.read(me, true);
                        let op = self.random.pick(&["+", "*"]);
                        match row {
                            // In the line too a star is the reduction's.
                            X::Rank(own, None)
                                if self.random.one_in(2) && self.is_beside(me, &each) =>
                            {
                                X::Rank(Box::new(two(op, each, *own)), None)
                            }
                            row => two(op, each, row),
                        }
                    }
                    1 => {
                        let x = self.read(me, true);
                        match &x {
                            X::Read(_, ix) => match ix.last() {
                                Some(&Ix::Each(d)) => {
                                    let row = self.called(x);
                                    let ranks = X::Rank(Box::new(row), Some(d));
                                    if self.random.one_in(4) {
                                        X::Rank(Box::new(self.called(ranks)), Some(d))
                                    } else {
                                        ranks
                                    }
                                }
                                _ => x,
                            },
                            _ => x,
                        }
                    }
                    _ => self.expression(me, deep - 1, true),
                };
                let mut dims = Vec::new();
                along(&x, &mut dims);
                // One that goes along nothing is no reduction.
                if dims.is_empty() {
                    x
                } else {
                    let reducer = self.reducer();
                    // What one factor does goes by the sign of the others.
                    let x = if reducer == "PROD" && self.random.one_in(2) {
                        X::Call("-ABS", Box::new(x), "")
                    } else {
                        x
                    };
                    X::Reduce(reducer, Box::new(x))
                }
            }
        }
    }

    /// An expression as a person writes it over the dimensions of its equation,
    /// or at one point of them.
    fn text(&self, x: &X, over: &[Dim], at: Option<&Point>) -> String {
        let go = |x: &X| self.text(x, over, at);
        let zero = self.zero;
        match x {
            X::Text(t) => t.clone(),
            // The model's own functions are what they stand for.
            X::Two("plus", xs) if at.is_none() => format!("plus({}, {})", go(&xs[0]), go(&xs[1])),
            X::Two("plus", xs) => format!("({} + {})", go(&xs[0]), go(&xs[1])),
            X::Call("lag", x, _) if at.is_some() => format!("PREVIOUS({}, 2)", go(x)),
            X::Two(op, xs) => format!("({} {op} {})", go(&xs[0]), go(&xs[1])),
            X::Call(f, x, rest) => format!("{f}({}{rest})", go(x)),
            X::If(xs) => {
                let [a, b, c, d] = xs.each_ref().map(go);
                format!("(IF {a} > {b} THEN {c} ELSE {d})")
            }
            X::Place(axis) => match at {
                None => format!("{:?}", over[*axis]),
                Some(at) => {
                    let number = self.number_of(over[*axis], at.own[*axis]);
                    format!("({number} + {zero})")
                }
            },
            X::Read(v, ix) => match at {
                None => self.reference(*v, ix, over),
                // Where one subscript finds no element there is none, whatever
                // the others come to as the model runs.
                Some(at) => {
                    let known: Vec<Ix> = ix
                        .iter()
                        .filter(|i| !matches!(i, Ix::Found(_)))
                        .cloned()
                        .collect();
                    match self.elements(&known, over, at) {
                        Some(_) => self.found(*v, ix, over, at, &mut Vec::new()),
                        // With where that is: a reduction of it is another at each
                        // element, though each is of nothing.
                        None => {
                            let own = known.iter().filter_map(|i| match i {
                                Ix::Own(a) | Ix::Lined(a, _) | Ix::Beside(a, _) => Some(*a),
                                _ => None,
                            });
                            own.fold(self.none(), |none, a| {
                                let number = self.number_of(over[a], at.own[a]);
                                format!("({none} + {number})")
                            })
                        }
                    }
                }
            },
            X::Slat(v, ix, n) => match at {
                None => {
                    let read = self.reference(*v, ix, over);
                    match read.strip_suffix(']') {
                        Some(read) => format!("{read},{n}]"),
                        None => format!("{read}[{n}]"),
                    }
                }
                Some(at) => match self.elements(ix, over, at) {
                    Some(_) => {
                        let belt = self.found(*v, ix, over, at, &mut Vec::new());
                        format!("{belt}[{n}]")
                    }
                    None => self.none(),
                },
            },
            X::Reduce(f, x) => {
                let Some(at) = at else {
                    return format!("{f}({})", go(x));
                };
                self.node(self.reduced(f, x, over, at))
            }
            X::Ranged(f, v, ix, k, ends) => {
                // In a subscript the equation's element is counted along what is
                // subscripted.
                let d = self.vars[*v].dims[*k];
                let end = |x: &X| match (x, at) {
                    (X::Place(axis), Some(at)) => {
                        format!("({} + {zero})", d.place(at.own[*axis]) + 1)
                    }
                    _ => go(x),
                };
                let (from, to) = (end(&ends[0]), end(&ends[1]));
                let Some(at) = at else {
                    let read = self.reference(*v, ix, over);
                    let (name, subscripts) = read.split_once('[').expect("it has subscripts");
                    let mut all: Vec<String> = subscripts
                        .trim_end_matches(']')
                        .split(',')
                        .map(String::from)
                        .collect();
                    all[*k] = format!("{from}:{to}");
                    return format!("{f}({name}[{}])", all.join(","));
                };
                // Of nothing where the range has none of it.
                let read = X::Read(*v, ix.clone());
                let each = self.each(&read, at);
                let terms: Vec<(String, String)> = each
                    .iter()
                    .map(|p| {
                        let e = p
                            .each
                            .iter()
                            .find(|e| e.0 == d)
                            .expect("it goes along it")
                            .1;
                        let n = format!("({} + {zero})", d.place(e) + 1);
                        let taken = format!("(NOT ({n} < INT({from})) AND {n} <= INT({to}))");
                        (taken, self.text(&read, over, Some(p)))
                    })
                    .collect();
                let all = |none: &str, x: &dyn Fn(&str) -> String| -> Vec<String> {
                    let one = |(taken, term): &(String, String)| {
                        format!("(IF {taken} THEN {} ELSE {none})", x(term))
                    };
                    terms.iter().map(one).collect()
                };
                let sum = |x: &dyn Fn(&str) -> String| format!("({})", all("0", x).join(" + "));
                let (count, whole) = (sum(&|_| "1".into()), sum(&|x| x.into()));
                match *f {
                    "SIZE" => count,
                    "SUM" => whole,
                    "PROD" => format!("({})", all("1", &|x| x.into()).join(" * ")),
                    "MEAN" => format!("({whole} / {count})"),
                    "STDDEV" => {
                        let mean = format!("({whole} / {count})");
                        let squares = sum(&|x| format!("({x} - {mean}) ^ 2"));
                        format!("SQRT({squares} / {count})")
                    }
                    _ => {
                        let none = if *f == "MAX" { "(-INF)" } else { "INF" };
                        let most = all(none, &|x| x.into())
                            .iter()
                            .fold(none.to_string(), |so_far, x| format!("{f}({x}, {so_far})"));
                        format!("(IF {count} > {zero} THEN {most} ELSE {})", self.none())
                    }
                }
            }
            X::Select(xs) => {
                let Some(at) = at else {
                    return format!(
                        "VECTOR SELECT({} > 1, {}, -1, 0, 0)",
                        go(&xs[0]),
                        go(&xs[1])
                    );
                };
                let both = two("+", xs[0].clone(), xs[1].clone());
                let each = self.each(&both, at);
                let pairs = each
                    .iter()
                    .map(|p| xs.each_ref().map(|x| self.text(x, over, Some(p))));
                let (mut any, mut sum) = ("0".to_string(), "0".to_string());
                for [by, x] in pairs {
                    any = format!("({any} + ({by} > 1 + {zero}))");
                    sum = format!("({sum} + (IF {by} > 1 + {zero} THEN {x} ELSE 0))");
                }
                self.node(format!("(IF {any} > {zero} THEN {sum} ELSE -1)"))
            }
            X::Offset(v, ix, by) => match at {
                None => format!(
                    "VECTOR ELM MAP({}, {})",
                    self.reference(*v, ix, over),
                    go(by)
                ),
                Some(at) => {
                    let by = go(by);
                    let whole = format!("(SIGN({by}) * INT(ABS({by}) + 0.5))");
                    self.node(self.counted(*v, ix, &whole, over, at))
                }
            },
            X::Rank(x, reduced) => {
                let Some(at) = at else {
                    return format!("RANK({}, 1)", go(x));
                };
                self.node(self.ranked(x, *reduced, over, at))
            }
            X::Sort(x) => {
                let Some(at) = at else {
                    return format!("VECTOR SORT ORDER({}, 1)", go(x));
                };
                // The number, from 0 on, of the one whose rank is this element's own
                // place.
                let d = over[over.len() - 1];
                let place = d.place(at.own[at.own.len() - 1]) + 1;
                let one = |(n, e): (usize, &Element)| {
                    let mut there = at.clone();
                    *there.own.last_mut().expect("it has a dimension") = e;
                    let rank = self.ranked(x, None, over, &there);
                    format!("(IF {rank} = {place} THEN {n} ELSE 0)")
                };
                let all: Vec<String> = d.elements().iter().enumerate().map(one).collect();
                let rank = self.ranked(x, None, over, at);
                format!(
                    "(IF {rank} <> (0/0) THEN {} ELSE {})",
                    all.join(" + "),
                    self.none()
                )
            }
        }
    }

    /// The rank of `x` at a point, along the equation's last dimension or one of a
    /// reduction's.
    fn ranked(&self, x: &X, reduced: Option<Dim>, over: &[Dim], at: &Point) -> String {
        let zero = self.zero;
        // The row is of those that differ in the last dimension alone.
        let d = reduced.unwrap_or_else(|| over[over.len() - 1]);
        let place = |p: &Point| match reduced {
            Some(d) => p.each.iter().find(|e| e.0 == d).map(|e| e.1),
            None => p.own.last().copied(),
        };
        let me = place(at).expect("it is at an element");
        let one = |e: Element| {
            let mut at = at.clone();
            if reduced.is_some() {
                at.each.retain(|p| p.0 != d);
                at.each.push((d, e));
            } else {
                *at.own.last_mut().expect("it has a dimension") = e;
            }
            self.text(x, over, Some(&at))
        };
        let mine = one(me);
        let others = d.elements().iter().filter(|e| **e != me);
        let before = others.map(|e| {
            // Of two that are equal the one that is listed first is,
            // and what is no number comes last.
            let (other, listed) = (one(e), d.place(e) < d.place(me));
            let (sign, last) = if listed {
                ("<=", "1".into())
            } else {
                ("<", format!("({other} <> (0/0))"))
            };
            format!(" + (IF {mine} = (0/0) THEN {last} ELSE ({other} {sign} {mine}))")
        });
        let rank = format!("(1{})", before.collect::<String>());
        // A row with no number in it has no order.
        let numbers = d
            .elements()
            .iter()
            .map(|e| format!("({} <> (0/0))", one(e)));
        let numbers: Vec<String> = numbers.collect();
        format!(
            "(IF {} > {zero} THEN {rank} ELSE {})",
            numbers.join(" + "),
            self.none()
        )
    }

    /// A reduction of `x` at a point.
    fn reduced(&self, f: &str, x: &X, over: &[Dim], at: &Point) -> String {
        let all: Vec<String> = self
            .each(x, at)
            .iter()
            .map(|p| self.text(x, over, Some(p)))
            .collect();
        let sum = |xs: &[String]| format!("({})", xs.join(" + "));
        let n = all.len();
        match f {
            "SUM" => sum(&all),
            "PROD" => format!("({})", all.join(" * ")),
            "MEAN" => format!("({} / {n})", sum(&all)),
            "STDDEV" => {
                let mean = format!("({} / {n})", sum(&all));
                let squares: Vec<String> =
                    all.iter().map(|x| format!("({x} - {mean}) ^ 2")).collect();
                format!("SQRT({} / {n})", sum(&squares))
            }
            _ => {
                let none = if f == "MAX" { "(-INF)" } else { "INF" };
                all.iter()
                    .fold(none.to_string(), |so_far, x| format!("{f}({x}, {so_far})"))
            }
        }
    }

    /// The name of a reduction, if those have names.
    fn node(&self, text: String) -> String {
        let Some(nodes) = &self.nodes else {
            return text;
        };
        let mut nodes = nodes.borrow_mut();
        if let Some((_, name)) = nodes.iter().find(|n| n.0 == text) {
            return name.clone();
        }
        let name = format!("node_{}", nodes.len());
        nodes.push((text, name.clone()));
        name
    }

    /// The element of a variable that is `by` on from the one some subscripts
    /// find at a point.
    fn counted(&self, v: usize, ix: &[Ix], by: &str, over: &[Dim], at: &Point) -> String {
        let var = &self.vars[v];
        let Some(from) = self.elements(ix, over, at) else {
            // From no element there is nowhere to count, but the count is waited
            // for.
            return format!("({} + {by})", self.none());
        };
        let all = points(&var.dims);
        let from = all.iter().position(|e| *e == from).unwrap_or_default() as i32;
        all.iter().enumerate().fold(self.none(), |other, (k, e)| {
            let name = e.iter().fold(var.name.clone(), |n, e| n + "_" + e);
            let away = k as i32 - from;
            format!(
                "(IF {by} = {away} + {} THEN {name} ELSE {other})",
                self.zero
            )
        })
    }

    /// A variable with its subscripts, as a person writes it.
    fn reference(&self, v: usize, ix: &[Ix], over: &[Dim]) -> String {
        let index = |i: &Ix, d: Dim| match i {
            Ix::Own(a) => format!("{:?}", over[*a]),
            Ix::Lined(..) => "*".into(),
            Ix::Beside(a, by) => format!("{:?} + {by}", over[*a]),
            Ix::Each(e) if *e == d => "*".into(),
            Ix::Each(e) => format!("*:{e:?}"),
            Ix::At(e) => e.to_string(),
            Ix::Found(x) => format!("{} + 0", self.text(x, over, None)),
        };
        let v = &self.vars[v];
        let subscripts = ix.iter().zip(&v.dims).map(|(i, d)| index(i, *d));
        subscripted(&v.name, &subscripts.collect::<Vec<_>>())
    }

    /// The element that some subscripts name at a point, none of them being
    /// worked out as the model runs.
    fn elements(&self, ix: &[Ix], over: &[Dim], at: &Point) -> Option<Vec<Element>> {
        let one = |i: &Ix| match i {
            Ix::Own(a) => Some(at.own[*a]),
            Ix::Lined(a, d) => over[*a].lined_up(*d, at.own[*a]),
            Ix::Beside(a, by) => over[*a].next(at.own[*a], *by),
            Ix::Each(e) => at.each.iter().find(|p| p.0 == *e).map(|p| p.1),
            Ix::At(e) => Some(*e),
            Ix::Found(_) => None,
        };
        ix.iter().map(one).collect()
    }

    /// What there is where a subscript finds no element.
    fn none(&self) -> String {
        format!("({0}/{0})", self.zero)
    }

    /// The points of a reduction of `x` in an equation at `at`.
    fn each(&self, x: &X, at: &Point) -> Vec<Point> {
        let mut dims = Vec::new();
        along(x, &mut dims);
        let all = points(&dims).into_iter();
        all.map(|p| Point {
            own: at.own.clone(),
            each: dims.iter().copied().zip(p).collect(),
        })
        .collect()
    }

    /// The variable for the element that a read finds at a point, the first of
    /// its subscripts being `known`.
    fn found(
        &self,
        v: usize,
        ix: &[Ix],
        over: &[Dim],
        at: &Point,
        known: &mut Vec<Element>,
    ) -> String {
        let var = &self.vars[v];
        let Some(i) = ix.get(known.len()) else {
            return known.iter().fold(var.name.clone(), |n, e| n + "_" + e);
        };
        let d = var.dims[known.len()];
        let element = match i {
            Ix::Own(a) => Some(at.own[*a]),
            Ix::Lined(a, d) => over[*a].lined_up(*d, at.own[*a]),
            Ix::Beside(a, by) => over[*a].next(at.own[*a], *by),
            Ix::Each(e) => at.each.iter().find(|p| p.0 == *e).map(|p| p.1),
            Ix::At(e) => Some(*e),
            Ix::Found(x) => {
                let by = self.text(x, over, Some(at));
                return d
                    .elements()
                    .iter()
                    .enumerate()
                    .fold(self.none(), |other, (k, e)| {
                        known.push(e);
                        let there = self.found(v, ix, over, at, known);
                        known.pop();
                        format!("(IF INT({by}) = {} THEN {there} ELSE {other})", k + 1)
                    });
            }
        };
        let Some(e) = element else {
            return self.none();
        };
        known.push(e);
        let found = self.found(v, ix, over, at, known);
        known.pop();
        found
    }

    /// Has equations give the numbers that a run is given at a step, from that
    /// step on. What tells the step is the same at every stage of one.
    fn change(&mut self, (at, given): (usize, &[(&str, f64)])) {
        for (name, value) in given {
            let (v, e) = if *name == "k" {
                (0, 0)
            } else {
                (1, D.place("b"))
            };
            let before = self.text(&self.vars[v].equations[e], &[], None);
            let text =
                format!("(IF PREVIOUS(TIME, -9) > ({at} - 1.5) * DT THEN {value} ELSE {before})");
            self.vars[v].equations[e] = X::Text(text);
        }
    }

    fn arrays(&self) -> String {
        let of = if self.of_whole { " of D" } else { "" };
        let mut out = format!(
            "{}\ndim D = a b c\ndim E = p q\ndim P = b c{of}\ndim F = c a b\ndim G = i j k\nmap G -> D: i=b j=c k=a\ndim N = 3\ndim O = 3\ndim M = 2 of N\n",
            self.clock
        );
        let all: Vec<String> = (0..self.vars.len()).map(|v| self.in_arrays(v)).collect();
        let functions = "model plus(p, q) = o\np = 0\nq = 0\no = p + q\nmodel lag(p) = o\np = 0\no = PREVIOUS(p, 2)\n";
        let Some(inside) = self.in_module else {
            return out + &all.concat() + functions;
        };
        // What the variable in the module reads comes to it by ports of the same
        // names, and what is outside reads it by the module's.
        let name = &self.vars[inside].name;
        let (mut module, mut ports) = ("module m = sub".to_string(), String::new());
        for (v, var) in self.vars.iter().enumerate().filter(|(v, _)| *v != inside) {
            out += &all[v].replace(name, &format!("m.{name}"));
            if all[inside].contains(&var.name) {
                module += &format!(" {0}<-{0}", var.name);
                ports += &format!("{} = 0\n", self.over(var));
            }
        }
        format!(
            "{out}{module}\nmodel sub\n{ports}{}{functions}",
            all[inside]
        )
    }

    /// A variable with its dimensions.
    fn over(&self, var: &Var) -> String {
        let names: Vec<String> = var.dims.iter().map(|d| format!("{d:?}")).collect();
        subscripted(&var.name, &names)
    }

    /// The equations of a variable as they are with arrays.
    fn in_arrays(&self, v: usize) -> String {
        let (var, mut out) = (&self.vars[v], String::new());
        let all = self.over(var);
        match &var.equations[..] {
            // What flows out of a conveyor has none.
            [] if var.name.starts_with("out") => {}
            [] if let Some(belt) = &var.belt => {
                let text = self.conveyor(v, belt, &var.dims, None);
                out += &format!("conveyor {all} = {text}\n");
            }
            [] => {
                out += &format!(
                    "stock {all} = {} + {}\n",
                    self.vars[v + 1].name,
                    self.vars[v + 2].name
                )
            }
            [x] => out += &format!("{all} = {}\n", self.text(x, &var.dims, None)),
            xs => {
                for (x, e) in xs.iter().zip(var.dims[0].elements()) {
                    out += &format!(
                        "{}[{:?}.{e}] = {}\n",
                        var.name,
                        var.dims[0],
                        self.text(x, &[], None)
                    );
                }
            }
        }
        if let Some(x) = &var.initial {
            out += &format!("init {} = {}\n", var.name, self.text(x, &var.dims, None));
        }
        out
    }

    /// All of an equation at a point. A reduction that is all there is to it is
    /// its variable already, unless it is the same for elements of it.
    fn whole(&self, x: &X, over: &[Dim], at: &Point) -> String {
        match x {
            X::Reduce(f, inner) if (0..over.len()).all(|axis| inner.depends_on(axis)) => {
                self.reduced(f, inner, over, at)
            }
            _ => self.text(x, over, Some(at)),
        }
    }

    fn written_out(&self) -> String {
        let mut out = format!("{}\n", self.clock);
        if self.zero != "0" {
            // As the run starts an array is worked out whole, whichever of its
            // elements something needs then.
            let all = self.vars.iter().flat_map(|v| {
                let suffixed = |p: Vec<Element>| p.iter().fold(v.name.clone(), |n, e| n + "_" + e);
                points(&v.dims).into_iter().map(suffixed)
            });
            let all: Vec<String> = all.collect();
            out += &format!("{} = 0\nall = INIT({})\n", self.zero, all.join(" + "));
        }
        for (v, var) in self.vars.iter().enumerate() {
            for (k, own) in points(&var.dims).into_iter().enumerate() {
                let suffix = own.iter().fold(String::new(), |n, e| n + "_" + e);
                let name = format!("{}{suffix}", var.name);
                let at = Point {
                    own,
                    each: Vec::new(),
                };
                match &var.equations[..] {
                    [] if var.name.starts_with("out") => {}
                    [] if let Some(belt) = &var.belt => {
                        let text = self.conveyor(v, belt, &var.dims, Some(&at));
                        out += &format!("conveyor {name} = {text}\n");
                    }
                    [] => {
                        let [start, flow] =
                            [1, 2].map(|i| format!("{}{suffix}", self.vars[v + i].name));
                        out += &format!("stock {name} = {start} + {flow}\n");
                    }
                    [x] => out += &format!("{name} = {}\n", self.whole(x, &var.dims, &at)),
                    xs => out += &format!("{name} = {}\n", self.whole(&xs[k], &[], &at)),
                }
                if let Some(x) = &var.initial {
                    out += &format!("init {name} = {}\n", self.text(x, &var.dims, Some(&at)));
                }
            }
        }
        for (text, name) in self.nodes.iter().flat_map(|n| n.take()) {
            out += &format!("{name} = {text}\n");
        }
        out
    }
}

impl X {
    /// The arm that is taken at every time, of a condition on two numbers.
    fn taken(&self) -> Option<&X> {
        let X::If(xs) = self else { return None };
        let number = |x: &X| match x {
            X::Text(text) => text.parse::<f64>().ok(),
            _ => None,
        };
        let holds = number(&xs[0])? > number(&xs[1])?;
        Some(&xs[if holds { 2 } else { 3 }])
    }

    /// Calls `f` for this and all that it is made of.
    fn each(&self, f: &mut dyn FnMut(&X)) {
        f(self);
        let found = |ix: &[Ix], f: &mut dyn FnMut(&X)| {
            for i in ix {
                if let Ix::Found(x) = i {
                    x.each(f);
                }
            }
        };
        match self {
            X::Text(_) | X::Place(_) => {}
            X::Read(_, ix) | X::Slat(_, ix, _) => found(ix, f),
            X::Two(_, xs) | X::Select(xs) => xs.iter().for_each(|x| x.each(f)),
            X::If(xs) => xs.iter().for_each(|x| x.each(f)),
            X::Call(_, x, _) | X::Reduce(_, x) | X::Rank(x, _) | X::Sort(x) => x.each(f),
            X::Ranged(_, _, ix, _, ends) => {
                found(ix, f);
                ends.iter().for_each(|x| x.each(f));
            }
            X::Offset(_, ix, x) => {
                found(ix, f);
                x.each(f);
            }
        }
    }

    fn depends_on(&self, axis: usize) -> bool {
        let mut depends = false;
        self.each(&mut |x| {
            depends |= match x {
                X::Place(a) => *a == axis,
                X::Read(_, ix) => ix.iter().any(
                    |i| matches!(i, Ix::Own(a) | Ix::Beside(a, _) | Ix::Lined(a, _) if *a == axis),
                ),
                _ => false,
            }
        });
        depends
    }

    /// Whether the definition of a score can be worked out for it as it is
    /// written out: not where a function with a state is in a reduction, whose
    /// ways through the elements are one, nor where a function is one that is
    /// written out as several, or a model's own.
    fn is_scored_as_written(&self) -> bool {
        let has_state = |x: &X| matches!(x, X::Call("PREVIOUS" | "SMTH1" | "lag", ..));
        let mut fits = true;
        self.each(&mut |x| {
            fits &= match x {
                X::Two("plus", _) | X::Call("lag", ..) | X::Ranged(..) | X::Sort(_) => false,
                X::Reduce(_, inner) | X::Rank(inner, _) => {
                    let mut without = true;
                    inner.each(&mut |x| without &= !has_state(x));
                    without
                }
                _ => true,
            }
        });
        fits
    }
}

/// The random model of a seed, with arrays.
pub fn arrays(seed: u64) -> String {
    Model::new(seed, false).arrays()
}

/// A random model with arrays and the same written out, every reduction a
/// variable of its own, if links are scored in both alike; and numbers to give
/// it part of the way.
pub fn scored_as_written(seed: u64) -> Option<(String, String)> {
    let m = Model::new(seed, true);
    let mut equations = m.vars.iter().flat_map(|v| &v.equations);
    let fits = equations.all(X::is_scored_as_written);
    fits.then(|| (m.arrays(), m.written_out()))
}

/// The numbers that a random model is given at a step.
pub fn given(seed: u64) -> (usize, &'static [(&'static str, f64)]) {
    let given: [&[(&str, f64)]; 3] = [&[], &[("k", 2.5)], &[("c_b", 4.0), ("k", 1.0)]];
    (1 + seed as usize / 3 % 3, given[seed as usize % 3])
}

fn subscripted(name: &str, subscripts: &[String]) -> String {
    if subscripts.is_empty() {
        name.into()
    } else {
        format!("{name}[{}]", subscripts.join(","))
    }
}

/// Every value's series, by its written-out name.
pub type Values = Vec<(String, Vec<f64>)>;

/// A run that stops at a step, is given numbers, and goes on.
pub fn values(
    compiled: Result<(Arc<Compiled>, Specs), Vec<Finding>>,
    (at, given): (usize, &[(&str, f64)]),
) -> Result<Values, Vec<Finding>> {
    let (compiled, specs) = compiled?;
    let mut run = Run::new(compiled, specs).unwrap();
    // One in the module is as it would be outside, and a port of it is another by
    // a second name.
    let mut values = run.compiled().values();
    let is_port = |n: &str| {
        let name = n.strip_prefix("m\u{b7}");
        name.is_some_and(|name| values.iter().any(|v| v.0 == name))
    };
    let ports: Vec<bool> = values.iter().map(|v| is_port(&v.0)).collect();
    let mut kept = ports.iter();
    values.retain(|_| !kept.next().unwrap());
    let name = |n: &str| {
        n.replace("m\u{b7}", "")
            .replace(['[', ','], "_")
            .replace(']', "")
    };
    values.iter_mut().for_each(|v| v.0 = name(&v.0));
    run.to_step(at as f64).unwrap();
    for (n, x) in given {
        let (_, at) = values.iter().find(|v| v.0 == *n).unwrap();
        assert!(run.set(*at, *x), "{n} is a number");
    }
    run.to_end().unwrap();
    values.sort();
    let places: Vec<u32> = values.iter().map(|v| v.1).collect();
    let rows = run.saved_at(&places);
    let values = values.into_iter().zip(0..).map(|((n, at), column)| {
        let series: Vec<f64> = run.series(at).collect();
        let rows = rows.iter().skip(column).step_by(places.len());
        let same = rows
            .map(|v| v.to_bits())
            .eq(series.iter().map(|v| v.to_bits()));
        assert!(same, "{n} is the same in the rows");
        (n, series)
    });
    Ok(values.collect())
}

/// The first of all values that two runs do not agree about, and what each has.
pub fn differs(ran: &Values, other: &Values, near: f64) -> Option<String> {
    // Whichever sign what is no number has is not a difference.
    let same = |a: f64, b: f64| {
        a.to_bits() == b.to_bits()
            || a.is_nan() && b.is_nan()
            || near > 0.0 && (a == b || (a - b).abs() <= near * a.abs().max(b.abs()).max(1e-3))
    };
    assert_eq!(ran.len(), other.len());
    ran.iter().zip(other).find_map(|((name, a), (theirs, b))| {
        assert_eq!((name, a.len()), (theirs, b.len()));
        let at = (0..a.len()).find(|&i| !same(a[i], b[i]))?;
        let [a, b] = [a, b].map(|all| &all[at.saturating_sub(2)..=at]);
        Some(format!("{name} comes at step {at} to {a:?}, and to {b:?}"))
    })
}

/// Whether the reader of its own reads a model as it ran, for all but the clock.
pub fn reads_the_same(
    ran: &Values,
    model: &str,
    given: (usize, &[(&str, f64)]),
    near: f64,
) -> Result<(), String> {
    let is_clock =
        |v: &&(String, Vec<f64>)| ["time", "dt", "initial_time", "final_time"].contains(&&v.0[..]);
    let by = |way: u64| {
        let mut read = reader::read(model, given, way);
        read.extend(ran.iter().filter(is_clock).cloned());
        read.sort_by(|a, b| a.0.cmp(&b.0));
        differs(ran, &read, near)
    };
    let Some(difference) = by(0) else {
        return Ok(());
    };
    // Six conveyors that are each on an edge, as the run starts and after, can be so in
    // 4096 ways.
    let is_another = (1..50_000).any(|way| by(way).is_none());
    if is_another { Ok(()) } else { Err(difference) }
}

/// What a model came to.
#[derive(PartialEq)]
enum Came {
    HasNoOrder,
    /// It ranks conveyors that hold the same but for rounding, so nobody can say
    /// which of them comes first, and the reader has it otherwise.
    IsTied,
    Agrees,
}

/// Checks the model of a seed both ways, and says what it came to.
fn check_both(seed: u64) -> Came {
    let mut m = Model::new(seed, false);
    let (arrays, written_out) = (m.arrays(), m.written_out());
    let given = given(seed);
    let usual = |text: &str| values(compile(text, Limits::default()), given);
    let is = |ran: &Result<Values, Vec<Finding>>, kind| {
        let of_kind = |f: &Vec<Finding>| f.iter().all(|f| f.kind == kind || f.kind.is_warning());
        ran.as_ref().is_err_and(of_kind)
    };
    // One in many thousand has no room when every term is written out, and then
    // nothing is known by it.
    let no_room = |ran: &Result<Values, Vec<Finding>>| is(ran, FindingKind::TooLarge);
    let Ok(ran) = usual(&arrays) else {
        m.zero = "zero";
        let written_out = usual(&m.written_out());
        assert!(
            is(&usual(&arrays), FindingKind::Circle)
                && (is(&written_out, FindingKind::Circle) || no_room(&written_out)),
            "seed {seed} is refused\n{arrays}"
        );
        return Came::HasNoOrder;
    };
    let same = |what: &str, other: Result<Values, Vec<Finding>>, near: f64| {
        let other = other.unwrap_or_else(|f| panic!("seed {seed}: {f:?} {what}\n{arrays}"));
        if let Some(difference) = differs(&ran, &other, near) {
            panic!("seed {seed}: {difference} {what}\n{arrays}");
        }
    };
    // By a reader that shares nothing with the crate, for all but the clock.
    let read = reads_the_same(&ran, &written_out, given, 1e-9);
    let ranks = m.vars.iter().any(|v| v.belt.is_some()) && arrays.contains("RANK(");
    let came = match read {
        Ok(()) => Came::Agrees,
        Err(_) if ranks => Came::IsTied,
        Err(difference) => panic!("seed {seed}: {difference} by a reader of its own\n{arrays}"),
    };
    let written_out = usual(&written_out);
    if !no_room(&written_out) {
        same("written out", written_out, 1e-9);
    }
    // To the last bit: a reduction that goes a position at a time adds in the same
    // order, and what is shared is what each would work out by itself.
    same("in loops", values(compile(&arrays, in_loops()), given), 0.0);
    // A condition that has a part is not known before the run, so that what it
    // never chooses can still wait for itself.
    let parts = values(compile(&arrays, in_parts()), given);
    if !is(&parts, FindingKind::Circle) {
        same("in parts", parts, 0.0);
    }
    same(
        "with nothing shared",
        values(compile_alone(&arrays), given),
        0.0,
    );
    // A number given part of the way is one that an equation changes then.
    m.change(given);
    same(
        "changed by an equation",
        values(compile(&m.arrays(), Limits::default()), (0, &[])),
        0.0,
    );
    came
}

#[test]
fn arrays_are_what_they_are_written_out() {
    let ran = (1..=200).filter(|&seed| check_both(seed) == Came::Agrees);
    let ran: Vec<u64> = ran.collect();
    let has_belt = |seed: &&u64| {
        Model::new(**seed, false)
            .vars
            .iter()
            .any(|v| v.belt.is_some())
    };
    let belts = ran.iter().filter(has_belt).count();
    // About half have an order, some of them with conveyors.
    let ran = ran.len();
    assert!((80..190).contains(&ran), "{ran} of 200 have an order");
    assert!(belts > 5, "{belts} with conveyors have an order");
}

#[test]
#[ignore = "thousands of models; run under the gates profile"]
fn many_arrays_are_what_they_are_written_out() {
    let is_tied = |seed: &u64| check_both(*seed) == Came::IsTied;
    let tied = (1..=50_000).filter(is_tied).count();
    assert!(tied < 10, "{tied} are tied");
}
