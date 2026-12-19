// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The search for every loop whose links all act at one time.
//!
//! A cycle's score is the product of its links' scores, so it acts at a row only
//! where each of them does. The search carries the rows that every link so far
//! acts at and turns back when there are none, which finds every loop that ever
//! acted and nothing else. That is exact, and can still be too much, so the work
//! and the memory have limits. Past them the strongest loops at each row are
//! looked for instead ([`super::strong`]) and added to those that were seen, and
//! the answer says that it was cut short. Everything that takes time is counted
//! as work, copying too, and the search can be stopped at any point and gone on
//! with, so one that takes long need not hold anything up.

use std::collections::HashSet;

use super::choose::{Found, around, choose, related, tell};
use super::edges::{Budget, Edges, Node, collapse};
use super::links::grouped;
use super::strong::Strong;
use super::tally::{Kin, Seen, Tally};
use crate::dims::NONE;
use crate::names::Map;

/// What is asked of a search, and what it may cost. The same limits give the
/// same answer on every machine.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// How many loops are told at most, and how many families.
    pub most: usize,
    /// How much of its group's activity a loop has to be at some row to be worth
    /// telling (the papers' cutoff too: the reference, section 12.8).
    pub worth: f64,
    /// Links tried and numbers read, about a nanosecond and a half each: so
    /// much to see all loops, and so much again to look for the strongest if it
    /// is not enough.
    pub work: u64,
    /// Numbers held for the paths of cycles that may be worth telling.
    pub kept: usize,
    /// Numbers held for what the loops of each family add up to. Past it a
    /// family is of the loops told, and not of all that were seen.
    pub families: usize,
    /// How many families are looked for at most: past it the strongest are looked
    /// for at once, as where the work was too much.
    pub lines: usize,
    /// How many rows are looked at for the strongest loops, from the first on.
    pub rows: usize,
    /// How many numbers the scores of links may be: 80 MB.
    pub scores: usize,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            most: 200,
            worth: 0.001,
            work: 100_000_000,
            kept: 4_000_000,
            families: 8_000_000,
            lines: usize::MAX,
            rows: usize::MAX,
            scores: 10_000_000,
        }
    }
}

impl Ask {
    /// What is asked of a search of the structure ([`super::settled`]):
    /// every loop is as good as any, but a shorter one is stronger, and every
    /// row is like the next. A large model has more loops by its structure than
    /// anyone can count, which is known as soon as there are more than can be
    /// told, and the shortest are soon found.
    pub fn of_structure() -> Ask {
        let most = Ask::default().most;
        Ask {
            worth: 0.0,
            work: 20_000_000,
            lines: most,
            rows: 2,
            ..Ask::default()
        }
    }
}

/// The edges still to be searched, by the node they leave and the node they
/// enter.
struct Rest {
    into: Vec<Vec<u32>>,
    out: Vec<Vec<u32>>,
    /// Whether each edge is still one of them. The lists can hold others until
    /// they are tidied, but the numbers of ways in and out of each node are
    /// right.
    alive: Vec<bool>,
    ways: Vec<(u32, u32)>,
    /// Nodes whose lists hold others.
    untidy: Vec<u32>,
    /// Nodes that may have come to have one way in or one way out.
    todo: Vec<u32>,
}

impl Rest {
    /// The `first` of the edges, but for those that are cycles by themselves,
    /// which are returned.
    fn new(edges: &Edges, first: u32, n: usize) -> (Rest, Vec<u32>) {
        let mut rest = Rest {
            into: vec![Vec::new(); n],
            out: vec![Vec::new(); n],
            alive: vec![false; edges.len()],
            ways: vec![(0, 0); n],
            untidy: Vec::new(),
            todo: (0..n as u32).collect(),
        };
        let closed = (0..first).filter(|&e| !rest.add(edges, e)).collect();
        (rest, closed)
    }

    fn add(&mut self, edges: &Edges, e: u32) -> bool {
        let (from, to) = (edges.from[e as usize], edges.to[e as usize]);
        self.alive.resize(edges.len(), false);
        if from != to {
            self.out[from as usize].push(e);
            self.into[to as usize].push(e);
            self.ways[from as usize].1 += 1;
            self.ways[to as usize].0 += 1;
            self.alive[e as usize] = true;
        }
        from != to
    }

    fn tidy(&mut self, v: u32, budget: &mut Budget) {
        let (into, out) = (&mut self.into[v as usize], &mut self.out[v as usize]);
        budget.spend(into.len() + out.len());
        into.retain(|&e| self.alive[e as usize]);
        out.retain(|&e| self.alive[e as usize]);
    }

