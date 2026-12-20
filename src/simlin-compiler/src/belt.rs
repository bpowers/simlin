// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A conveyor's belt: what is on it, what leaves it in a step, and what it holds
//! a step later. All else about a conveyor is equations (`lower::conveyor`).
//!
//! A belt is a row of slats, one for each step until its material leaves; slat 0
//! is the next to go. What an equation asks of a belt never changes it.
//! [`Part::Move`] makes the belt of the next step beside this one, and
//! [`Part::Turn`] puts it in place when every belt has been moved, so belts that
//! feed each other need no order among them.
//!
//! What a belt does is isee's "traditional conveyor", by its help pages, which are
//! cited by their titles here and in `lower::conveyor`:
//!
//! - "Traditional Conveyor Computation"
//!   <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/TraditionalConveyors.htm>
//! - "Spreading Conveyor Inputs"
//!   <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/SpreadingConveyorInputs.htm>
//! - "Equation Tab"
//!   <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/01-ObjectsAndProperties/01-BuildingBlocks/07-SharedProperties/Equation_tab.htm>
//! - "Initializing Discrete Stocks"
//!   <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/InitializingDiscreteStocks.htm>
//! - "Flow prioritization"
//!   <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/05-Computational_Details/Flow_prioritization.htm>
//!
//! No run of Stella has been compared with it but the one of `depreciate`
//! (`test/conveyors/README.md`).

use crate::arithmetic::STEP_TOLERANCE;
use crate::finding::Limits;
use crate::ir::Reducer;
use crate::machine::{Memory, Shared, reduced};
use crate::program::{Instruction, NOWHERE};

/// What is asked of a belt, or done to it. One has no number of its own, which
/// would make every instruction and every operation longer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// Loads it as the run starts, from how long material rides, the leaks'
    /// fractions and its total, which it gives.
    Load,
    /// The same with a list of what leaves in each unit of time. How many of those
    /// there are comes first, and they come last.
    List,
    /// How much leaves by an outflow, from its number, 0 being the one that is no
    /// leak, and the leaks' fractions.
    Out,
    /// How much of what a leak takes comes off the last slat, from the leak's number
    /// and the leaks' fractions.
    Last,
    /// Makes the next belt and gives its total. From how long what enters now
    /// rides, whether to heed that, whether it stands still, the leaks'
    /// fractions, and for each inflow what it brings, after which come the table
    /// or the belt, with its leaks' fractions, that say where it is put.
    Move,
    /// Puts every belt's next in its place.
    Turn,
    /// What a slat holds, counted from 1 at the exit.
    Slat,
    /// What all of its slats hold, as one.
    Each(Reducer),
    /// How many slats it has.
    Size,
}

/// What does not change about a conveyor as the model runs.
#[derive(Clone, Default, Debug)]
pub struct Shape {
    pub leaks: Vec<Leak>,
    /// For each inflow.
    pub places: Vec<Place>,
    /// Whether leaks take a share of what is there in each unit of time, and
    /// not of what came in over the whole ride.
    pub is_exponential: bool,
    pub is_discrete: bool,
    /// Whether a leak's fraction is of what came in, whatever leaks before it
    /// have taken.
    pub ignores_earlier: bool,
}

#[derive(Clone, Debug)]
pub struct Leak {
    /// The part of the belt it leaks from, as fractions of the length from where
    /// material enters.
    pub from: f64,
    pub to: f64,
    /// Whether only whole units leak, once they add up.
    pub is_whole: bool,
}

/// Where on the belt an inflow's material is put ("Spreading Conveyor Inputs").
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Entry,
    Even,
    /// As what is there already is spread.
    Content,
    /// By a table over how long material has to go, as a fraction of the belt.
    Table,
    /// Where this leak of another belt took it from.
    Source(u32),
    /// The same, beside what it came off, which is as many steps from the exit of a
    /// belt as long. What comes off the last slat leaves at once, and is not put
    /// anywhere.
    Beside(u32),
}

/// Why a run cannot go on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stopped {
    /// Which belt it is, among all.
    pub belt: u32,
    /// The number that will not do: how long what enters now was to ride, but for
    /// the last two.
    pub value: f64,
    pub why: Why,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// The time is not above 0, or is not a number.
    NoTime,
    /// The time is more steps than a belt may have slats.
    TooLong,
    /// The time is not too long by itself, but there is no room for it beside
    /// the other belts.
    NoRoom,
    /// There is room for it, but to move all belts along in every step of the run
    /// would take too long.
    TooSlow,
    /// It is to start with less than nothing.
    Negative,
    /// What an inflow brings is less than nothing.
    Backwards,
}

