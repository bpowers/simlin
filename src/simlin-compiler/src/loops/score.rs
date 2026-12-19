// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Makes a run again and scores its links on the way.
//!
//! The score of `x -> z` over a step is how much of the change of `z` the
//! change of `x` makes alone (docs/reference/ltm--loops-that-matter.md, section
//! 3.1): `z`'s own equation is worked out over the values of the step before
//! with `x` as it is now, and `(what that gives - z before) / |z now - z
//! before|` takes the sign of `x`'s change. With nothing moved the equation
//! gives `z before` to the last bit, so a score of exactly zero is no effect,
//! which is what tells a loop that acts from one that does not.

use super::Ready;
use super::edges::Node;
use super::links::{How, Link, Move};
use crate::dims::NONE;
use crate::finding::Finding;
use crate::machine::{self, Kept, Shared};
use crate::run::{History, Run, Seen};

/// Every link's score at some of the rows that a run saves.
#[derive(Default)]
pub struct Scores {
    /// A link's side by side, one link after another.
    of: Vec<f64>,
    pub rows: usize,
    pub times: Vec<f64>,
}

impl Scores {
    pub fn series(&self, link: usize) -> &[f64] {
        &self.of[link * self.rows..][..self.rows]
    }
}

/// How many numbers the scores of a run may be: 80 MB. With more links than
/// that has room for, it is one row in so many.
const MOST: usize = 10_000_000;
/// How many numbers scoring a run may read, about a second's worth. The run
/// itself is the model's own time.
const HARD: u64 = 500_000_000;

/// Makes the run of a history again, as far as that goes, and scores every link
/// at the rows it saves.
pub fn scores(ready: &Ready, history: &History) -> Result<(Run, Scores), Box<Finding>> {
    let mut run = ready.run(history)?;
    let grid = *run.grid();
    let links = &ready.links;
    let rows = (0..grid.rows).take_while(|&r| grid.saved(r) < history.step as f64);
    let rows = rows.count();
    let numbers = (links.links.len() * rows).div_ceil(MOST);
    let work = (links.work * rows as u64).div_ceil(HARD) as usize;
    // The first row has no score, so there is a second.
    let every = numbers.max(work).clamp(1, rows.saturating_sub(1).max(1));
    let rows = rows.div_ceil(every);
    let mut scorer = Scorer {
        again: Machine::new(ready),
        due: (0..rows).map(|r| grid.saved(r * every) as u64).collect(),
        before: Vec::new(),
        stale: true,
        scores: Scores {
            of: vec![0.0; links.links.len() * rows],
            rows,
            times: Vec::with_capacity(rows),
        },
    };
    for changes in history.later.chunk_by(|a, b| a.0 == b.0) {
        run.watch(changes[0].0 as f64, &mut |seen| scorer.see(seen))?;
        for &(_, place, value) in changes {
            run.set(ready.number(history, place), value);
        }
        scorer.stale = true;
    }
    run.watch(history.step as f64, &mut |seen| scorer.see(seen))?;
    Ok((run, scorer.scores))
}

struct Scorer<'a> {
    again: Machine<'a>,
    /// The step of each row that is scored.
    due: Vec<u64>,
    /// The memory at the step before one that is scored.
    before: Vec<f64>,
    /// Whether more of it than a row holds has changed since.
    stale: bool,
    scores: Scores,
}

impl Scorer<'_> {
    fn see(&mut self, seen: &Seen) {
        let row = self.scores.times.len();
        if self.due.get(row) == Some(&seen.step) {
            self.scores.times.push(seen.memory[0]);
            if seen.step > 0 {
                let Scores { of, rows, .. } = &mut self.scores;
                let (again, before) = (&mut self.again, &mut self.before);
                again.score(seen, before, &mut |link, v| of[link * *rows + row] = v);
            }
        }
        if self.due.get(self.scores.times.len()) == Some(&(seen.step + 1)) {
            if self.stale {
                self.before.clear();
                self.before.extend_from_slice(seen.memory);
                self.stale = false;
            } else {
                let row = self.again.ready.compiled.program().row as usize;
                self.before[..row].copy_from_slice(&seen.memory[..row]);
            }
        }
    }
}

/// What works equations out again.
pub struct Machine<'a> {
    ready: &'a Ready,
    kept: Kept,
    /// What each place that is moved was before.
    saved: Vec<f64>,
    /// The terms of an equation with nothing moved, and which equation's they
    /// are.
    terms: Vec<f64>,
    terms_of: Option<u32>,
}

