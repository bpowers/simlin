// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Links as the search for loops has them: each with its score at every row and
//! the rows it acts at, and what nobody sees left out.

use super::links::By;
use simlin_base::dimensions::NONE;
use simlin_base::names::Map;

/// What there is to know of a place.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// The variable it is of.
    pub variable: u32,
    /// Whether a person wrote that variable.
    pub shown: bool,
    /// Whether it is part of another's equation, and no node of its own.
    pub hidden: bool,
    /// Whether a way that comes from it is told by a function that it is of. One that is
    /// not is told as if the equation read what the way comes from.
    pub named: bool,
    pub stock: bool,
    /// Whether it is one element of several.
    pub element: bool,
    /// The group of places that feed each other, against whose loops one
    /// through it is measured.
    pub group: u32,
}

/// Links to search, each with its score at every row, and one bit for each row
/// that it acts at.
#[derive(Default)]
pub struct Edges {
    pub rows: usize,
    /// Whether the scores say no more than which sign each edge has, by one that is
    /// the same at every row, or by both where it has none ([`unsettled`]).
    pub signs: bool,
    pub words: usize,
    pub from: Vec<u32>,
    pub to: Vec<u32>,
    pub of: Vec<Of>,
    /// What each adds to the mark of a family, and whether it touches an array
    /// ([`Edges::mark_of`]).
    marks: Vec<(u64, bool)>,
    series: Vec<f64>,
    bits: Vec<u64>,
}

/// What an edge stands for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Of {
    Link(u32),
    /// The strongest way at each row through nodes that nobody sees, the last of
    /// them this one.
    Through(u32),
    /// Two edges one after the other, where nothing else goes in or nothing
    /// else goes out.
    Pair(u32, u32),
}

/// How many rows it takes to tell signs by: enough that what has none has both by
/// chance too, for as many loops as are told.
pub const TRIES: usize = 33;