/// What is on a belt: lots of material, each what came to one slat by a ride of one
/// length. Two that came to one slat by different ones stay two, for each leaks as
/// it would by itself.
#[derive(Clone, Default, Debug)]
struct Slats {
    /// How many slats there are, whether or not there is anything on them.
    len: usize,
    /// [`Shape::width`] numbers for each lot ([`AT`], [`HELD`], [`LENGTH`], and
    /// what each leak takes of it in a step for each unit of its fraction), by the
    /// slats they are on, and on one slat the longest ride first.
    lots: Vec<f64>,
    /// How many slats have left so far: a lot's place counts those too, and stays
    /// as it is while the lot moves along.
    gone: usize,
    /// How many steps what enters now rides.
    depth: usize,
    /// For each leak of whole units, what is due and not yet a whole one.
    due: Vec<f64>,
}

/// The numbers of a lot: its place, how much there is of it, and, where leaks take
/// a share of what came in, how many slats it had to ride and what each leak takes.
const AT: usize = 0;
const HELD: usize = 1;
const LENGTH: usize = 2;
const TAKES: usize = 3;

#[derive(Clone, Default, Debug)]
struct Belt {
    now: Slats,
    next: Slats,
    /// The numbers that the two are counted as.
    size: u64,
}

/// Every belt of a run, and space to work in.
#[derive(Clone, Default, Debug)]
pub struct Belts {
    all: Vec<Belt>,
    /// The first belt that had no meaning, after which the others have none.
    pub stopped: Option<Stopped>,
    /// The numbers that all the belts are made of, and the most there may be: that
    /// there is room for, and that there is time for.
    pub held: u64,
    pub room: u64,
    most: u64,
    /// The most slats that one belt may have.
    longest: f64,
    fractions: Vec<f64>,
    theirs: Vec<f64>,
    weights: Vec<f64>,
    shares: Vec<f64>,
    reach: Vec<Reach>,
    spare: Vec<f64>,
}

/// How a leak meets what enters now: how much of a unit of it is left when it
/// comes to where the leak starts, and over how many slats it then leaks.
#[derive(Clone, Copy, Debug)]
struct Reach {
    left: f64,
    across: f64,
}

/// What an instruction gives a belt: for each argument, where the first
/// element's is, and how far on each next one is.
struct Arguments<'a> {
    memory: &'a Memory,
    places: &'a [u32],
    first: usize,
    element: usize,
}

impl Arguments<'_> {
    fn pair(&self, q: usize) -> (u32, u32) {
        let at = self.first + 2 * q;
        (self.places[at], self.places[at + 1])
    }

    fn number(&self, q: usize) -> f64 {
        let (at, step) = self.pair(q);
        self.memory[at as usize + self.element * step as usize].get()
    }

    /// Whether it holds: any number but 0.
    fn holds(&self, q: usize) -> bool {
        let v = self.number(q);
        v != 0.0 && !v.is_nan()
    }

    /// What a list has for this element.
    fn listed(&self, list: u32) -> usize {
        self.places[list as usize + self.element] as usize
    }
}

impl Belts {
    /// The belts of a run of so many steps.
    pub fn new(count: u32, limits: &Limits, steps: f64) -> Belts {
        Belts {
            all: vec![Belt::default(); count as usize],
            longest: limits.slats,
            room: limits.numbers,
            most: (limits.moved / steps) as u64,
            ..Belts::default()
        }
    }

    /// The slats that material rides for a time: half a step or more is a step,
    /// and there is always one.
    fn slats(&self, time: f64, dt: f64) -> Result<usize, Why> {
        if time.is_nan() || time <= 0.0 {
            return Err(Why::NoTime);
        }
        let slats = (time / dt + 0.5).floor().max(1.0);
        if slats <= self.longest {
            Ok(slats as usize)
        } else {
            Err(Why::TooLong)
        }
    }

    /// Makes sure that there is room and time for a belt to have so many slats or
    /// lots, whichever are more, and notes that it has.
    fn resize(&mut self, s: &Shape, belt: usize, slats: usize) -> Result<(), Why> {
        let size = (2 * slats * s.width()) as u64;
        let held = self.held - self.all[belt].size + size;
        if held > self.room {
            return Err(Why::NoRoom);
        }
        if held > self.most {
            return Err(Why::TooSlow);
        }
        (self.held, self.all[belt].size) = (held, size);
        Ok(())
    }