    /// Takes a node and its edges out.
    fn remove(&mut self, edges: &Edges, v: u32, budget: &mut Budget) -> (Vec<u32>, Vec<u32>) {
        self.tidy(v, budget);
        let into = std::mem::take(&mut self.into[v as usize]);
        let out = std::mem::take(&mut self.out[v as usize]);
        for &e in into.iter().chain(&out) {
            let (from, to) = (edges.from[e as usize], edges.to[e as usize]);
            self.alive[e as usize] = false;
            self.ways[from as usize].1 -= 1;
            self.ways[to as usize].0 -= 1;
            let other = if from == v { to } else { from };
            self.untidy.push(other);
            self.todo.push(other);
        }
        (into, out)
    }

    /// Joins the edges of a node with one way in or one way out, at which a
    /// cycle has no choice, and adds those that came back to where they began to
    /// `closed`: they are cycles. Done until every node left has more of both,
    /// there is little left to search.
    fn join(&mut self, v: u32, edges: &mut Edges, budget: &mut Budget, closed: &mut Vec<u32>) {
        let (a, b) = self.ways[v as usize];
        budget.spend(1);
        if a + b == 0 || a > 1 && b > 1 {
            return;
        }
        let (into, out) = self.remove(edges, v, budget);
        for (&x, &y) in into.iter().flat_map(|x| out.iter().map(move |y| (x, y))) {
            budget.spend(2 * edges.rows);
            if let Some(e) = edges.pair(x, y)
                && !self.add(edges, e)
            {
                closed.push(e);
            }
        }
    }

    fn ways_through(&self, v: u32) -> u64 {
        let (a, b) = self.ways[v as usize];
        u64::from(a) * u64::from(b)
    }

    /// The node with the most ways through it.
    fn busiest(&self) -> Option<u32> {
        (0..self.out.len() as u32)
            .max_by_key(|&v| (self.ways_through(v), std::cmp::Reverse(v)))
            .filter(|&v| self.ways_through(v) > 0)
    }
}

/// A walk through every simple cycle that passes one node and whose links ever
/// act together. Where it is lies in here, so it can
/// stop anywhere and go on.
struct Walk {
    root: u32,
    /// Whether there is a way back to the root from each node.
    back: Vec<bool>,
    /// The nodes of the path, and which of their edges is next.
    stack: Vec<(u32, u32)>,
    /// Its edges, and whether it is at a node.
    path: Vec<u32>,
    on: Vec<bool>,
    /// The rows it acts at, up to each of its nodes.
    acting: Vec<u64>,
}

impl Walk {
    fn new(edges: &Edges, rest: &mut Rest, root: u32, budget: &mut Budget) -> Walk {
        let mut untidy = std::mem::take(&mut rest.untidy);
        untidy.sort_unstable();
        untidy.dedup();
        untidy.into_iter().for_each(|v| rest.tidy(v, budget));
        let n = rest.out.len();
        let mut back = vec![false; n];
        let mut todo = vec![root];
        back[root as usize] = true;
        while let Some(v) = todo.pop() {
            budget.spend(1 + rest.into[v as usize].len());
            for &e in &rest.into[v as usize] {
                let w = edges.from[e as usize];
                if !std::mem::replace(&mut back[w as usize], true) {
                    todo.push(w);
                }
            }
        }
        Walk {
            root,
            back,
            stack: vec![(root, 0)],
            path: Vec::new(),
            on: vec![false; n],
            acting: vec![u64::MAX; edges.words],
        }
    }

    /// Goes on, showing each cycle to `seen`, until there are no more (`true`)
    /// or the work is up.
    fn go(
        &mut self,
        edges: &Edges,
        nodes: &[Node],
        rest: &Rest,
        ask: &Ask,
        budget: &mut Budget,
        seen: &mut Seen,
    ) -> bool {
        let words = edges.words;
        let Walk {
            root,
            back,
            stack,
            path,
            on,
            acting,
        } = self;
        while budget.more() {
            let Some((v, next)) = stack.last_mut() else {
                return true;
            };
            let Some(&e) = rest.out[*v as usize].get(*next as usize) else {
                on[*v as usize] = false;
                stack.pop();
                path.pop();
                acting.truncate(acting.len() - words);
                continue;
            };
            *next += 1;
            budget.spend(1 + words / 2);
            let w = edges.to[e as usize];
            if on[w as usize] || !back[w as usize] {
                continue;
            }
            let from = acting.len() - words;
            let mut any = 0;
            for (k, b) in edges.bits(e).iter().enumerate() {
                let both = acting[from + k] & b;
                any |= both;
                acting.push(both);
            }
            if any == 0 {
                acting.truncate(from + words);
                continue;
            }
            path.push(e);
            if w != *root {
                on[w as usize] = true;
                stack.push((w, 0));
                continue;
            }
            seen.show(edges, nodes, path, ask, budget);
            path.pop();
            acting.truncate(from + words);
        }
        false
    }
}

