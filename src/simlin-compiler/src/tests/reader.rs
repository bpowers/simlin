// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A reader of models without arrays that shares nothing with the crate: its
//! own parser, its own arithmetic and its own steps, each value worked out when
//! something asks for it. It has what the random models are written out in, and
//! no more.

use std::cell::RefCell;
use std::collections::HashMap;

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
            _ => match (self.names.get(&word), word.parse()) {
                (Some(&v), _) => Tree::Variable(v),
                (None, Ok(number)) => Tree::Number(number),
                _ => panic!("'{word}' is nothing"),
            },
        }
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

struct Variable {
    name: String,
    /// None for a stock's, which is a state.
    equation: Option<Tree>,
    initial: Option<Tree>,
    stock: Option<usize>,
}

/// A run, where it stands.
struct Run<'a> {
    variables: &'a [Variable],
    states: &'a [State],
    /// Numbers that variables are given, from now on.
    given: Vec<(usize, f64)>,
    time: f64,
    /// What each state is; none until the run has started, while a state is what
    /// it starts at.
    is: Option<Vec<f64>>,
    /// The values that were asked for since the time or a state changed.
    known: RefCell<Vec<Option<f64>>>,
}

fn equal(a: f64, b: f64) -> bool {
    let near = |f: f64| f.to_bits().abs_diff(b.to_bits()) <= 4 && a.signum() == b.signum();
    a == b || (a - b).abs() <= f64::EPSILON || a.is_nan() && b.is_nan() || a.is_finite() && near(a)
}

impl Run<'_> {
    fn variable(&self, v: usize) -> f64 {
        let known = self.known.borrow()[v];
        known.unwrap_or_else(|| {
            let variable = &self.variables[v];
            let initial = variable.initial.as_ref().filter(|_| self.is.is_none());
            let given = self.given.iter().find(|g| g.0 == v);
            let value = match (given, variable.stock) {
                (Some(given), _) => given.1,
                (None, Some(stock)) => self.state(stock),
                (None, None) => {
                    let own = initial.or(variable.equation.as_ref());
                    self.tree(own.expect("it is a stock or has an equation"))
                }
            };
            self.known.borrow_mut()[v] = Some(value);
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

    fn tree(&self, tree: &Tree) -> f64 {
        let truth = |b: bool| f64::from(u8::from(b));
        let holds = |x: f64| !equal(x, 0.0);
        match tree {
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

    /// One step from where it stands, by so many stages.
    fn step(&mut self, dt: f64, stages: usize) {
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
        self.go(
            time + dt,
            next.map(|(x, lagged)| lagged.unwrap_or(x)).collect(),
        );
    }
}

/// A model that was read.
struct Model {
    names: HashMap<String, usize>,
    variables: Vec<Variable>,
    states: Vec<State>,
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
    let mut equations = Vec::new();
    for line in model.lines() {
        if let Some(clock) = line.strip_prefix("run 0 to ") {
            let clock: Vec<&str> = clock.split(' ').collect();
            dt = clock[2].parse().unwrap();
            last = (clock[0].parse::<f64>().unwrap() / dt) as usize;
            stages = clock.get(3).map_or(1, |rk| rk[2..].parse().unwrap());
            continue;
        }
        let (name, equation) = line.split_once(" = ").expect("a line is an equation");
        equations.push((name, equation));
    }
    // An `init` is of the variable before it.
    let own = equations.iter().filter(|e| !e.0.starts_with("init "));
    text.names = own
        .enumerate()
        .map(|(v, e)| (e.0.trim_start_matches("stock ").to_string(), v))
        .collect();
    let mut variables: Vec<Variable> = Vec::new();
    for (name, equation) in equations {
        if name.starts_with("init ") {
            variables.last_mut().unwrap().initial = Some(text.tree(equation));
            continue;
        }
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
        variables.push(Variable {
            name: name.trim_start_matches("stock ").to_string(),
            equation: stock.is_none().then(|| text.tree(equation)),
            initial: None,
            stock,
        });
    }
    Model {
        names: text.names,
        variables,
        states: text.states,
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
}

impl Model {
    /// Every step of a run, which from step `at` on has the numbers that some
    /// variables are `given`.
    fn run(&self, (at, given): (usize, &[(&str, f64)])) -> Vec<Row> {
        let variables = &self.variables;
        let mut run = Run {
            variables,
            states: &self.states,
            given: Vec::new(),
            time: 0.0,
            is: None,
            known: RefCell::new(vec![None; variables.len()]),
        };
        let first = (0..run.states.len()).map(|s| run.state(s)).collect();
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
            });
            run.step(self.dt, self.stages);
        }
        rows
    }
}

/// The value of every variable at every step of a model's run, by their names'
/// order, which from step `at` on has the numbers that some are `given`.
pub fn read(text: &str, given: (usize, &[(&str, f64)])) -> Vec<(String, Vec<f64>)> {
    let model = model(text);
    let rows = model.run(given);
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
/// to another -- what a `PREVIOUS` takes and gives, the insides of a smooth -- is
/// a node too, with a number after the variables'.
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
    let model = model(text);
    let rows = model.run(given);
    let n = model.variables.len();
    let mut out = Scored {
        names: model.variables.iter().map(|v| v.name.clone()).collect(),
        stocks: model.variables.iter().map(|v| v.stock.is_some()).collect(),
        links: Vec::new(),
        clear: vec![true; rows.len()],
    };
    // A tree over what a step had, with one of its sources moved to what the
    // next one has.
    let value = |tree: &Tree, row: &Row, moved: Option<(Source, &Row)>| {
        let (mut values, mut states) = (row.values.clone(), row.states.clone());
        match moved {
            Some((Source::Variable(v), next)) => values[v] = next.values[v],
            Some((Source::State(s), next)) => states[s] = next.states[s],
            None => {}
        }
        let run = Run {
            variables: &model.variables,
            states: &model.states,
            given: Vec::new(),
            time: row.time,
            is: Some(states),
            known: RefCell::new(values.into_iter().map(Some).collect()),
        };
        run.tree(tree)
    };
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
    out.stocks.resize(n + 3 * model.states.len(), false);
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