impl<'a> Machine<'a> {
    pub fn new(ready: &'a Ready) -> Machine<'a> {
        let hints = vec![0; ready.compiled.program().hints as usize];
        Machine {
            ready,
            kept: Kept {
                hints,
                delays: Vec::new(),
            },
            saved: Vec::new(),
            terms: Vec::new(),
            terms_of: None,
        }
    }

    /// Works an equation out over some memory, to the spare places, which it
    /// gives.
    pub fn run<'m>(&mut self, e: u32, memory: &'m mut [f64]) -> &'m [f64] {
        let p = self.ready.compiled.program();
        let shared = Shared {
            places: &p.places,
            tables: &p.tables,
        };
        let (code, n) = &self.ready.again.equations[e as usize];
        machine::run(code, memory, &shared, &mut self.kept);
        &memory[self.ready.again.to as usize..][..*n as usize]
    }

    /// The same with the sources of some links as `moved` has them, which are
    /// then put back. Gives nothing where none was another number.
    pub fn run_moved<'m>(
        &mut self,
        e: u32,
        links: &[Link],
        moved: impl Fn(u32) -> f64,
        memory: &'m mut [f64],
    ) -> Option<&'m [f64]> {
        self.saved.clear();
        let mut changed = false;
        for place in sources(links) {
            let (old, new) = (memory[place as usize], moved(place));
            changed |= old != new;
            self.saved.push(old);
            memory[place as usize] = new;
        }
        let given = changed.then(|| {
            self.run(e, memory);
        });
        for (place, old) in sources(links).zip(&self.saved) {
            memory[place as usize] = *old;
        }
        let n = self.ready.again.equations[e as usize].1 as usize;
        given.map(|()| &memory[self.ready.again.to as usize..][..n])
    }

    /// Every link's score over a step, given the memory at the step before,
    /// which is left as it was but for what is spare.
    fn score(&mut self, seen: &Seen, before: &mut [f64], put: &mut impl FnMut(usize, f64)) {
        self.terms_of = None;
        for m in &self.ready.links.moves {
            self.score_together(m, seen, before, put);
        }
    }

    fn score_together(
        &mut self,
        m: &Move,
        seen: &Seen,
        before: &mut [f64],
        put: &mut impl FnMut(usize, f64),
    ) {
        let (now, links) = (seen.memory, &self.ready.links);
        let these = &links.links[m.links.0 as usize..m.links.1 as usize];
        let numbered = (m.links.0 as usize..).zip(these);
        match m.how {
            How::Sum => {
                for (i, l) in numbered {
                    let change = |p: u32| now[p as usize] - before[p as usize];
                    let (dx, dz) = (change(l.from), change(l.to));
                    if dx != 0.0 && dz != 0.0 {
                        put(i, l.weight * dx.abs() / dz.abs());
                    }
                }
            }
            How::Stock => {
                for (i, l) in numbered {
                    let acts = now[l.from as usize] != before[l.from as usize];
                    put(i, f64::from(u8::from(acts)));
                }
            }
            How::Lag(time) => {
                for (i, l) in numbered {
                    // Until the first value taken comes out, the target holds
                    // what it began with, and changes from that.
                    let steps = |t| (now[(l.to + t) as usize] / now[1]).round().max(1.0);
                    let after = time.map_or(1.0, steps);
                    let changed = now[l.to as usize] != before[l.to as usize];
                    put(i, f64::from(u8::from(seen.step as f64 > after && changed)));
                }
            }
            How::Run(e) | How::Terms(e) => {
                let still = |l: &Link| now[l.to as usize] == before[l.to as usize];
                if these.iter().all(still) {
                    return;
                }
                let terms = matches!(m.how, How::Terms(_));
                if terms && self.terms_of != Some(e) {
                    self.terms = self.run(e, before).to_vec();
                    self.terms_of = Some(e);
                }
                // What it gives is beside every place that has a value.
                let spare = self.ready.again.to as usize;
                if self
                    .run_moved(e, these, |p| now[p as usize], before)
                    .is_none()
                {
                    return;
                }
                let (before, given) = before.split_at(spare);
                for (i, l) in numbered {
                    let old = before[l.to as usize];
                    let dx = now[l.from as usize] - before[l.from as usize];
                    let dz = now[l.to as usize] - old;
                    let points = &links.points[l.points.0 as usize..l.points.1 as usize];
                    let change = if terms {
                        let change = |&p: &u32| given[p as usize] - self.terms[p as usize];
                        l.weight * points.iter().map(change).sum::<f64>()
                    } else {
                        given[points[0] as usize] - old
                    };
                    if dx != 0.0 && dz != 0.0 {
                        put(i, change / dz.abs() * dx.signum());
                    }
                }
            }
        }
    }
}

