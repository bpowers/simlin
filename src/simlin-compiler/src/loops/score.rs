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
//! gives `z before` to the last bit, and a change that is only rounding is none
//! ([`ROUNDING`]), so a score of exactly zero is no effect, which is what tells a
//! loop that acts from one that does not.

use super::Ready;
use super::links::{How, Link, Move};
use crate::belt::Belts;
use crate::finding::Finding;
use crate::machine::{self, Kept, Shared};
use crate::run::{History, Run, Seen};
use simlin_base::dimensions::NONE;

/// Every link's score at some of the rows that a run saves.
#[derive(Default)]
pub struct Scores {
    /// A link's side by side, one link after another.
    pub of: Vec<f64>,
    pub rows: usize,
    pub saved: Saved,
    /// Whether they say no more than each link's sign ([`super::settled`]).
    pub signs: bool,
}

/// The rows that a run saved, and which of them have scores: the first and every
/// so many after it.
#[derive(Clone, Default, Debug)]
pub struct Saved {
    pub times: Vec<f64>,
    pub every: usize,
}

impl Saved {
    /// A series over every row that was saved, given its values at those that have
    /// scores. A row without has the value of the last one before it that has.
    pub fn whole(&self, scored: &[f64]) -> Vec<f64> {
        let rows = 0..self.times.len();
        rows.map(|row| scored[row / self.every]).collect()
    }
}

impl Scores {
    pub fn series(&self, link: usize) -> &[f64] {
        &self.of[link * self.rows..][..self.rows]
    }
}

/// How many numbers scoring a run may read, about a second's worth. The run
/// itself is the model's own time.
const HARD: u64 = 500_000_000;

/// What part of all that is on a conveyor its net flow has to change by, in a step,
/// to be a change. What it lets in when it is full is worked out from what is on it,
/// so the two differ by the rounding of that.
pub const MOVES: f64 = 1e-12;

/// What part of a value it has to change by, in a step, to be a change: some tens of
/// the last bits that it has. A total that stays the same comes out a last bit up and
/// a last bit down as its parts move, and by the definition each of those is a whole
/// effect of whatever moved, so what leads would be another thing at each step, and
/// on each machine.
const ROUNDING: f64 = 1e-14;

/// Makes the run of a history again, as far as that goes, and scores every link
/// at the rows it saves, or at one row in so many where the scores would be more
/// than `most` numbers or take too long.
pub fn scores(
    ready: &Ready,
    history: &History,
    most: usize,
) -> Result<(Run, Scores), Box<Finding>> {
    let mut run = ready.run(history)?;
    let grid = *run.grid();
    let links = &ready.links;
    let rows = (0..grid.rows).take_while(|&r| grid.saved(r) < history.step as f64);
    let rows = rows.count();
    let numbers = (links.links.len() * rows).div_ceil(most);
    let work = (links.work * rows as u64).div_ceil(HARD) as usize;
    // The first row has no score, so there is a second.
    let every = numbers.max(work).clamp(1, rows.saturating_sub(1).max(1));
    let saved = rows;
    let rows = rows.div_ceil(every);
    let mut scorer = Scorer {
        again: Machine::new(ready),
        due: (0..rows).map(|r| grid.saved(r * every) as u64).collect(),
        done: 0,
        before: Vec::new(),
        stale: true,
        scores: Scores {
            of: vec![0.0; links.links.len() * rows],
            rows,
            ..Scores::default()
        },
    };
    for changes in history.later.chunk_by(|a, b| a.0 == b.0) {
        run.watch(changes[0].0 as f64, &mut |seen| scorer.see(seen))?;
        for &(_, place, value) in changes {
            run.set(ready.number(history, place), value);
        }
        scorer.stale = true;
    }
    let end = run.watch(history.step as f64, &mut |seen| scorer.see(seen));
    // One that stopped does so again, once it has shown the step that it stopped at.
    if !history.stopped {
        end?;
    }
    let mut scores = scorer.scores;
    scores.saved = Saved {
        times: run.series(0).take(saved).collect(),
        every,
    };
    Ok((run, scores))
}