/// What is left to do to see every cycle.
struct All {
    rest: Rest,
    closed: Vec<u32>,
    walk: Option<Walk>,
}

impl All {
    /// The cycles of the `first` edges.
    fn new(edges: &Edges, first: u32, n: usize, budget: &mut Budget) -> All {
        let (rest, closed) = Rest::new(edges, first, n);
        budget.spend(first as usize + n);
        All {
            rest,
            closed,
            walk: None,
        }
    }

    /// Goes on until every cycle has been shown to `seen` (`true`) or the work
    /// is up: those a contraction closed, then all through the busiest node,
    /// then those of the rest without it, which is simpler each time.
    fn go(
        &mut self,
        edges: &mut Edges,
        nodes: &[Node],
        ask: &Ask,
        budget: &mut Budget,
        seen: &mut Seen,
    ) -> bool {
        while budget.more() {
            if let Some(walk) = &mut self.walk {
                if walk.go(edges, nodes, &self.rest, ask, budget, seen) {
                    self.rest.remove(edges, walk.root, budget);
                    self.walk = None;
                }
            } else if let Some(e) = self.closed.pop() {
                seen.show(edges, nodes, &[e], ask, budget);
            } else if let Some(v) = self.rest.todo.pop() {
                self.rest.join(v, edges, budget, &mut self.closed);
            } else {
                budget.spend(nodes.len());
                match self.rest.busiest() {
                    Some(root) => {
                        self.walk = Some(Walk::new(edges, &mut self.rest, root, budget));
                    }
                    None => return true,
                }
            }
        }
        false
    }

    /// Begins to look for the strongest instead, among the edges that are left
    /// when the nodes with no choice are joined.
    fn strongest(mut self, edges: &mut Edges, rows: usize, budget: &mut Budget) -> Strong {
        while let Some(v) = self.rest.todo.pop() {
            self.rest.join(v, edges, budget, &mut self.closed);
        }
        for v in 0..self.rest.out.len() as u32 {
            self.rest.tidy(v, budget);
        }
        let out = std::mem::take(&mut self.rest.out);
        let ways = |v| self.rest.ways_through(v);
        let mut strong = Strong::new(out, &ways, rows.min(edges.rows));
        let closed = self.closed.iter().map(|&e| edges.turned(&[e]));
        strong.found.extend(closed);
        strong
    }
}

enum Stage {
    All(All),
    Strong(Strong),
    Done,
}

/// A search for loops that can be gone on with a piece at a time.
pub struct Search {
    ask: Ask,
    /// The places that are nodes, and what is known of each. The edges between
    /// them go by where they are here.
    places: Vec<u32>,
    nodes: Vec<Node>,
    edges: Edges,
    /// How many of the edges the search began with.
    first: u32,
    budget: Budget,
    stage: Stage,
    seen: Seen,
    /// Whether every way through a macro was followed.
    whole: bool,
    complete: bool,
}

impl Search {
    /// Begins to search `edges`, whose ends are places that `at` tells about.
    pub fn new(mut edges: Edges, at: &[Node], ask: Ask) -> Search {
        let mut budget = Budget::new(ask.work);
        inside(&mut edges, at.len());
        let (mut edges, whole) = collapse(edges, at, &mut budget);
        inside(&mut edges, at.len());
        let mut places: Vec<u32> = edges.from.clone();
        places.sort_unstable();
        places.dedup();
        let mut of = vec![NONE; at.len()];
        for (i, &p) in places.iter().enumerate() {
            of[p as usize] = i as u32;
        }
        let ends = edges.from.iter_mut().chain(&mut edges.to);
        ends.for_each(|p| *p = of[*p as usize]);
        let nodes: Vec<Node> = places.iter().map(|&p| at[p as usize]).collect();
        edges.mark(&nodes, at);
        budget.spend(edges.numbers() + at.len());
        let first = edges.len() as u32;
        let all = All::new(&edges, first, nodes.len(), &mut budget);
        Search {
            ask,
            seen: Seen::new(&nodes),
            places,
            nodes,
            edges,
            first,
            budget,
            stage: Stage::All(all),
            whole,
            complete: false,
        }
    }

    /// Whether it saw every loop, as soon as that is known.
    pub fn sees_all(&self) -> Option<bool> {
        match self.stage {
            Stage::All(_) => None,
            Stage::Strong(_) => Some(false),
            Stage::Done => Some(self.complete),
        }
    }