/// The places that links in the order of their sources start from, each once.
fn sources(links: &[Link]) -> impl Iterator<Item = u32> + '_ {
    let mut last = NONE;
    let froms = links.iter().map(|l| l.from);
    froms.filter(move |&f| std::mem::replace(&mut last, f) != f)
}

/// The rows of [`tried`]: enough that what has no sign has both by chance too,
/// for as many loops as are told.
const TRIES: usize = 33;

/// How far a source is moved to see what sign its link has, as parts of what it
/// is: a little, and where that shows nothing far.
const MOVED: [[f64; 4]; 2] = [[1e-3, -1e-3, 0.1, -0.1], [1.0, -0.5, 99.0, -0.99]];

/// Each link's sign where a run starts, as scores by which the loops of the
/// structure can be searched for.
///
/// It is found by moving the source, a little and then far, up and down. A link
/// that shows nothing there -- the least of two that is not the less, a rate of
/// what there is none of yet -- is tried again with each variable that is zero as
/// one, which is how a person reads such an equation.
///
/// Every link has a score of one half at each row, so that a longer loop scores
/// less and nothing else tells two apart. A function is one link, however many it
/// has inside, and what shows nothing is the last of its ways. A sign that depends
/// on how far, or that nothing shows, is both: plus at some rows and minus at
/// others, no two such links alike, so that no product of them seems to have one.
pub fn tried(ready: &Ready, nodes: &[Node], history: &History) -> Result<Scores, Box<Finding>> {
    let mut run = ready.run(history)?;
    run.start()?;
    let program = ready.compiled.program();
    let start = run.memory().to_vec();
    let mut some = start.clone();
    for slot in &program.slots {
        let of = &mut some[slot.at as usize..][..slot.len as usize];
        of.iter_mut().filter(|v| **v == 0.0).for_each(|v| *v = 1.0);
    }
    // What a source is moved from is as it was, whatever working an equation out
    // leaves in the memory.
    let mut states = [start, some].map(|memory| (memory.clone(), memory));
    let mut again = Machine::new(ready);
    let mut of = Vec::with_capacity(ready.links.links.len() * TRIES);
    let mut push = |l: &Link, seen: (bool, bool)| {
        let [from, to] = [l.from, l.to].map(|p| nodes[p as usize].hidden);
        let size = if to { 1.0 } else { 0.5 };
        let is_nothing = (from || to) && seen == (false, false);
        push(&mut of, seen, if is_nothing { size * 1e-3 } else { size });
    };
    for m in &ready.links.moves {
        let these = &ready.links.links[m.links.0 as usize..m.links.1 as usize];
        let (How::Run(e) | How::Terms(e)) = m.how else {
            these
                .iter()
                .for_each(|l| push(l, (l.weight > 0.0, l.weight < 0.0)));
            continue;
        };
        let points = |l: &Link| &ready.links.points[l.points.0 as usize..l.points.1 as usize];
        // Whether each was seen to move with its source, and against it.
        let mut seen = vec![(false, false); these.len()];
        for (from, memory) in &mut states {
            for parts in MOVED {
                let unseen: Vec<bool> = seen.iter().map(|s| *s == (false, false)).collect();
                if !unseen.contains(&true) {
                    break;
                }
                let still = again.run(e, memory).to_vec();
                for part in parts {
                    let moved = |p: u32| {
                        let x = from[p as usize];
                        x + part * if x == 0.0 { 1.0 } else { x.abs() }
                    };
                    let Some(given) = again.run_moved(e, these, moved, memory) else {
                        continue;
                    };
                    let tried = these.iter().zip(&mut seen).zip(&unseen);
                    for ((l, (with, against)), _) in tried.filter(|(_, unseen)| **unseen) {
                        let at =
                            |of: &[f64]| points(l).iter().map(|&p| of[p as usize]).sum::<f64>();
                        let (given, still) = (at(given), at(&still));
                        let change = given - still;
                        if change.abs() > 1e-12 * still.abs() {
                            *if (change > 0.0) == (part > 0.0) {
                                with
                            } else {
                                against
                            } = true;
                        }
                    }
                }
            }
        }
        these.iter().zip(seen).for_each(|(l, seen)| push(l, seen));
    }
    Ok(Scores {
        of,
        rows: TRIES,
        times: Vec::new(),
    })
}

/// Adds the scores of a link that was seen to have one sign or the other, of that
/// size.
fn push(of: &mut Vec<f64>, (with, against): (bool, bool), size: f64) {
    let mut bits = (of.len() as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    bits ^= bits >> 29;
    of.push(0.0);
    of.extend((1..TRIES).map(|t| {
        let up = if with == against {
            bits >> (t % 64) & 1 == 1
        } else {
            with
        };
        if up { size } else { -size }
    }));
}
