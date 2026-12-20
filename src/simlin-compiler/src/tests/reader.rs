// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A reader of models without arrays that shares nothing with the crate: its
//! own parser, its own arithmetic and its own steps, each value worked out when
//! something asks for it, and conveyors by the rules alone ([`super::rides`]). It
//! has what the random models are written out in, and no more.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::rides::{Belt, Leaving, Put, Rules, Zone, unit_of, units};

enum Tree {
    Number(f64),
    Time,
    Variable(usize),
    Negate(Box<Tree>),
    Not(Box<Tree>),
    Binary(String, Box<[Tree; 2]>),
    If(Box<[Tree; 3]>),
    Call(String, Vec<Tree>),
    /// What was, by its number among the states.
    State(usize),
    /// A place on a conveyor, counted from 1 at its end, by the conveyor's variable.
    Place(usize, Box<Tree>),
}

/// A conveyor: its variable, its equations, and the variables that flow in and out,
/// the one that is no leak first.
#[derive(Default)]
struct Conveyor {
    of: usize,
    rules: Rules,
    start: Vec<Tree>,
    time: Option<Tree>,
    capacity: Option<Tree>,
    limit: Option<Tree>,
    sample: Option<Tree>,
    arrest: Option<Tree>,
    inflows: Vec<usize>,
    outflows: Vec<usize>,
    /// A leak's own fraction, where that is not its variable's equation.
    fractions: Vec<Option<Tree>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Previous,
    Init,
    /// A smooth over so long a time.
    Smooth(f64),
    /// The stock of a variable, whose flow is another.
    Stock,
}

/// What a run remembers from one step to the next: what it follows, and what it
/// starts at if that is something else.
struct State {
    kind: Kind,
    of: Tree,
    first: Option<Tree>,
}

struct Text {
    /// The words still to be read, the next one last.
    words: Vec<String>,
    names: HashMap<String, usize>,
    states: Vec<State>,
}

fn words(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut before = ' ';
    for c in text.chars() {
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let goes_on = is_word(c) && is_word(before)
            || c == '=' && (before == '<' || before == '>')
            || c == '>' && before == '<';
        match all.last_mut() {
            Some(last) if goes_on => last.push(c),
            _ if c.is_whitespace() => {}
            _ => all.push(c.into()),
        }
        before = c;
    }
    all.reverse();
    all
}

impl Text {
    fn next_is(&mut self, word: &str) -> bool {
        let is = self.words.last().is_some_and(|w| w == word);
        if is {
            self.words.pop();
        }
        is
    }

    fn expect(&mut self, word: &str) {
        assert!(
            self.next_is(word),
            "'{word}' belongs before {:?}",
            self.words
        );
    }

    fn tree(&mut self, text: &str) -> Tree {
        self.words = words(text);
        let tree = self.expression(0);
        assert!(self.words.is_empty(), "{:?} is left of {text}", self.words);
        tree
    }

    /// Operators that bind no looser than a level, those of one level from left
    /// to right.
    fn expression(&mut self, level: usize) -> Tree {
        const LEVELS: [&[&str]; 5] = [
            &["AND"],
            &["<", "<=", ">", "=", "<>"],
            &["+", "-"],
            &["*", "/"],
            &["^"],
        ];
        if level == LEVELS.len() {
            return self.value();
        }
        let mut tree = self.expression(level + 1);
        while let Some(op) = LEVELS[level].iter().find(|op| self.next_is(op)) {
            let right = self.expression(level + 1);
            tree = Tree::Binary(op.to_string(), Box::new([tree, right]));
        }
        tree
    }

    fn value(&mut self) -> Tree {
        let word = self.words.pop().expect("a value belongs here");
        match &word[..] {
            "(" => {
                let tree = self.expression(0);
                self.expect(")");
                tree
            }
            "-" => Tree::Negate(Box::new(self.value())),
            // Of a comparison in brackets, wherever there is one.
            "NOT" => Tree::Not(Box::new(self.value())),
            "IF" => {
                let condition = self.expression(0);
                self.expect("THEN");
                let then = self.expression(0);
                self.expect("ELSE");
                Tree::If(Box::new([condition, then, self.expression(0)]))
            }
            "TIME" => Tree::Time,
            "INF" => Tree::Number(f64::INFINITY),
            _ if self.next_is("(") => {
                let mut arguments = vec![self.expression(0)];
                while self.next_is(",") {
                    arguments.push(self.expression(0));
                }
                self.expect(")");
                self.call(word, arguments)
            }
            _ => match (self.names.get(&word).copied(), word.parse()) {
                (Some(v), _) if self.next_is("[") => {
                    let n = self.expression(0);
                    self.expect("]");
                    Tree::Place(v, Box::new(n))
                }
                (Some(v), _) => Tree::Variable(v),
                (None, Ok(number)) => Tree::Number(number),
                _ => panic!("'{word}' is nothing"),
            },
        }
    }

    /// A conveyor by its line: `4, 8 + in@even - out - lost!0..0.5 | len 2`.
    fn conveyor(&mut self, of: usize, line: &str, tables: &HashMap<String, Table>) -> Conveyor {
        let mut c = Conveyor {
            of,
            ..Conveyor::default()
        };
        let mut parts = line.split(" | ");
        let mut flows = parts.next().unwrap().split(' ').peekable();
        let is_sign = |word: &&str| *word == "+" || *word == "-";
        let mut start = String::new();
        while let Some(word) = flows.next_if(|w| !is_sign(w)) {
            start += word;
        }
        c.start = start.split(',').map(|x| self.tree(x)).collect();
        while let (Some(sign), Some(flow)) = (flows.next(), flows.next()) {
            if sign == "+" {
                let (flow, put) = flow.split_once('@').unwrap_or((flow, ""));
                let flow = self.names[flow];
                c.inflows.push(flow);
                c.rules.puts.push(match put {
                    "" => Put::AtTheEntry,
                    "even" => Put::Evenly,
                    "content" => Put::AsWhatIsThere,
                    // Which conveyor's leak it is, is known when all are read.
                    "source" => Put::AsItWas(flow, 0),
                    table => Put::By(tables[table].clone()),
                });
                continue;
            }
            let mut marks = flow.split('!');
            let flow = self.names[marks.next().unwrap()];
            if !flow_is_leak(line, &self.names, flow) {
                c.outflows.insert(0, flow);
                continue;
            }
            let (mut zone, mut fraction) = ((0.0, 1.0), None);
            let mut is_whole = false;
            for mark in marks.filter(|m| !m.is_empty()) {
                if mark == "whole" {
                    is_whole = true;
                } else if let Some((from, to)) = mark.split_once("..") {
                    zone = (from.parse().unwrap(), to.parse().unwrap());
                } else {
                    fraction = Some(self.tree(mark));
                }
            }
            let (from, to) = zone;
            c.rules.leaks.push(Zone { from, to, is_whole });
            c.outflows.push(flow);
            c.fractions.push(fraction);
        }
        for option in parts {
            let (name, text) = option.split_once(' ').unwrap_or((option, ""));
            let mut tree = || Some(self.tree(text));
            match name {
                "len" => c.time = tree(),
                "capacity" => c.capacity = tree(),
                "limit" => c.limit = tree(),
                "sample" => c.sample = tree(),
                "arrest" => c.arrest = tree(),
                "discrete" => c.rules.is_discrete = true,
                "exponential" => c.rules.is_exponential = true,
                "ignore" => c.rules.ignores_earlier = true,
                _ => panic!("'{option}' is no option"),
            }
        }
        c
    }