    fn stop(&mut self, belt: usize, value: f64, why: Why) {
        let belt = belt as u32;
        self.stopped.get_or_insert(Stopped { belt, value, why });
    }
}

impl Leak {
    /// Whether it leaks from a slat of a belt of so many: from those whose middles
    /// are in its zone. One that is too narrow for any has the slat that its own
    /// middle is on, for "the total amount leaked doesn't change with the length of
    /// the leakage zone" ("Equation Tab"); which slat Stella has is unverified.
    #[inline(always)]
    fn covers(&self, slat: f64, slats: f64) -> bool {
        // In one division, which is as near as the number that is written for it.
        let from_entry = || (slats - slat - 0.5) / slats;
        self.is_everywhere()
            || (self.from..=self.to).contains(&from_entry())
            || slat == self.middle(slats)
    }

    /// The slat that the middle of its zone is on, or where that is between two the
    /// one nearer the entry.
    fn middle(&self, slats: f64) -> f64 {
        let to_go = 1.0 - (self.from + self.to) / 2.0;
        (to_go * slats + ROUNDING).floor().min(slats - 1.0)
    }

    pub fn is_everywhere(&self) -> bool {
        self.from <= 0.0 && self.to >= 1.0
    }
}

impl Shape {
    fn width(&self) -> usize {
        if self.takes_shares() {
            TAKES + self.leaks.len()
        } else {
            LENGTH
        }
    }

    /// Whether leaks take a share of what came in, for which each lot has its own
    /// numbers.
    fn takes_shares(&self) -> bool {
        !self.is_exponential && !self.leaks.is_empty()
    }

    /// The leaks' fractions as they can be: "the leakage fraction must be in the 0-1
    /// range. Numbers outside this range will be forced to the nearest endpoint"
    /// (isee's help, "Equation Tab"), one that is for a unit of time as well. One
    /// that is not a number is none.
    fn fractions(&self, out: &mut Vec<f64>, given: &Arguments, first: usize) {
        out.clear();
        let fractions = (0..self.leaks.len()).map(|k| given.number(first + k));
        out.extend(fractions.map(|f| if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) }));
    }

    /// How each leak meets what enters a belt of so many slats, and whether they
    /// would together take more than all of it.
    ///
    /// A fraction is of what is left "at the start of the leak zone it is
    /// applied to", or of what came in if the conveyor is told to ignore losses
    /// from earlier zones ("Traditional Conveyor Computation"). It is worked out
    /// from the fractions as they are now; what isee does where they change
    /// while material is on its way is unverified.
    fn reach(&self, slats: usize, fractions: &[f64], out: &mut Vec<Reach>) -> bool {
        let length = slats as f64;
        let across = |l: &Leak| {
            if l.is_everywhere() {
                return length;
            }
            (0..slats).filter(|&i| l.covers(i as f64, length)).count() as f64
        };
        out.clear();
        out.extend(self.leaks.iter().map(|l| Reach {
            left: 1.0,
            across: across(l),
        }));
        if self.leaks.iter().all(|l| l.from <= 0.0) {
            return fractions.iter().sum::<f64>() > 1.0 + ROUNDING;
        }
        let (mut left, mut is_short) = (1.0, false);
        for i in (0..slats).rev() {
            let mut gone = 0.0;
            for (k, l) in self.leaks.iter().enumerate() {
                if !l.covers(i as f64, length) {
                    continue;
                }
                let is_first = i + 1 == slats || !l.covers((i + 1) as f64, length);
                if is_first && !self.ignores_earlier {
                    out[k].left = left;
                }
                gone += fractions[k] * out[k].left / out[k].across;
            }
            is_short |= left - gone < -ROUNDING;
            left = f64::max(left - gone, 0.0);
        }
        is_short
    }

    /// Whether leaks with these fractions, on their parts of the belt, are to
    /// take more than there is, so that the later ones get less.
    pub fn takes_more_than_all(&self, fractions: &[f64]) -> bool {
        // As many slats as tell a zone's end to a thousandth.
        !self.is_exponential && self.reach(1000, fractions, &mut Vec::new())
    }
}