    /// Goes on for about `work` (two million is some milliseconds) and says
    /// whether it is done.
    pub fn advance(&mut self, work: u64) -> bool {
        let end = self.budget.spent.saturating_add(work);
        loop {
            self.budget.until = end.min(self.budget.limit);
            let (edges, budget) = (&mut self.edges, &mut self.budget);
            let is_over = match &mut self.stage {
                Stage::Done => return true,
                Stage::All(all) => {
                    let (nodes, seen) = (&self.nodes, &mut self.seen);
                    self.complete = all.go(edges, nodes, &self.ask, budget, seen) && self.whole;
                    self.complete
                }
                Stage::Strong(strong) => {
                    while budget.more() && strong.look(edges, budget) {}
                    budget.more()
                }
            };
            if !is_over && !self.budget.over() {
                return false;
            }
            self.turn();
        }
    }

    /// Goes from one stage to the next.
    fn turn(&mut self) {
        self.stage = match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::All(_) if !self.complete && self.whole => {
                self.seen.unfold(&mut self.edges, self.first);
                let budget = &mut self.budget;
                budget.limit = budget.spent + self.ask.work;
                let all = All::new(&self.edges, self.first, self.nodes.len(), budget);
                Stage::Strong(all.strongest(&mut self.edges, self.ask.rows, budget))
            }
            Stage::Strong(strong) => {
                self.add(strong.found);
                Stage::Done
            }
            _ => Stage::Done,
        };
    }

    /// Adds the strongest loops to those that were seen. Of those that were,
    /// the paths are known of any that is more than a trifle.
    fn add(&mut self, strong: HashSet<Vec<u32>>) {
        // What was joined to find them is of no more use.
        self.edges.truncate(self.first as usize);
        let (edges, seen) = (&self.edges, &mut self.seen);
        let paths = seen.starts.windows(2).map(|w| &seen.maybe[w[0]..w[1]]);
        let known: HashSet<Vec<u32>> = paths.map(|path| edges.turned(path)).collect();
        let mut new: Vec<&Vec<u32>> = strong.difference(&known).collect();
        new.sort();
        let ask = Ask {
            kept: usize::MAX,
            ..self.ask
        };
        for path in new {
            seen.show(edges, &self.nodes, path, &ask, &mut self.budget);
        }
    }

    /// Picks the loops and the families that say most of what was seen, and all
    /// the loops `kept` by their variables, whatever they are worth. Nothing
    /// not yet seen is counted.
    pub fn finish(mut self, kept: &[Vec<u32>]) -> Found {
        if let Stage::Strong(strong) = std::mem::replace(&mut self.stage, Stage::Done) {
            self.add(strong.found);
        }
        let Seen {
            mut tallies,
            found,
            maybe,
            starts,
            families,
            ..
        } = self.seen;
        tallies.iter_mut().for_each(Tally::settle);
        let (nodes, edges) = (&self.nodes, &self.edges);
        let paths: Vec<&[u32]> = starts.windows(2).map(|w| &maybe[w[0]..w[1]]).collect();
        let (worth, single, mut cycles) = choose(edges, nodes, &paths, &tallies, &self.ask);
        for variables in kept {
            let budget = &mut Budget::new(self.ask.work);
            for path in around(edges, self.first, nodes, variables, budget) {
                let turned = edges.turned(&path);
                if cycles.iter().all(|c| edges.turned(&c.path) != turned) {
                    cycles.push(tell(edges, nodes, &path, &tallies));
                }
            }
        }
        // A loop is told without its family having been added up where the
        // families were too many, and where the search never came to one that is
        // kept: it is then of those told.
        let is_counted = self.complete && families.is_some();
        let mut families = families.unwrap_or_default();
        let mut of_told: Map<(u32, u64), Kin> = Map::default();
        for c in &cycles {
            let (mark, is_of_array) = edges.mark_of(&c.path);
            let family = (c.group, mark);
            if is_of_array && !families.contains_key(&family) {
                let kin = of_told.entry(family).or_default();
                kin.add(edges.rows, &c.path, 0, &c.score);
            }
        }
        families.extend(of_told);
        let (of_arrays, families) = related(edges, families, &cycles, &tallies, &self.ask);
        // One that is told by its name need not be worth it.
        let lines = is_counted.then(|| (single + of_arrays).max(families.len()));
        let mut edges = self.edges;
        let ends = edges.from.iter_mut().chain(&mut edges.to);
        ends.for_each(|p| *p = self.places[*p as usize]);
        Found {
            edges,
            cycles,
            families,
            tallies,
            found,
            worth,
            lines,
            complete: self.complete,
        }
    }
}

/// Leaves only the edges between nodes that reach each other.
fn inside(edges: &mut Edges, n: usize) {
    let group = grouped(n, edges.ends());
    edges.retain(|edges, e| {
        let (from, to) = (edges.from[e], edges.to[e]);
        let group = |v: u32| group[v as usize];
        from == to || group(from) != NONE && group(from) == group(to)
    });
}