    /// A call, one of a function with a state being that state.
    fn call(&mut self, name: String, mut arguments: Vec<Tree>) -> Tree {
        let second = (arguments.len() == 2).then(|| arguments.pop()).flatten();
        let (kind, first) = match (&name[..], second) {
            ("PREVIOUS", first) => (Kind::Previous, Some(first.unwrap_or(Tree::Number(0.0)))),
            ("INIT", None) => (Kind::Init, None),
            ("SMTH1", Some(Tree::Number(time))) => (Kind::Smooth(time), None),
            (_, second) => {
                arguments.extend(second);
                return Tree::Call(name, arguments);
            }
        };
        let of = arguments.pop().expect("a call has an argument");
        self.states.push(State { kind, of, first });
        Tree::State(self.states.len() - 1)
    }
}

type Table = Vec<(f64, f64)>;

/// Whether a flow of a conveyor's line is marked for a leak.
fn flow_is_leak(line: &str, names: &HashMap<String, usize>, flow: usize) -> bool {
    let mut marked = line.split(' ').filter_map(|word| word.split_once('!'));
    marked.any(|(name, _)| names.get(name) == Some(&flow))
}

struct Variable {
    name: String,
    /// None for a stock's, which is a state.
    equation: Option<Tree>,
    initial: Option<Tree>,
    stock: Option<usize>,
    /// The conveyor it is, the one it leaves, by which of its outflows, and the one
    /// it enters, by which of its inflows.
    conveyor: Option<usize>,
    leaves: Option<(usize, usize)>,
    enters: Option<(usize, usize)>,
}

/// A run, where it stands.
struct Run<'a> {
    variables: &'a [Variable],
    states: &'a [State],
    conveyors: &'a [Conveyor],
    dt: f64,
    /// What an equation reads of a conveyor and its flows is that, times 1 and a
    /// little more or less for each: which little is by this.
    way: u64,
    /// What is on each conveyor, once the run has started.
    belts: Vec<Rc<Belt>>,
    /// Numbers that variables are given, from now on.
    given: Vec<(usize, f64)>,
    time: f64,
    /// What each state is; none until the run has started, while a state is what
    /// it starts at.
    is: Option<Vec<f64>>,
    /// The values that were asked for since the time or a state changed.
    known: RefCell<Vec<Option<f64>>>,
    /// Those that are being worked out, and whether one was that needs itself.
    asked: RefCell<Vec<bool>>,
    has_circle: Cell<bool>,
}

fn equal(a: f64, b: f64) -> bool {
    let near = |f: f64| f.to_bits().abs_diff(b.to_bits()) <= 4 && a.signum() == b.signum();
    a == b || (a - b).abs() <= f64::EPSILON || a.is_nan() && b.is_nan() || a.is_finite() && near(a)
}