/// The scores of what is of either sign, a plus at some rows and a minus at others
/// as `key` says.
pub fn unsettled(key: u64, size: f64) -> impl Iterator<Item = f64> {
    let mut bits = (key + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    bits ^= bits >> 29;
    let one = move |t| {
        if bits >> (t % 64) & 1 == 1 {
            size
        } else {
            -size
        }
    };
    (0..TRIES).map(move |t| if t == 0 { 0.0 } else { one(t) })
}

/// Adds one more way of going the same way to those that `all` stands for, where
/// only signs matter. One that does nothing beside the others is not counted, and
/// if two are of different signs the whole has none.
fn agree(all: &mut Vec<f64>, one: &[f64], key: u64) {
    let (size, more) = (all[1].abs(), one[1].abs());
    if more > 2.0 * size {
        all.copy_from_slice(one);
    } else if size <= 2.0 * more && all.iter().zip(one).any(|(a, b)| a * b < 0.0) {
        *all = unsettled(key, size).collect();
    }
}

fn acts(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

impl Edges {
    pub fn new(rows: usize, signs: bool) -> Edges {
        Edges {
            rows,
            signs,
            words: rows.div_ceil(64),
            ..Edges::default()
        }
    }

    pub fn len(&self) -> usize {
        self.from.len()
    }

    pub fn ends(&self) -> impl Iterator<Item = (u32, u32)> + Clone + '_ {
        self.from.iter().copied().zip(self.to.iter().copied())
    }

    /// How many numbers its series are.
    pub fn numbers(&self) -> usize {
        self.series.len()
    }

    pub fn series(&self, e: u32) -> &[f64] {
        &self.series[e as usize * self.rows..][..self.rows]
    }

    pub fn bits(&self, e: u32) -> &[u64] {
        &self.bits[e as usize * self.words..][..self.words]
    }

    /// Adds an edge unless it never acts. The first row is before any change, so
    /// nothing acts there.
    pub fn push(
        &mut self,
        from: u32,
        to: u32,
        of: Of,
        series: impl Iterator<Item = f64>,
    ) -> Option<u32> {
        let (at, bits) = (self.series.len(), self.bits.len());
        self.series.extend(series);
        self.bits.resize(bits + self.words, 0);
        for (t, &v) in self.series[at..].iter().enumerate().skip(1) {
            self.bits[bits + t / 64] |= u64::from(acts(v)) << (t % 64);
        }
        if self.bits[bits..].iter().all(|&w| w == 0) {
            self.series.truncate(at);
            self.bits.truncate(bits);
            return None;
        }
        self.from.push(from);
        self.to.push(to);
        self.of.push(of);
        self.marks.push(match of {
            Of::Pair(a, b) => self.mark_of(&[a, b]),
            _ => (0, false),
        });
        Some(self.from.len() as u32 - 1)
    }

    /// Gives each edge its part of a family's mark. `places` is of the places
    /// that an edge can go through.
    pub fn mark(&mut self, nodes: &[Node], places: &[Node]) {
        for e in 0..self.len() {
            let (from, to) = (&nodes[self.from[e] as usize], &nodes[self.to[e] as usize]);
            let through = if let Of::Through(last) = self.of[e] {
                places[last as usize].variable
            } else {
                NONE
            };
            let ends = u64::from(from.variable) << 32 | u64::from(to.variable);
            let mark = mix(mix(ends).wrapping_add(u64::from(through)));
            self.marks[e] = (mark, from.element || to.element);
        }
    }

    /// The mark of the family a cycle is of, and whether it touches an array: a
    /// loop that does not is a family by itself. Loops through the same
    /// variables by the same ways, whatever the elements, add up to one mark,
    /// wherever they begin.
    pub fn mark_of(&self, path: &[u32]) -> (u64, bool) {
        let marks = path.iter().map(|&e| self.marks[e as usize]);
        marks.fold((0, false), |(sum, array), (mark, touches)| {
            (sum.wrapping_add(mark), array | touches)
        })
    }

    /// Keeps the edges `stays` says, in order.
    pub fn retain(&mut self, stays: impl Fn(&Edges, usize) -> bool) {
        let (rows, words) = (self.rows, self.words);
        let mut n = 0;
        for e in 0..self.len() {
            if !stays(self, e) {
                continue;
            }
            if n < e {
                (self.from[n], self.to[n], self.of[n]) = (self.from[e], self.to[e], self.of[e]);
                self.series.copy_within(e * rows..(e + 1) * rows, n * rows);
                self.bits.copy_within(e * words..(e + 1) * words, n * words);
            }
            n += 1;
        }
        self.truncate(n);
    }

    pub fn truncate(&mut self, n: usize) {
        self.from.truncate(n);
        self.to.truncate(n);
        self.of.truncate(n);
        self.marks.truncate(n);
        self.series.truncate(n * self.rows);
        self.bits.truncate(n * self.words);
    }

    /// Adds a path to `out` as edges between shown nodes.
    pub fn unfold(&self, path: &[u32], out: &mut Vec<u32>) {
        for &e in path {
            match self.of[e as usize] {
                Of::Pair(a, b) => self.unfold(&[a, b], out),
                _ => out.push(e),
            }
        }
    }

    /// A cycle as edges between shown nodes from the least of them, which is the
    /// same for the same cycle wherever its path begins.
    pub fn turned(&self, path: &[u32]) -> Vec<u32> {
        let mut out = Vec::new();
        self.unfold(path, &mut out);
        let least = (0..out.len()).min_by_key(|&i| out[i]).unwrap_or(0);
        out.rotate_left(least);
        out
    }

    /// The edge that is `a` and then `b`, unless the two never act together.
    pub fn pair(&mut self, a: u32, b: u32) -> Option<u32> {
        if self
            .bits(a)
            .iter()
            .zip(self.bits(b))
            .all(|(x, y)| x & y == 0)
        {
            return None;
        }
        let both = self.series(a).iter().zip(self.series(b));
        let series: Vec<f64> = both.map(|(x, y)| x * y).collect();
        self.push(
            self.from[a as usize],
            self.to[b as usize],
            Of::Pair(a, b),
            series.into_iter(),
        )
    }
}

/// Another number for each, with every bit of it hanging on all of `x`
/// (SplitMix64's step). Marks are added up around a cycle, and with anything near
/// to a sum of the two ends of an edge it would not matter which goes to which.
fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ x >> 31
}

/// Work done, how much there is to do before a search is stopped to be gone on
/// with, and how much in all.
pub struct Budget {
    pub spent: u64,
    pub until: u64,
    pub limit: u64,
}

impl Budget {
    pub fn new(limit: u64) -> Budget {
        Budget {
            spent: 0,
            until: limit,
            limit,
        }
    }

    #[inline(always)]
    pub fn spend(&mut self, work: usize) {
        self.spent += work as u64;
    }

    #[inline(always)]
    pub fn more(&self) -> bool {
        self.spent < self.until
    }

    pub fn over(&self) -> bool {
        self.spent >= self.limit
    }
}

/// A way from a node to another through a part, by the least of its places, and
/// the last node before the other.
#[derive(Clone, Copy)]
struct Through {
    from: u32,
    to: u32,
    part: u32,
    last: u32,
}

/// The strongest ways through parts that nobody sees, in the order they were
/// found.
struct Ways<'a> {
    edges: &'a Edges,
    out: &'a By,
    nodes: &'a [Node],
    on: Vec<bool>,
    best: Vec<(Through, Vec<f64>)>,
    known: Map<(u32, u32, u32), usize>,
    budget: &'a mut Budget,
}