/// How much a value changed over a step: nothing where that is no more than
/// [`ROUNDING`].
fn change(before: f64, now: f64) -> f64 {
    let change = now - before;
    let is_rounding = change.abs() <= ROUNDING * before.abs().min(now.abs());
    if now == before || is_rounding {
        0.0
    } else {
        change
    }
}

struct Scorer<'a> {
    again: Machine<'a>,
    /// The step of each row that is scored, and how many of them are done.
    due: Vec<u64>,
    done: usize,
    /// The memory at the step before one that is scored.
    before: Vec<f64>,
    /// Whether more of it than a row holds has changed since.
    stale: bool,
    scores: Scores,
}

impl Scorer<'_> {
    fn see(&mut self, seen: &Seen) {
        let row = self.done;
        if self.due.get(row) == Some(&seen.step) {
            self.done += 1;
            if seen.step > 0 {
                let Scores { of, rows, .. } = &mut self.scores;
                let (again, before) = (&mut self.again, &mut self.before);
                again.score(seen, before, &mut |link, v| of[link * *rows + row] = v);
            }
        }
        if self.due.get(self.done) == Some(&(seen.step + 1)) {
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
                belts: Belts::default(),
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
            shapes: &p.shapes,
        };
        let (code, n) = &self.ready.again.equations[e as usize];
        machine::run(code, memory, &shared, &mut self.kept);
        &memory[self.ready.again.to as usize..][..*n as usize]
    }

    /// The same with the sources of some links as `moved` has them, which are
    /// then put back, and so are the equation's parts. Gives nothing where none
    /// was another number.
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
        let ready = self.ready;
        let parts = || {
            let flat = ready.compiled.flat();
            let all = ready.links.equations[e as usize].split_last();
            all.into_iter().flat_map(|(_, parts)| parts).flat_map(|&e| {
                let v = flat.equations[e as usize].var;
                let slot = ready.compiled.program().slots[v.0 as usize];
                slot.at..slot.at + slot.len
            })
        };
        self.saved.extend(parts().map(|p| memory[p as usize]));
        let given = changed.then(|| {
            self.run(e, memory);
        });
        for (place, old) in sources(links).chain(parts()).zip(&self.saved) {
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
                    let change = |p: u32| change(before[p as usize], now[p as usize]);
                    let (dx, dz) = (change(l.from), change(l.to));
                    if dx != 0.0 && dz != 0.0 {
                        put(i, l.weight * dx.abs() / dz.abs());
                    }
                }
            }
            How::Stock => {
                for (i, l) in numbered {
                    let acts = change(before[l.from as usize], now[l.from as usize]) != 0.0;
                    put(i, f64::from(u8::from(acts)));
                }
            }
            How::Belt => {
                for (i, l) in numbered {
                    let change = now[l.from as usize] - before[l.from as usize];
                    let acts = (change * now[1]).abs() > MOVES * now[l.to as usize].abs();
                    put(i, f64::from(u8::from(acts)));
                }
            }
            How::Unscored(_) => {}
            How::Lag(time) => {
                for (i, l) in numbered {
                    // Until the first value taken comes out, the target holds
                    // what it began with, and changes from that.
                    let steps = |t| (now[(l.to + t) as usize] / now[1]).round().max(1.0);
                    let after = time.map_or(1.0, steps);
                    let changed = change(before[l.to as usize], now[l.to as usize]) != 0.0;
                    put(i, f64::from(u8::from(seen.step as f64 > after && changed)));
                }
            }
            How::Run(e) | How::Terms(e) => {
                let still = |l: &Link| change(before[l.to as usize], now[l.to as usize]) == 0.0;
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
                    let dx = change(before[l.from as usize], now[l.from as usize]);
                    let dz = change(old, now[l.to as usize]);
                    let points = &links.points[l.points.0 as usize..l.points.1 as usize];
                    let made = if terms {
                        let change = |&p: &u32| given[p as usize] - self.terms[p as usize];
                        l.weight * points.iter().map(change).sum::<f64>()
                    } else {
                        given[points[0] as usize] - old
                    };
                    if dx != 0.0 && dz != 0.0 {
                        put(i, made / dz.abs() * dx.signum());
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