impl Run<'_> {
    fn variable(&self, v: usize) -> f64 {
        let known = self.known.borrow()[v];
        known.unwrap_or_else(|| {
            if std::mem::replace(&mut self.asked.borrow_mut()[v], true) {
                self.has_circle.set(true);
                return f64::NAN;
            }
            let variable = &self.variables[v];
            let initial = variable.initial.as_ref().filter(|_| self.is.is_none());
            let given = self.given.iter().find(|g| g.0 == v);
            let own = || {
                let own = initial.or(variable.equation.as_ref());
                self.tree(own.expect("it is a stock or has an equation"))
            };
            let value = match (given, variable.stock) {
                (Some(given), _) => given.1,
                (None, Some(stock)) => self.state(stock),
                (None, None) => match (variable.conveyor, variable.leaves, variable.enters) {
                    (Some(c), _, _) => self.on(c) * self.reads(c),
                    (_, Some((c, port)), _) => self.leaves(c, port) / self.dt * self.reads(c),
                    (_, _, Some((c, port))) => self.brings(c, port).0 / self.dt * self.reads(c),
                    _ => own(),
                },
            };
            self.known.borrow_mut()[v] = Some(value);
            self.asked.borrow_mut()[v] = false;
            value
        })
    }

    fn state(&self, s: usize) -> f64 {
        let start = || {
            let State { of, first, .. } = &self.states[s];
            self.tree(first.as_ref().unwrap_or(of))
        };
        self.is.as_ref().map_or_else(start, |is| is[s])
    }

    /// How many times what is on a conveyor an equation reads.
    fn reads(&self, c: usize) -> f64 {
        let part = match self.way {
            0 => 0.0,
            1 => 1.0,
            2 => -1.0,
            // In any order among themselves.
            way => ((way * 7919 + c as u64 * 104_729) % 1009) as f64 / 504.5 - 1.0,
        };
        1.0 + part * 1e-12
    }

    /// How much is on a conveyor. What it starts with waits for nothing else, but
    /// where a list says what.
    fn on(&self, c: usize) -> f64 {
        match &self.conveyors[c].start[..] {
            [_] if self.is.is_none() => self.start(c)[0],
            _ => self.belt(c).total(),
        }
    }

    /// What a conveyor starts with. "The initial value will be decreased to match the
    /// capacity", which is said of a total and not of a list.
    fn start(&self, c: usize) -> Vec<f64> {
        let of = &self.conveyors[c];
        let mut start: Vec<f64> = of.start.iter().map(|x| self.tree(x)).collect();
        if let ([total], Some(capacity)) = (&mut start[..], &of.capacity)
            && !matches!(of.start[0], Tree::Number(0.0))
        {
            // One that is no number is none.
            let most = self.tree(capacity);
            if most < *total {
                *total = most.max(0.0);
            }
        }
        start
    }

    /// What is on a conveyor.
    fn belt(&self, c: usize) -> Rc<Belt> {
        if self.is.is_some() {
            return self.belts[c].clone();
        }
        let of = &self.conveyors[c];
        let start = self.start(c);
        let (time, fractions) = (self.tree(of.time.as_ref().unwrap()), self.fractions(c));
        let mut belt = Belt::new(&of.rules, time, &fractions, &start, self.dt);
        belt.unit = unit_of(self.time / self.dt, self.dt);
        Rc::new(belt)
    }

    fn fractions(&self, c: usize) -> Vec<f64> {
        let of = &self.conveyors[c];
        let one = |(own, flow): (&Option<Tree>, &usize)| match own {
            Some(own) => self.tree(own),
            None => self.own(*flow),
        };
        of.fractions
            .iter()
            .zip(&of.outflows[1..])
            .map(one)
            .collect()
    }

    /// What the equation of a flow says, whatever becomes of that.
    fn own(&self, flow: usize) -> f64 {
        let v = &self.variables[flow];
        let initial = v.initial.as_ref().filter(|_| self.is.is_none());
        let given = self.given.iter().find(|g| g.0 == flow);
        given.map_or_else(
            || self.tree(initial.or(v.equation.as_ref()).unwrap()),
            |g| g.1,
        )
    }

    fn leaving(&self, c: usize) -> Leaving {
        self.belt(c)
            .leaving(&self.conveyors[c].rules, &self.fractions(c), self.dt)
    }

    fn is_so(&self, condition: &Option<Tree>, or_else: bool) -> bool {
        let holds = |x: f64| !equal(x, 0.0) && !x.is_nan();
        condition.as_ref().map_or(or_else, |x| holds(self.tree(x)))
    }

    /// How much leaves a conveyor in this step, by its outflow.
    fn leaves(&self, c: usize, port: usize) -> f64 {
        if self.is_so(&self.conveyors[c].arrest, false) {
            return 0.0;
        }
        let leaving = self.leaving(c);
        match port {
            0 => leaving.at_the_end + self.passes(c),
            _ => leaving.leaked(port - 1),
        }
    }

    /// What leaks onto a conveyor beside what leaves another one, and leaves too.
    fn passes(&self, c: usize) -> f64 {
        let of = |put: &Put| match put {
            Put::Beside(other, _) if self.is_so(&self.conveyors[*other].arrest, false) => 0.0,
            Put::Beside(other, leak) => {
                let leaving = self.leaving(*other);
                leaving.leaks[*leak].get(&0).copied().unwrap_or(0.0)
            }
            _ => 0.0,
        };
        self.conveyors[c].rules.puts.iter().map(of).sum()
    }

    /// How much an inflow brings in this step, and how much of what its conveyor
    /// lets in it takes up: for whole units that is not the same.
    fn brings(&self, c: usize, port: usize) -> (f64, f64) {
        let of = &self.conveyors[c];
        // What another one lets go is never turned away.
        if let Some((other, port)) = self.variables[of.inflows[port]].leaves {
            return (self.leaves(other, port), 0.0);
        }
        if self.is_so(&of.arrest, false) {
            return (0.0, 0.0);
        }
        // As the run starts nothing has come on yet, and nothing has to be known of
        // what is there.
        let belt = self.is.is_some().then(|| self.belt(c));
        let is_theirs = |port: &usize| self.variables[of.inflows[*port]].leaves.is_some();
        // Those that are served before it.
        let before = (0..port).filter(|port| !is_theirs(port));
        let before: Vec<(f64, f64)> = before.map(|port| self.brings(c, port)).collect();
        let came_on: f64 = before.iter().map(|b| b.0).sum();
        // What they leave, one after the other: the last of it is then all of it.
        let left = |all: f64| before.iter().fold(all, |left, b| left - b.1);
        // A capacity or a limit that is no number is none.
        let or_none = |x: f64| if x.is_nan() { f64::INFINITY } else { x };
        let room = of.capacity.as_ref().map_or(f64::INFINITY, |x| {
            let theirs = (0..of.inflows.len()).filter(is_theirs);
            let theirs: f64 = theirs.map(|port| self.brings(c, port).0).sum();
            let capacity = self.tree(x);
            let left = capacity - self.on(c) + self.leaving(c).all() + self.passes(c) - theirs;
            // One that is full but for rounding is full.
            let is_full = left < capacity * 1e-12;
            if is_full { 0.0 } else { or_none(left).max(0.0) }
        });
        let open = of.limit.as_ref().map_or(f64::INFINITY, |x| {
            let limit = or_none(self.tree(x));
            if !of.rules.is_discrete {
                return limit.max(0.0) * self.dt;
            }
            let unit = unit_of(self.time / self.dt, self.dt);
            let spent = belt
                .as_ref()
                .filter(|b| b.unit == unit)
                .map_or(0.0, |b| b.spent);
            (limit - spent).max(0.0)
        });
        let asks = self.own(of.inflows[port]) * self.dt;
        let asks = if asks > 0.0 { asks } else { 0.0 };
        let let_in = asks.min(left(room)).min(left(open));
        if !of.rules.is_discrete {
            return (let_in, let_in);
        }
        let whole = units(belt.map_or(0.0, |b| b.parts[port]) + let_in);
        // What is left of infinitely much is no number, and brings nothing.
        let whole = if whole.is_nan() { 0.0 } else { whole };
        (whole.min(units(room) - came_on).max(0.0), let_in)
    }

    /// What is on a conveyor a step on.
    fn moved(&self, c: usize) -> Belt {
        let of = &self.conveyors[c];
        let belt = self.belt(c);
        let brings = (0..of.inflows.len()).map(|port| self.brings(c, port));
        let brings: Vec<(f64, f64)> = brings.collect();
        let mut next = if self.is_so(&of.arrest, false) {
            (*belt).clone()
        } else {
            let time = self.is_so(&of.sample, true);
            let time = time.then(|| self.tree(of.time.as_ref().unwrap()));
            let others: Vec<Leaving> = (0..self.conveyors.len()).map(|c| self.leaving(c)).collect();
            let all: Vec<f64> = brings.iter().map(|b| b.0).collect();
            let from = |other: usize| (&others[other], self.belt(other).places);
            belt.next(&of.rules, &others[c], time, &all, from)
        };
        let unit = unit_of(self.time / self.dt, self.dt);
        next.spent = if unit == belt.unit { belt.spent } else { 0.0 };
        next.unit = unit;
        for (port, (units, let_in)) in brings.into_iter().enumerate() {
            next.spent += let_in;
            if self.variables[of.inflows[port]].leaves.is_none() {
                next.parts[port] += let_in - units;
            }
        }
        next
    }

    fn tree(&self, tree: &Tree) -> f64 {
        let truth = |b: bool| f64::from(u8::from(b));
        let holds = |x: f64| !equal(x, 0.0);
        match tree {
            Tree::Place(v, n) => {
                let held = self.belt(self.variables[*v].conveyor.unwrap()).held();
                let n = self.tree(n).floor();
                let is_there = n >= 1.0 && n <= held.len() as f64;
                if is_there {
                    held[n as usize - 1]
                } else {
                    f64::NAN
                }
            }
            Tree::Call(name, arguments) if self.of_places(name, arguments).is_some() => {
                self.of_places(name, arguments).unwrap()
            }
            Tree::Number(n) => *n,
            Tree::Time => self.time,
            Tree::Variable(v) => self.variable(*v),
            Tree::State(s) => self.state(*s),
            Tree::Negate(x) => -self.tree(x),
            Tree::Not(x) => truth(!holds(self.tree(x))),
            Tree::If(parts) => self.tree(&parts[if holds(self.tree(&parts[0])) { 1 } else { 2 }]),
            Tree::Binary(op, both) => {
                let [a, b] = both.each_ref().map(|x| self.tree(x));
                match &op[..] {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" => a / b,
                    "^" => a.powf(b),
                    "<" => truth(a < b),
                    "<=" => truth(a <= b),
                    ">" => truth(a > b),
                    "=" => truth(equal(a, b)),
                    "<>" => truth(!equal(a, b)),
                    _ => truth(holds(a) && holds(b)),
                }
            }
            Tree::Call(name, arguments) => {
                let xs: Vec<f64> = arguments.iter().map(|x| self.tree(x)).collect();
                match (&name[..], &xs[..]) {
                    ("ABS", [x]) => x.abs(),
                    ("EXP", [x]) => x.exp(),
                    ("INT", [x]) => x.floor(),
                    ("SQRT", [x]) => x.sqrt(),
                    ("SIN", [x]) => x.sin(),
                    ("SIGN", [x]) if *x == 0.0 || x.is_nan() => 0.0,
                    ("SIGN", [x]) => x.signum(),
                    // The second if either is no number.
                    ("MAX", [a, b]) => {
                        if a > b {
                            *a
                        } else {
                            *b
                        }
                    }
                    ("MIN", [a, b]) => {
                        if a < b {
                            *a
                        } else {
                            *b
                        }
                    }
                    _ => panic!("{name} of {xs:?} is nothing"),
                }
            }
        }
    }

    /// A reduction of a conveyor, which is of what its places hold.
    fn of_places(&self, name: &str, arguments: &[Tree]) -> Option<f64> {
        let [Tree::Variable(v)] = arguments else {
            return None;
        };
        if !["SUM", "MEAN", "SIZE", "MAX", "MIN", "STDDEV"].contains(&name) {
            return None;
        }
        let held = self.belt(self.variables[*v].conveyor?).held();
        let n = held.len() as f64;
        let mean = held.iter().sum::<f64>() / n;
        Some(match name {
            "SUM" => held.iter().sum(),
            "MEAN" => mean,
            "SIZE" => n,
            "MAX" => held.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            "MIN" => held.iter().copied().fold(f64::INFINITY, f64::min),
            _ => (held.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt(),
        })
    }

    /// What each state is a step on, if it goes on as it does now.
    fn next(&self, dt: f64) -> Vec<f64> {
        let next = |(s, state): (usize, &State)| {
            let is = self.state(s);
            match state.kind {
                Kind::Stock => is + self.tree(&state.of) * dt,
                Kind::Smooth(time) => is + (self.tree(&state.of) - is) / time * dt,
                Kind::Previous | Kind::Init => is,
            }
        };
        self.states.iter().enumerate().map(next).collect()
    }

    /// Goes to a time, with states that are given.
    fn go(&mut self, time: f64, is: Vec<f64>) {
        (self.time, self.is) = (time, Some(is));
        self.known.borrow_mut().fill(None);
    }

    /// One step from where it stands to a time, by so many stages, of which there is
    /// one where there are conveyors.
    fn step(&mut self, to: f64, stages: usize) {
        let dt = self.dt;
        let belts = (0..self.conveyors.len()).map(|c| Rc::new(self.moved(c)));
        let belts = belts.collect();
        let (time, from) = (self.time, self.is.clone().unwrap_or_default());
        let lagged = |state: &State| match state.kind {
            Kind::Previous => Some(self.tree(&state.of)),
            _ => None,
        };
        let lagged: Vec<Option<f64>> = self.states.iter().map(lagged).collect();
        let mut next = self.next(dt);
        // Of each stage its weight, and how far along the step the next one is.
        // A stage gives a change, which for a state that is infinite is no
        // number.
        let all: &[(f64, f64)] = match stages {
            1 => &[],
            2 => &[(1.0, 1.0), (1.0, 0.0)],
            _ => &[(1.0, 0.5), (2.0, 0.5), (2.0, 1.0), (1.0, 0.0)],
        };
        let mut sums = vec![0.0; from.len()];
        for &(weight, far) in all {
            let is = self.is.clone().unwrap_or_default();
            let change = |s: usize| match self.states[s].kind {
                Kind::Previous | Kind::Init => 0.0,
                _ => next[s] - is[s],
            };
            let changes: Vec<f64> = (0..is.len()).map(change).collect();
            let sum = sums.iter_mut().zip(&changes);
            sum.for_each(|(sum, change)| *sum += weight * change);
            let there = from
                .iter()
                .zip(&changes)
                .map(|(x, change)| x + change * far);
            self.go(time + dt * far, there.collect());
            next = self.next(dt);
        }
        if stages > 1 {
            let whole: f64 = all.iter().map(|a| a.0).sum();
            next = from
                .iter()
                .zip(sums)
                .map(|(x, sum)| x + sum / whole)
                .collect();
        }
        let next = next.into_iter().zip(lagged);
        self.belts = belts;
        self.go(to, next.map(|(x, lagged)| lagged.unwrap_or(x)).collect());
    }
}