/// What parts that add up to a whole may be off by: ten tenths are one, though their
/// sum is less by the last bit.
pub const ROUNDING: f64 = 1e-9;

/// What is taken of what is left, by one that is to take so much: all of it, where
/// that is all but for rounding, so that what is emptied is empty and nothing
/// follows what is there no more.
#[inline(always)]
fn taken(wanted: f64, left: f64) -> f64 {
    if wanted * (1.0 + ROUNDING) >= left {
        left
    } else {
        wanted
    }
}

/// How much there is of some lots: of none 0, which a sum has for -0.
fn all_on<'a>(lots: impl Iterator<Item = &'a [f64]>) -> f64 {
    lots.fold(0.0, |all, lot| all + lot[HELD])
}

impl Slats {
    fn lots<'a>(&'a self, s: &Shape) -> std::slice::ChunksExact<'a, f64> {
        self.lots.chunks_exact(s.width())
    }

    fn total(&self, s: &Shape) -> f64 {
        all_on(self.lots(s))
    }

    fn slat_of(&self, lot: &[f64]) -> usize {
        lot[AT] as usize - self.gone
    }

    /// How many lots are on the first slats, up to one.
    fn before(&self, s: &Shape, slat: usize) -> usize {
        let w = s.width();
        let end = (self.gone + slat) as f64;
        let (mut from, mut to) = (0, self.lots.len() / w);
        while from < to {
            let middle = (from + to) / 2;
            if self.lots[middle * w + AT] < end {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        from
    }

    /// What each slat holds.
    fn held(&self, s: &Shape, out: &mut Vec<f64>) {
        out.clear();
        out.resize(self.len, 0.0);
        for lot in self.lots(s) {
            out[self.slat_of(lot)] += lot[HELD];
        }
    }

    /// Whether a leak takes from a lot. By a share of what came in, that goes by how
    /// long the lot had to ride: "the meaning of the leak zone is determined based
    /// on the transit time when the material entered" ("Traditional Conveyor
    /// Computation").
    #[inline(always)]
    fn leaks_at(&self, s: &Shape, l: &Leak, lot: &[f64]) -> bool {
        let slats = if s.is_exponential {
            self.len as f64
        } else {
            lot[LENGTH]
        };
        l.covers(lot[AT] - self.gone as f64, slats)
    }

    /// What a lot keeps, after showing `take` what each leak takes from it.
    #[inline(always)]
    fn leak(
        &self,
        s: &Shape,
        dt: f64,
        fractions: &[f64],
        lot: &[f64],
        mut take: impl FnMut(usize, f64),
    ) -> f64 {
        let held = lot[HELD];
        let mut left = held;
        if s.is_exponential {
            let share = |k: usize| {
                if self.leaks_at(s, &s.leaks[k], lot) {
                    held * fractions[k] * dt
                } else {
                    0.0
                }
            };
            let wanted: f64 = (0..fractions.len()).map(share).sum();
            // Where they want more than there is they share it.
            let all = taken(wanted, held);
            let scale = if all == held && held > 0.0 {
                held / wanted
            } else {
                1.0
            };
            (0..fractions.len()).for_each(|k| take(k, share(k) * scale));
            return held - all;
        }
        for k in 0..fractions.len() {
            if self.leaks_at(s, &s.leaks[k], lot) {
                let gone = taken(fractions[k] * lot[TAKES + k], left);
                left -= gone;
                take(k, gone);
            }
        }
        left
    }

    /// Goes over the first `n` lots: shows `take` the lot, the leak and what it
    /// takes, then `keep` the lot and what stays. Returns what is then due of
    /// leaks that take whole units.
    fn leaks(
        &self,
        s: &Shape,
        dt: f64,
        fractions: &[f64],
        n: usize,
        mut take: impl FnMut(usize, usize, f64),
        mut keep: impl FnMut(usize, f64),
    ) -> Vec<f64> {
        let lots = self.lots(s).enumerate();
        if !s.leaks.iter().any(|l| l.is_whole) {
            for (i, lot) in lots.take(n) {
                let left = self.leak(s, dt, fractions, lot, |k, v| take(i, k, v));
                keep(i, left);
            }
            return Vec::new();
        }
        // "The fractional amount of the leakage is computed and accumulated until
        // it exceeds 1, then one unit of material is leaked" ("Traditional
        // Conveyor Computation"). The units come off nearest the exit first,
        // which is unverified.
        let mut due = self.due.clone();
        for (_, lot) in lots.clone() {
            self.leak(s, dt, fractions, lot, |k, v| due[k] += v);
        }
        let mut units: Vec<f64> = due.iter().map(|d| (d + ROUNDING).floor()).collect();
        due.iter_mut().zip(&units).for_each(|(d, u)| *d -= u);
        let mut parts = vec![0.0; fractions.len()];
        for (i, lot) in lots.take(n) {
            parts.fill(0.0);
            self.leak(s, dt, fractions, lot, |k, v| parts[k] = v);
            let mut left = lot[HELD];
            for (k, l) in s.leaks.iter().enumerate() {
                let wanted = match l.is_whole {
                    true if !self.leaks_at(s, l, lot) => 0.0,
                    true => units[k],
                    false => parts[k],
                };
                let gone = taken(wanted, left);
                left -= gone;
                if l.is_whole {
                    units[k] = f64::max(units[k] - gone, 0.0);
                }
                take(i, k, gone);
            }
            keep(i, left);
        }
        due.iter().zip(&units).map(|(d, u)| d + u).collect()
    }

    /// Goes on from another belt: what does not leave or leak is one slat nearer
    /// the exit.
    fn follow(&mut self, now: &Slats, s: &Shape, dt: f64, fractions: &[f64]) {
        let (w, first) = (s.width(), now.before(s, 1));
        self.gone = now.gone + 1;
        self.lots.clear();
        self.lots.extend_from_slice(&now.lots[first * w..]);
        if s.leaks.is_empty() {
            return;
        }
        let (lots, mut is_any_empty) = (&mut self.lots, false);
        let keep = |i: usize, left| {
            if i >= first {
                lots[(i - first) * w + HELD] = left;
                is_any_empty |= left == 0.0;
            }
        };
        let all = now.lots.len() / w;
        self.due = now.leaks(s, dt, fractions, all, |_, _, _| {}, keep);
        if is_any_empty {
            self.drop_empty(s);
        }
    }

    /// Puts material on slats, given nearest the exit first, of what is a belt of
    /// `depth` slats for what enters now. What comes to a slat where there is a lot
    /// from a ride as long is one with that.
    fn put(
        &mut self,
        s: &Shape,
        depth: usize,
        fractions: &[f64],
        reach: &mut Vec<Reach>,
        spare: &mut Vec<f64>,
        lands: impl Iterator<Item = (usize, f64)>,
    ) {
        let (w, has_length) = (s.width(), s.takes_shares());
        let mut lands = lands.filter(|&(_, amount)| amount != 0.0).peekable();
        let Some(&(first, _)) = lands.peek() else {
            return;
        };
        spare.clear();
        spare.extend(self.lots.drain(self.before(s, first) * w..));
        let mut rest = spare.chunks_exact(w).peekable();
        if has_length {
            s.reach(depth, fractions, reach);
        }
        for (slat, amount) in lands {
            // What is put further back than new material enters rides as long as
            // that takes.
            let is_further = has_length && slat >= depth;
            if is_further {
                s.reach(slat + 1, fractions, reach);
            }
            let (at, length) = ((self.gone + slat) as f64, depth.max(slat + 1) as f64);
            let is_there = |lot: &&[f64]| lot[AT] == at && (!has_length || lot[LENGTH] == length);
            let is_before =
                |lot: &&[f64]| lot[AT] < at || has_length && lot[AT] == at && lot[LENGTH] > length;
            while let Some(lot) = rest.next_if(is_before) {
                self.lots.extend_from_slice(lot);
            }
            let i = self.lots.len();
            if let Some(lot) = rest.next_if(is_there) {
                self.lots.extend_from_slice(lot);
            } else {
                self.lots.resize(i + w, 0.0);
                self.lots[i + AT] = at;
            }
            let lot = &mut self.lots[i..];
            lot[HELD] += amount;
            if has_length {
                lot[LENGTH] = length;
                for (take, r) in lot[TAKES..].iter_mut().zip(&*reach) {
                    *take += amount * r.left / r.across;
                }
            }
        }
        rest.for_each(|lot| self.lots.extend_from_slice(lot));
    }

    /// Loads a belt of `n` slats with a total, as it lies where what comes in has
    /// long been the same, or with a list of what leaves in each unit of time,
    /// the last of them going on.
    fn load(
        &mut self,
        s: &Shape,
        dt: f64,
        fractions: &[f64],
        n: usize,
        (is_list, numbers): (bool, &[f64]),
        reach: &mut Vec<Reach>,
    ) {
        let w = s.width();
        *self = Slats {
            len: n,
            depth: n,
            due: vec![0.0; fractions.len()],
            ..Slats::default()
        };
        let mut spare = Vec::new();
        // The unit of time after the start that a slat leaves in.
        let unit = |i: usize| (i as f64 * dt + dt * STEP_TOLERANCE).floor() as usize;
        if !is_list {
            // "Conveyors are initialized to hold material the same way they would
            // in steady state" ("Traditional Conveyor Computation"): one unit's
            // ride, from slat to slat.
            let ones = (0..n).map(|i| (i, 1.0));
            self.put(s, n, fractions, reach, &mut spare, ones);
            for i in (1..n).rev() {
                let lot = &self.lots[i * w..(i + 1) * w];
                let left = self.leak(s, dt, fractions, lot, |_, _| {});
                self.lots[(i - 1) * w + HELD] = left;
            }
            let ride = self.total(s);
            let scale = if ride > 0.0 { numbers[0] / ride } else { 0.0 };
            // All of a lot's numbers but where it is and how long it rides.
            let is_amount = |j: usize| j != AT && j != LENGTH;
            for lot in self.lots.chunks_exact_mut(w) {
                let amounts = lot.iter_mut().enumerate().filter(|(j, _)| is_amount(*j));
                amounts.for_each(|(_, v)| *v *= scale);
            }
            // "If you have specified leakages as integer values the initialization
            // process ensures that every slat holds an integer quantity. Any
            // leftover from this distribution is put in the slat that will exit
            // first" ("Traditional Conveyor Computation"). What each leak's fraction
            // is of goes along.
            if s.leaks.iter().any(|l| l.is_whole) {
                let mut first = numbers[0];
                for i in 1..n {
                    let held = self.lots[i * w + HELD];
                    let units = (held + ROUNDING).floor();
                    let part = if held > 0.0 { units / held } else { 1.0 };
                    for j in (0..w).filter(|&j| is_amount(j)) {
                        let stays = self.lots[i * w + j] * part;
                        self.lots[j] += self.lots[i * w + j] - stays;
                        self.lots[i * w + j] = stays;
                    }
                    self.lots[i * w + HELD] = units;
                    first -= units;
                }
                self.lots[HELD] = first;
            }
            // A discrete one has each unit of time's together where that begins
            // (XMILE 1.0 section 3.7.2). isee's page has another way to make them
            // whole, and which Stella does is unverified.
            for i in 1..n {
                if s.is_discrete && unit(i) == unit(i - 1) {
                    for j in (0..w).filter(|&j| is_amount(j)) {
                        let before = std::mem::take(&mut self.lots[(i - 1) * w + j]);
                        self.lots[i * w + j] += before;
                    }
                }
            }
            return self.drop_empty(s);
        }
        // "Each entry in the list corresponds to a time unit, and its value will be
        // spread evenly over the slats within a time unit" ("Traditional Conveyor
        // Computation"), whether or not there are as many entries as slats.
        let mut slats = vec![0.0; n];
        let mut i = 0;
        while i < n {
            let end = (i..n).find(|&j| unit(j) != unit(i)).unwrap_or(n);
            let all = numbers[unit(i).min(numbers.len() - 1)];
            if s.is_discrete {
                slats[end - 1] = all;
            } else {
                slats[i..end].fill(all / (end - i) as f64);
            }
            i = end;
        }
        let slats = slats.into_iter().enumerate();
        self.put(s, n, fractions, reach, &mut spare, slats);
    }

    /// Takes away the lots that nothing is left of.
    fn drop_empty(&mut self, s: &Shape) {
        let (w, mut kept) = (s.width(), 0);
        for i in (0..self.lots.len()).step_by(w) {
            if self.lots[i + HELD] != 0.0 {
                self.lots.copy_within(i..i + w, kept);
                kept += w;
            }
        }
        self.lots.truncate(kept);
    }
}

/// `d[i]` is what `part` gives of the belt `places[a + i]`, which is of the shape
/// `c` and is given the arguments at `places[b..]`.
pub fn run(part: Part, i: &Instruction, m: &Memory, shared: &Shared, belts: &mut Belts) {
    if part == Part::Turn {
        let all = belts.all.iter_mut();
        return all.for_each(|b| std::mem::swap(&mut b.now, &mut b.next));
    }
    let s = &shared.shapes[i.c as usize];
    let dt = m[1].get();
    for element in 0..i.n as usize {
        let given = Arguments {
            memory: m,
            places: shared.places,
            first: i.b as usize,
            element,
        };
        let at = given.listed(i.a);
        let v = if at == NOWHERE as usize {
            f64::NAN
        } else {
            one(part, at, s, dt, &given, shared, belts)
        };
        m[i.d as usize + element].set(v);
    }
}

fn one(
    part: Part,
    at: usize,
    s: &Shape,
    dt: f64,
    given: &Arguments,
    shared: &Shared,
    belts: &mut Belts,
) -> f64 {
    match part {
        Part::Load | Part::List => {
            let is_list = part == Part::List;
            let (at_time, count) = if is_list {
                (1, given.number(0) as usize)
            } else {
                (0, 1)
            };
            s.fractions(&mut belts.fractions, given, at_time + 1);
            belts.weights.clear();
            let first = at_time + 1 + s.leaks.len();
            let numbers = (first..first + count).map(|q| given.number(q));
            belts.weights.extend(numbers);
            let time = given.number(at_time);
            // Nothing says what less than nothing on a conveyor would be: isee has
            // no number below 0 for what one starts with, nor for what flows into
            // it ("Equation Tab").
            let below = belts.weights.iter().copied().find(|v| *v < 0.0);
            if let Some(below) = below {
                belts.stop(at, below, Why::Negative);
                return f64::NAN;
            }
            let slats = belts.slats(time, dt);
            match slats.and_then(|n| belts.resize(s, at, n).map(|()| n)) {
                Ok(n) => {
                    let (belt, load) = (&mut belts.all[at].now, (is_list, &belts.weights[..]));
                    belt.load(s, dt, &belts.fractions, n, load, &mut belts.reach);
                    belt.total(s)
                }
                Err(why) => {
                    belts.stop(at, time, why);
                    f64::NAN
                }
            }
        }
        Part::Out | Part::Last => {
            let port = given.number(0) as u32;
            s.fractions(&mut belts.fractions, given, 1);
            let now = &belts.all[at].now;
            let (first, all) = (now.before(s, 1), now.lots(s).len());
            let (mut kept, mut gone) = (0.0, 0.0);
            let is_last = port == 0 || part == Part::Last;
            let n = if is_last { first } else { all };
            let take = |_, k: usize, v| gone += if k as u32 + 1 == port { v } else { 0.0 };
            let keep = |i, left| kept += if i < first { left } else { 0.0 };
            now.leaks(s, dt, &belts.fractions, n, take, keep);
            if port == 0 { kept } else { gone }
        }
        Part::Move => {
            let mut next = std::mem::take(&mut belts.all[at].next);
            let moved = go_on(&mut next, s, dt, at, given, shared, belts);
            let total = next.total(s);
            belts.all[at].next = next;
            if let Err((value, why)) = moved {
                belts.stop(at, value, why);
            }
            total
        }
        Part::Turn => unreachable!("it is done once for all"),
        Part::Slat => {
            let slat = given.number(0).floor() - 1.0;
            let now = &belts.all[at].now;
            if !(slat >= 0.0 && slat < now.len as f64) {
                return f64::NAN;
            }
            let slat = slat as usize;
            let on_it = now.before(s, slat)..now.before(s, slat + 1);
            let lots = now.lots(s).take(on_it.end).skip(on_it.start);
            all_on(lots)
        }
        Part::Each(reducer) => {
            belts.all[at].now.held(s, &mut belts.weights);
            reduced(reducer, belts.weights.iter().copied())
        }
        Part::Size => belts.all[at].now.len as f64,
    }
}

/// Makes the belt `at` as it is a step on, or says why there is none, and the
/// number that will not do.
fn go_on(
    next: &mut Slats,
    s: &Shape,
    dt: f64,
    at: usize,
    given: &Arguments,
    shared: &Shared,
    belts: &mut Belts,
) -> Result<(), (f64, Why)> {
    let (heeds, stands) = (given.holds(1), given.holds(2));
    if stands {
        next.clone_from(&belts.all[at].now);
        return Ok(());
    }
    let time = given.number(0);
    let of_time = |why| (time, why);
    let depth = if heeds {
        belts.slats(time, dt).map_err(of_time)?
    } else {
        belts.all[at].now.depth
    };
    s.fractions(&mut belts.fractions, given, 3);
    next.follow(&belts.all[at].now, s, dt, &belts.fractions);
    next.depth = depth;
    // The belt is as long as the material on it needs, or as what enters now
    // does: it "is extended to accommodate a larger length, but not immediately
    // shortened for smaller lengths (unless no batches exist in the part that
    // would be truncated)" (XMILE 1.0 section 4.2.1).
    let last = next
        .lots(s)
        .next_back()
        .map_or(0, |lot| next.slat_of(lot) + 1);
    next.len = depth.max(last);
    let is_spread = s.places.iter().any(|p| *p != Place::Entry);
    let lands = if is_spread { next.len } else { 1 };
    let lots = next.lots(s).len() + lands;
    belts.resize(s, at, next.len.max(lots)).map_err(of_time)?;
    let Belts {
        all,
        fractions,
        theirs,
        weights,
        shares,
        reach,
        spare,
        ..
    } = belts;
    shares.clear();
    // What is put where material enters: all of it, where there is nothing to
    // spread it by.
    let mut entry = 0.0;
    let mut q = 3 + fractions.len();
    for place in &s.places {
        let mut amount = given.number(q);
        // What flows in from outside a module may be anything. One that is no number
        // makes no number of what is here, as it does outside.
        if amount < 0.0 {
            return Err((amount / dt, Why::Backwards));
        }
        q += 1;
        weights.clear();
        match *place {
            Place::Entry => {}
            Place::Even => weights.resize(depth, 1.0),
            Place::Content => next.held(s, weights),
            Place::Table => {
                // 0 is the exit. isee's page has it both ways: its worked example
                // says that "the last value comes out soonest", and its formula for
                // the mean time on the belt, `average_delay/LOOKUPMEAN(profile)`,
                // is right only if x is the delay. The one real model that is known
                // to use a table (test/conveyors/sir_social_distancing_mixnot.stmx)
                // has that formula.
                let table = &shared.tables[given.listed(given.pair(q).0)];
                q += 1;
                let x = |i: usize| (i as f64 + 0.5) / depth as f64;
                let weight = |i| table.at(table.mode, x(i), &mut 0).max(0.0);
                weights.extend((0..depth).map(weight));
            }
            Place::Source(leak) | Place::Beside(leak) => {
                let (list, shape) = given.pair(q);
                let (from, shape) = (&all[given.listed(list)].now, &shared.shapes[shape as usize]);
                shape.fractions(theirs, given, q + 1);
                q += 1 + theirs.len();
                let (n, w) = (from.len as u64, shape.width());
                // To the slat as far along this belt, the one nearer the exit
                // where two are as near.
                let mirrored = |i: usize| (2 * i as u64 + 1) * depth as u64;
                let to = |i: usize| mirrored(i).div_ceil(2 * n) as usize - 1;
                let is_beside = matches!(place, Place::Beside(_));
                weights.resize(if is_beside { next.len } else { depth }, 0.0);
                let take = |i: usize, k: usize, v: f64| {
                    if k as u32 != leak {
                        return;
                    }
                    let slat = from.slat_of(&from.lots[i * w..]);
                    if !is_beside {
                        weights[to(slat)] += v;
                    } else if slat > 0 {
                        // Only a number that is set as a model runs makes this belt
                        // the shorter one.
                        weights[(slat - 1).min(next.len - 1)] += v;
                    }
                };
                from.leaks(shape, dt, theirs, from.lots.len() / w, take, |_, _| {});
                // What a belt that stands still would lose it does not.
                if is_beside && amount > 0.0 {
                    amount = weights.iter().sum();
                }
            }
        }
        let all: f64 = weights.iter().sum();
        if all > 0.0 {
            shares.resize(next.len, 0.0);
            let each = shares.iter_mut().zip(&*weights);
            each.for_each(|(share, w)| *share += amount * w / all);
        } else {
            entry += amount;
        }
    }
    if shares.is_empty() {
        let lands = std::iter::once((depth - 1, entry));
        next.put(s, depth, fractions, reach, spare, lands);
    } else {
        shares[depth - 1] += entry;
        let lands = shares.iter().copied().enumerate();
        next.put(s, depth, fractions, reach, spare, lands);
    }
    Ok(())
}