impl Ways<'_> {
    fn walk(&mut self, start: u32, part: u32, at: u32, so_far: &[f64]) {
        self.on[at as usize] = true;
        for &e in self.out.of(at) {
            let to = self.edges.to[e as usize];
            if self.on[to as usize] || !self.budget.more() {
                continue;
            }
            self.budget.spend(2 * so_far.len());
            let both = so_far.iter().zip(self.edges.series(e));
            let score: Vec<f64> = both.map(|(a, b)| a * b).collect();
            if !score.iter().any(|&v| acts(v)) {
                continue;
            }
            if self.nodes[to as usize].hidden {
                self.walk(start, part, to, &score);
                continue;
            }
            let i = *self.known.entry((start, to, part)).or_insert_with(|| {
                let way = Through {
                    from: start,
                    to,
                    part,
                    last: at,
                };
                self.best.push((way, vec![0.0; score.len()]));
                self.best.len() - 1
            });
            if self.edges.signs {
                agree(&mut self.best[i].1, &score, i as u64);
                continue;
            }
            let best = self.best[i].1.iter_mut().zip(&score);
            best.filter(|(b, s)| s.abs() > b.abs())
                .for_each(|(b, s)| *b = *s);
        }
        self.on[at as usize] = false;
    }
}

/// Replaces nodes that nobody sees -- a macro's insides, a net flow -- by edges
/// straight through them, and says whether every way through was followed.
///
/// Between two nodes and through one macro there is one edge, which at each row
/// is the strongest simple path (the reference, sections 6.3 and 6.4). Where the
/// macro is an array of them, or a `PREVIOUS` in a sum takes an array, a source
/// that several elements read moves them all at once: the ways through the
/// elements are one edge too, and their scores add up. So do those of a way that has no
/// name, by what a conveyor keeps, and of the edge that it is told as: they are one
/// thing to whoever reads of it.
///
/// A loop that stays inside a macro goes with it. One from a variable back to
/// itself is kept where it goes through a stock: `x` reading a smooth of itself
/// is a loop, and `x` reading what it was a step ago is not.
pub fn collapse(edges: Edges, nodes: &[Node], budget: &mut Budget) -> (Edges, bool) {
    let hidden = |v: u32| nodes[v as usize].hidden;
    if !edges.ends().any(|(a, b)| hidden(a) || hidden(b)) {
        return (edges, true);
    }
    let n = nodes.len();
    let out = By::new(n, edges.ends());
    // Hidden nodes that touch are of one macro, or of several with nothing to
    // see between them.
    let mut part: Vec<u32> = (0..n as u32).collect();
    fn root(part: &mut [u32], mut v: u32) -> u32 {
        while part[v as usize] != v {
            part[v as usize] = part[part[v as usize] as usize];
            v = part[v as usize];
        }
        v
    }
    for (a, b) in edges.ends().filter(|&(a, b)| hidden(a) && hidden(b)) {
        let (a, b) = (root(&mut part, a), root(&mut part, b));
        part[a.max(b) as usize] = a.min(b);
    }
    let mut holds = vec![false; n];
    for v in 0..n as u32 {
        let r = root(&mut part, v);
        holds[r as usize] |= hidden(v) && nodes[v as usize].stock;
    }
    let mut ways = Ways {
        edges: &edges,
        out: &out,
        nodes,
        on: vec![false; n],
        best: Vec::new(),
        known: Map::default(),
        budget,
    };
    for (e, (from, to)) in edges.ends().enumerate() {
        if !hidden(from) && hidden(to) {
            ways.walk(from, root(&mut part, to), to, edges.series(e as u32));
        }
    }
    let add = |all: &mut Vec<f64>, more: &[f64], number: u32| {
        if edges.signs {
            agree(all, more, u64::from(number));
        } else {
            all.iter_mut().zip(more).for_each(|(sum, s)| *sum += *s);
        }
    };
    // By the variable of the least of a part's places, which is one variable
    // for the parts of one array; those that have no name are one.
    let mut ways = ways.best;
    let key = |w: &Through| {
        let of = nodes[w.part as usize].variable;
        let has_name = nodes[w.last as usize].named;
        (w.from, w.to, if has_name { of } else { NONE })
    };
    ways.sort_by_key(|w| key(&w.0));
    let mut told: Vec<(Through, Vec<f64>)> = Vec::new();
    let mut nameless: Map<(u32, u32), usize> = Map::default();
    for (way, series) in ways {
        match told.last_mut().filter(|(last, _)| key(last) == key(&way)) {
            Some((_, all)) => add(all, &series, way.part),
            None => {
                if !nodes[way.last as usize].named {
                    nameless.insert((way.from, way.to), told.len());
                }
                told.push((way, series));
            }
        }
    }
    let mut kept = Edges::new(edges.rows, edges.signs);
    let ends = edges.ends().enumerate();
    for (e, (from, to)) in ends.filter(|&(_, (from, to))| !hidden(from) && !hidden(to)) {
        let mut series = edges.series(e as u32).to_vec();
        if let Some(n) = nameless.remove(&(from, to)) {
            let (way, more) = &mut told[n];
            add(&mut series, more, way.part);
            more.clear();
        }
        kept.push(from, to, edges.of[e], series.into_iter());
    }
    for (way, series) in told.iter().filter(|(_, series)| !series.is_empty()) {
        if way.from != way.to || holds[way.part as usize] {
            let through = Of::Through(way.last);
            kept.push(way.from, way.to, through, series.iter().copied());
        }
    }
    budget.spend(edges.numbers());
    (kept, budget.more())
}