/// A model that was read.
struct Model {
    names: HashMap<String, usize>,
    variables: Vec<Variable>,
    states: Vec<State>,
    conveyors: Vec<Conveyor>,
    dt: f64,
    stages: usize,
    last: usize,
}

fn model(model: &str) -> Model {
    let mut text = Text {
        words: Vec::new(),
        names: HashMap::new(),
        states: Vec::new(),
    };
    let (mut dt, mut stages, mut last) = (1.0, 1, 0);
    let (mut equations, mut tables) = (Vec::new(), HashMap::new());
    for line in model.lines() {
        if let Some(clock) = line.strip_prefix("run 0 to ") {
            let clock: Vec<&str> = clock.split(' ').collect();
            dt = clock[2].parse().unwrap();
            last = (clock[0].parse::<f64>().unwrap() / dt).round() as usize;
            stages = clock.get(3).map_or(1, |rk| rk[2..].parse().unwrap());
            continue;
        }
        let (name, equation) = line.split_once(" = ").expect("a line is an equation");
        if let Some(name) = name.strip_prefix("table ") {
            let points = equation.trim_matches(['(', ')']).split(") (");
            let point = |p: &str| {
                let (x, y) = p.split_once(',').unwrap();
                (x.parse().unwrap(), y.parse().unwrap())
            };
            tables.insert(name.to_string(), points.map(point).collect::<Table>());
            continue;
        }
        equations.push((name, equation));
    }
    // An `init` is of the variable before it.
    let own = equations.iter().filter(|e| !e.0.starts_with("init "));
    let name_of = |name: &str| {
        let name = name.trim_start_matches("stock ");
        name.trim_start_matches("conveyor ").to_string()
    };
    let mut names: Vec<String> = own.map(|e| name_of(e.0)).collect();
    // What leaves at the end of a conveyor has no line of its own.
    for (name, line) in &equations {
        if name.starts_with("conveyor ") {
            let flows = line.split(" | ").next().unwrap().split(" - ").skip(1);
            let out = flows.map(|f| f.split(" + ").next().unwrap());
            for out in out.filter(|f| !f.contains('!')) {
                if !names.iter().any(|n| n == out) {
                    names.push(out.to_string());
                }
            }
        }
    }
    let numbered = names.iter().enumerate().map(|(v, n)| (n.clone(), v));
    text.names = numbered.collect();
    let mut conveyors: Vec<Conveyor> = Vec::new();
    let mut variables: Vec<Variable> = Vec::new();
    for (name, equation) in equations {
        if name.starts_with("init ") {
            variables.last_mut().unwrap().initial = Some(text.tree(equation));
            continue;
        }
        let conveyor = name.strip_prefix("conveyor ").map(|_| {
            conveyors.push(text.conveyor(variables.len(), equation, &tables));
            conveyors.len() - 1
        });
        let stock = name.strip_prefix("stock ").map(|_| {
            let (start, flow) = equation.split_once(" + ").unwrap();
            let state = State {
                kind: Kind::Stock,
                first: Some(text.tree(start)),
                of: text.tree(flow),
            };
            text.states.push(state);
            text.states.len() - 1
        });
        let has_own = stock.is_none() && conveyor.is_none();
        variables.push(Variable {
            name: name_of(name),
            equation: has_own.then(|| text.tree(equation)),
            initial: None,
            stock,
            conveyor,
            leaves: None,
            enters: None,
        });
    }
    let missing = names[variables.len()..].iter();
    variables.extend(missing.map(|name| Variable {
        name: name.clone(),
        equation: None,
        initial: None,
        stock: None,
        conveyor: None,
        leaves: None,
        enters: None,
    }));
    for (c, conveyor) in conveyors.iter().enumerate() {
        assert_eq!(variables[conveyor.of].conveyor, Some(c));
        for (port, &flow) in conveyor.outflows.iter().enumerate() {
            variables[flow].leaves = Some((c, port));
        }
        for (port, &flow) in conveyor.inflows.iter().enumerate() {
            variables[flow].enters = Some((c, port));
        }
    }
    for conveyor in &mut conveyors {
        for put in &mut conveyor.rules.puts {
            if let Put::AsItWas(flow, _) = *put {
                let (other, port) = variables[flow].leaves.expect("it leaks from another");
                *put = Put::AsItWas(other, port - 1);
            }
        }
    }
    Model {
        names: text.names,
        variables,
        states: text.states,
        conveyors,
        dt,
        stages,
        last,
    }
}

/// The values of a model's variables and its states at a step.
struct Row {
    time: f64,
    values: Vec<f64>,
    states: Vec<f64>,
    /// What comes to the end of each conveyor in the step.
    ends: Vec<f64>,
}

impl Model {
    /// A run at a time, with nothing known but what is given.
    fn at(&self, time: f64, is: Option<Vec<f64>>, known: Vec<Option<f64>>) -> Run<'_> {
        Run {
            variables: &self.variables,
            states: &self.states,
            conveyors: &self.conveyors,
            dt: self.dt,
            way: 0,
            belts: Vec::new(),
            given: Vec::new(),
            time,
            is,
            asked: RefCell::new(vec![false; self.variables.len()]),
            has_circle: Cell::new(false),
            known: RefCell::new(known),
        }
    }

    /// Every step of a run, which from step `at` on has the numbers that some
    /// variables are `given`.
    fn run(&self, (at, given): (usize, &[(&str, f64)]), way: u64) -> Option<Vec<Row>> {
        let variables = &self.variables;
        let mut run = self.at(0.0, None, vec![None; variables.len()]);
        run.way = way;
        let first = (0..run.states.len()).map(|s| run.state(s)).collect();
        run.belts = (0..run.conveyors.len()).map(|c| run.belt(c)).collect();
        run.go(0.0, first);
        let mut rows = Vec::new();
        for n in 0..=self.last {
            if n == at {
                run.given = given
                    .iter()
                    .map(|(name, x)| (self.names[*name], *x))
                    .collect();
                run.known.borrow_mut().fill(None);
            }
            rows.push(Row {
                time: run.time,
                values: (0..variables.len()).map(|v| run.variable(v)).collect(),
                states: run.is.clone().unwrap_or_default(),
                ends: (0..run.conveyors.len())
                    .map(|c| run.leaving(c).at_the_end)
                    .collect(),
            });
            run.step((n + 1) as f64 * self.dt, self.stages);
        }
        (!run.has_circle.get()).then_some(rows)
    }

    /// Has what leaks onto a conveyor go on beside what it leaked from, where isee
    /// has it so. Says whether there is any.
    fn go_beside(&mut self) -> bool {
        // "The same (constant) transit time": one number in both, or one variable that
        // is a number. Two variables can be given different ones.
        let is_same = |a: &Conveyor, b: &Conveyor| match (&a.time, &b.time) {
            (Some(Tree::Number(a)), Some(Tree::Number(b))) => a == b,
            (Some(Tree::Variable(a)), Some(Tree::Variable(b))) => {
                a == b && matches!(self.variables[*a].equation, Some(Tree::Number(_)))
            }
            _ => false,
        };
        let is_beside = |c: &Conveyor, put: &Put| {
            let &Put::AsItWas(other, leak) = put else {
                return false;
            };
            let other = &self.conveyors[other];
            let zone = &other.rules.leaks[leak];
            other.rules.is_exponential && zone.from <= 0.0 && zone.to >= 1.0 && is_same(c, other)
        };
        let of = |c: &Conveyor| c.rules.puts.iter().map(|put| is_beside(c, put)).collect();
        let all: Vec<Vec<bool>> = self.conveyors.iter().map(of).collect();
        for (c, all) in self.conveyors.iter_mut().zip(&all) {
            for (put, _) in c.rules.puts.iter_mut().zip(all).filter(|(_, is)| **is) {
                if let Put::AsItWas(other, leak) = *put {
                    *put = Put::Beside(other, leak);
                }
            }
        }
        all.iter().flatten().any(|is| *is)
    }
}

/// A model and a run of it.
fn model_and_run(text: &str, given: (usize, &[(&str, f64)]), way: u64) -> (Model, Vec<Row>) {
    let mut beside = model(text);
    if beside.go_beside()
        && let Some(rows) = beside.run(given, way)
    {
        return (beside, rows);
    }
    // "It may not be possible to make everything line up and a delay of DT will also be
    // introduced."
    let model = model(text);
    let rows = model.run(given, way).expect("nothing needs itself");
    (model, rows)
}

/// The value of every variable at every step of a model's run, by their names'
/// order, which from step `at` on has the numbers that some are `given`.
///
/// What is on a conveyor is a sum, which is not to the last bit what other sums of
/// the same are. An equation that tells 1 from a little less, or which of two that are
/// the same comes first, can so be right in more than one way. Each `way` is one: 0
/// reads what there is.
pub fn read(text: &str, given: (usize, &[(&str, f64)]), way: u64) -> Vec<(String, Vec<f64>)> {
    let (model, rows) = model_and_run(text, given, way);
    let named = model.variables.iter().enumerate();
    let series = |v: usize| rows.iter().map(|r| r.values[v]).collect();
    let mut out: Vec<(String, Vec<f64>)> =
        named.map(|(v, x)| (x.name.clone(), series(v))).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A link of a model with its score at every step, worked out by the definition
/// alone: the target's equation over what everything was a step before, with the
/// source as it is now.
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub score: Vec<f64>,
}

/// A model's variables and the links between them. What is on the way from one
/// to another -- what a `PREVIOUS` takes and gives, the insides of a smooth, the net
/// flow of a conveyor -- is a node too, with a number after the variables'.
pub struct Scored {
    pub names: Vec<String>,
    /// Whether each node is a stock.
    pub stocks: Vec<bool>,
    pub links: Vec<Link>,
    /// The steps at which no change is so small beside what changes that it could
    /// be the rounding of something.
    pub clear: Vec<bool>,
}

/// What a tree reads as the model runs.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Variable(usize),
    State(usize),
}

impl Tree {
    fn sources(&self, states: &[State], out: &mut Vec<Source>) {
        let mut add = |s: Source| {
            if !out.contains(&s) {
                out.push(s);
            }
        };
        match self {
            Tree::Number(_) | Tree::Time => {}
            Tree::Variable(v) => add(Source::Variable(*v)),
            Tree::State(s) if states[*s].kind == Kind::Init => {}
            Tree::State(s) => add(Source::State(*s)),
            Tree::Negate(x) | Tree::Not(x) => x.sources(states, out),
            Tree::Binary(_, xs) => xs.iter().for_each(|x| x.sources(states, out)),
            Tree::If(xs) => xs.iter().for_each(|x| x.sources(states, out)),
            Tree::Call(_, xs) => xs.iter().for_each(|x| x.sources(states, out)),
            Tree::Place(v, x) => {
                add(Source::Variable(*v));
                x.sources(states, out);
            }
        }
    }
}

/// The score of a step in which a source changes and what reads it does, that
/// being what its equation gives with the source moved alone.
fn score(source: (f64, f64), target: (f64, f64), moved: f64) -> f64 {
    let (dx, dz) = (source.1 - source.0, target.1 - target.0);
    if dx == 0.0 || dz == 0.0 {
        return 0.0;
    }
    (moved - target.0) / dz.abs() * dx.signum()
}

pub fn scores(text: &str, given: (usize, &[(&str, f64)])) -> Scored {
    let (model, rows) = model_and_run(text, given, 0);
    let n = model.variables.len();
    let mut out = Scored {
        names: model.variables.iter().map(|v| v.name.clone()).collect(),
        stocks: model.variables.iter().map(|v| v.stock.is_some()).collect(),
        links: Vec::new(),
        clear: vec![true; rows.len()],
    };
    // What a step had, with one of the sources of something moved to what the next
    // one has.
    let with = |row: &Row, moved: Option<(Source, &Row)>| {
        let (mut values, mut states) = (row.values.clone(), row.states.clone());
        match moved {
            Some((Source::Variable(v), next)) => values[v] = next.values[v],
            Some((Source::State(s), next)) => states[s] = next.states[s],
            None => {}
        }
        let known = values.into_iter().map(Some).collect();
        model.at(row.time, Some(states), known)
    };
    let value = |tree: &Tree, row: &Row, moved: Option<(Source, &Row)>| with(row, moved).tree(tree);
    // Each state is its last node: `n` and its number. What it takes and what
    // flows into it are nodes of their own.
    let state = |s: usize| n + 3 * s;
    let node = |s: Source| match s {
        Source::Variable(v) => v,
        Source::State(s) => state(s),
    };
    let of = |s: Source, row: &Row| match s {
        Source::Variable(v) => row.values[v],
        Source::State(s) => row.states[s],
    };
    let conveyor = |c: usize| state(model.states.len()) + 3 * c;
    out.stocks.resize(conveyor(model.conveyors.len()), false);
    let steps: Vec<(&Row, &Row)> = rows.iter().zip(&rows[1..]).collect();
    let series = |f: &dyn Fn(usize, &Row, &Row) -> f64| -> Vec<f64> {
        let after = steps.iter().enumerate().map(|(t, (a, b))| f(t + 1, a, b));
        std::iter::once(0.0).chain(after).collect()
    };
    let mut changes: Vec<Vec<f64>> = Vec::new();
    // The links into a node that has the value of a tree.
    let mut reads = |tree: &Tree, to: usize, links: &mut Vec<Link>| {
        let mut sources = Vec::new();
        tree.sources(&model.states, &mut sources);
        for s in sources {
            let one = |_: usize, a: &Row, b: &Row| {
                let target = (value(tree, a, None), value(tree, b, None));
                score((of(s, a), of(s, b)), target, value(tree, a, Some((s, b))))
            };
            links.push(Link {
                from: node(s),
                to,
                score: series(&one),
            });
        }
        changes.push(rows.iter().map(|r| value(tree, r, None)).collect());
    };
    for (v, variable) in model.variables.iter().enumerate() {
        if variable.conveyor.is_some() || variable.leaves.is_some() || variable.enters.is_some() {
            continue;
        }
        match (&variable.equation, variable.stock) {
            (Some(tree), _) => reads(tree, v, &mut out.links),
            (None, Some(s)) => {
                // Its one flow is all of its net flow.
                let Tree::Variable(flow) = model.states[s].of else {
                    panic!("a stock's flow is a variable")
                };
                let acts = |_: usize, a: &Row, b: &Row| {
                    f64::from(u8::from(a.values[flow] != b.values[flow]))
                };
                out.links.push(Link {
                    from: flow,
                    to: v,
                    score: series(&acts),
                });
            }
            (None, None) => panic!("it is a stock or has an equation"),
        }
    }
    for (s, one) in model.states.iter().enumerate() {
        let changed = |a: &Row, b: &Row| a.states[s] != b.states[s];
        match one.kind {
            Kind::Stock | Kind::Init => {}
            Kind::Previous => {
                // What it takes is a node, unless it is one.
                let taken = match one.of {
                    Tree::Variable(v) => v,
                    Tree::State(s) if model.states[s].kind != Kind::Init => state(s),
                    _ => {
                        reads(&one.of, state(s) + 1, &mut out.links);
                        state(s) + 1
                    }
                };
                // Its first change is from what it began with.
                let acts = |t: usize, a: &Row, b: &Row| f64::from(u8::from(t > 1 && changed(a, b)));
                out.links.push(Link {
                    from: taken,
                    to: state(s),
                    score: series(&acts),
                });
            }
            Kind::Smooth(time) => {
                let (input, flow) = (state(s) + 1, state(s) + 2);
                out.stocks[state(s)] = true;
                reads(&one.of, input, &mut out.links);
                let taken = |r: &Row| value(&one.of, r, None);
                let flows = |x: f64, r: &Row| (x - r.states[s]) / time;
                let into = |_: usize, a: &Row, b: &Row| {
                    let (xa, xb) = (taken(a), taken(b));
                    let target = (flows(xa, a), flows(xb, b));
                    score((xa, xb), target, flows(xb, a))
                };
                let acts = |_: usize, a: &Row, b: &Row| {
                    f64::from(u8::from(flows(taken(a), a) != flows(taken(b), b)))
                };
                for (from, to, f) in [
                    (input, flow, &into as &dyn Fn(usize, &Row, &Row) -> f64),
                    (flow, state(s), &acts),
                ] {
                    out.links.push(Link {
                        from,
                        to,
                        score: series(f),
                    });
                }
            }
        }
    }
    for (c, one) in model.conveyors.iter().enumerate() {
        // It is a stock, which its net flow changes, and what is on it moves what comes
        // to its end by the one over the transit time.
        let (net, mixed, end) = (conveyor(c), conveyor(c) + 1, conveyor(c) + 2);
        out.stocks[one.of] = true;
        // One that leaves it and comes on again changes nothing.
        let mut flows: HashMap<usize, f64> = HashMap::new();
        for (all, sign) in [(&one.inflows, 1.0), (&one.outflows, -1.0)] {
            all.iter()
                .for_each(|&f| *flows.entry(f).or_default() += sign);
        }
        let mut flows: Vec<(usize, f64)> = flows.into_iter().collect();
        flows.sort_by_key(|f| f.0);
        let net_of = |r: &Row| {
            flows
                .iter()
                .map(|&(f, sign)| sign * r.values[f])
                .sum::<f64>()
        };
        let time = one.time.as_ref().unwrap();
        let mixed_of = |r: &Row, on: f64| on / value(time, r, None);
        let is_still = |r: &Row| with(r, None).is_so(&one.arrest, false);
        let mut add = |from: usize, to: usize, f: &dyn Fn(usize, &Row, &Row) -> f64| {
            let score = series(f);
            out.links.push(Link { from, to, score });
        };
        for &(flow, sign) in &flows {
            add(flow, net, &|_, a, b| {
                let source = (a.values[flow], b.values[flow]);
                let target = (net_of(a), net_of(b));
                score(source, target, target.0 + sign * (source.1 - source.0))
            });
        }
        add(net, one.of, &|_, a, b| {
            // One that is full takes in what it lets go, but for rounding.
            let change = (net_of(b) - net_of(a)) * model.dt;
            f64::from(u8::from(change.abs() > 1e-12 * b.values[one.of].abs()))
        });
        add(one.of, mixed, &|_, a, b| {
            let on = (a.values[one.of], b.values[one.of]);
            score(
                on,
                (mixed_of(a, on.0), mixed_of(b, on.1)),
                mixed_of(a, on.1),
            )
        });
        add(mixed, end, &|_, a, b| {
            f64::from(u8::from(a.ends[c] != b.ends[c]))
        });
        let out_of = one.outflows[0];
        add(end, out_of, &|_, a, b| {
            let passes = a.values[out_of] - a.ends[c] / model.dt;
            let moved = if is_still(a) {
                0.0
            } else {
                b.ends[c] / model.dt + passes
            };
            let ends = (a.ends[c], b.ends[c]);
            score(ends, (a.values[out_of], b.values[out_of]), moved)
        });

        // An inflow is what it asks for, as far as those that are served before it leave
        // room and are within the limit. What others deliver is theirs.
        let is_theirs = |f: &usize| model.variables[*f].leaves.is_some();
        let theirs: Vec<usize> = one.inflows.iter().copied().filter(is_theirs).collect();
        let ours: Vec<usize> = one
            .inflows
            .iter()
            .copied()
            .filter(|f| !is_theirs(f))
            .collect();
        let brings = |r: &Run, port: usize| {
            let sum = |of: &[usize]| of.iter().map(|&f| r.variable(f) * model.dt).sum::<f64>();
            let room = one.capacity.as_ref().map_or(f64::INFINITY, |x| {
                let left = r.tree(x) - r.variable(one.of) + sum(&one.outflows) - sum(&theirs);
                if left < r.tree(x) * 1e-12 {
                    0.0
                } else {
                    left.max(0.0)
                }
            });
            let limit = one.limit.as_ref();
            let open = limit.map_or(f64::INFINITY, |x| r.tree(x).max(0.0) * model.dt);
            let mut left = (room, open);
            let mut of_one = 0.0;
            for &flow in &ours[..=port] {
                of_one = (r.own(flow) * model.dt).max(0.0).min(left.0).min(left.1);
                left = (left.0 - of_one, left.1 - of_one);
            }
            of_one / model.dt
        };
        let mut unscored: Vec<Source> = Vec::new();
        let mut reads = |of: &Option<Tree>| {
            let of = of.iter();
            of.for_each(|x| x.sources(&model.states, &mut unscored));
        };
        reads(&one.arrest);
        for (port, &flow) in ours.iter().enumerate() {
            let mut sources = Vec::new();
            for own in &ours[..=port] {
                let own = model.variables[*own].equation.as_ref().unwrap();
                own.sources(&model.states, &mut sources);
            }
            for x in one.capacity.iter().chain(&one.limit) {
                x.sources(&model.states, &mut sources);
            }
            if one.capacity.is_some() {
                let of = [&[one.of], &one.outflows[..], &theirs[..]].concat();
                sources.extend(of.into_iter().map(Source::Variable));
            }
            sources.sort_by_key(|s| node(*s));
            sources.dedup();
            for s in sources {
                add(node(s), flow, &|_, a, b| {
                    let target = (a.values[flow], b.values[flow]);
                    let still = is_still(a);
                    let moved = if still {
                        0.0
                    } else {
                        brings(&with(a, Some((s, b))), port)
                    };
                    score((of(s, a), of(s, b)), target, moved)
                });
            }
            unscored
                .iter()
                .for_each(|s| add(node(*s), flow, &|_, _, _| 0.0));
        }
        // There is no rule for how much leaks, nor for what changes how material rides.
        let mut reads = |of: &Tree| of.sources(&model.states, &mut unscored);
        reads(time);
        one.sample.iter().for_each(&mut reads);
        for (fraction, &leak) in one.fractions.iter().zip(&one.outflows[1..]) {
            let own = || model.variables[leak].equation.as_ref().unwrap();
            reads(fraction.as_ref().unwrap_or_else(own));
        }
        for put in &one.rules.puts {
            if let Put::Beside(other, leak) = put {
                unscored.push(Source::Variable(model.conveyors[*other].outflows[leak + 1]));
            }
        }
        for (port, &flow) in one.outflows.iter().enumerate() {
            let leaks = (port > 0).then_some(Source::Variable(one.of));
            let of = unscored.iter().copied().chain(leaks);
            of.for_each(|s| add(node(s), flow, &|_, _, _| 0.0));
        }
        changes.push(rows.iter().map(net_of).collect());
        changes.push(rows.iter().map(|r| mixed_of(r, r.values[one.of])).collect());
        changes.push(rows.iter().map(|r| r.ends[c]).collect());
    }
    changes.extend((0..n).map(|v| rows.iter().map(|r| r.values[v]).collect::<Vec<f64>>()));
    changes.extend((0..model.states.len()).map(|s| rows.iter().map(|r| r.states[s]).collect()));
    for (s, one) in model.states.iter().enumerate() {
        if let Kind::Smooth(_) = one.kind {
            let away = |r: &Row| value(&one.of, r, None) - r.states[s];
            changes.push(rows.iter().map(away).collect());
        }
    }
    changes.iter().for_each(|of| mark(of, &mut out.clear));
    out
}

/// Marks the steps at which something changes by so little beside its size that
/// it could be the rounding of something.
pub fn mark(series: &[f64], clear: &mut [bool]) {
    for (t, w) in series.windows(2).enumerate() {
        let (change, size) = ((w[1] - w[0]).abs(), w[0].abs().max(w[1].abs()));
        if change > 0.0 && change <= 1e-6 * size.max(1e-3) {
            clear[t + 1] = false;
        }
    }
}
