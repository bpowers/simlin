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
}

/// Why a run cannot go on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stopped {
    /// Which belt it is, among all.
    pub belt: u32,
    /// How long what enters it now was to ride.
    pub time: f64,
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
}

#[derive(Clone, Default, Debug)]
struct Slats {
    /// [`Shape::width`] numbers for each slat: what it holds and, where leaks
    /// take a share of what came in, how many slats the belt had then and what
    /// each leak takes in a step for each unit of its fraction.
    all: Vec<f64>,
    /// How many steps what enters now rides.
    depth: usize,
    /// For each leak of whole units, what is due and not yet a whole one.
    due: Vec<f64>,
}

#[derive(Clone, Default, Debug)]
struct Belt {
    now: Slats,
    next: Slats,
}

/// Every belt of a run, and space to work in.
#[derive(Clone, Default, Debug)]
pub struct Belts {
    all: Vec<Belt>,
    /// The first belt that had no meaning, after which the others have none.
    pub stopped: Option<Stopped>,
    /// The numbers that all the belts are made of, the most there may be, and
    /// the most slats that one belt may have.
    pub held: u64,
    pub most: u64,
    longest: f64,
    fractions: Vec<f64>,
    theirs: Vec<f64>,
    weights: Vec<f64>,
    shares: Vec<f64>,
    reach: Vec<Reach>,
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
    pub fn new(count: u32, limits: &Limits) -> Belts {
        Belts {
            all: vec![Belt::default(); count as usize],
            longest: limits.slats,
            most: limits.numbers,
            ..Belts::default()
        }
    }

    /// Takes everything off them, for a run from the start.
    pub fn clear(&mut self, limits: &Limits) {
        *self = Belts::new(self.all.len() as u32, limits);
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

    /// Makes sure that there is room for a belt that had `old` slats to have
    /// `new`, and notes that it has.
    fn resize(&mut self, s: &Shape, old: usize, new: usize) -> Result<(), Why> {
        let numbers = |slats: usize| (2 * slats * s.width()) as u64;
        let held = self.held + numbers(new) - numbers(old);
        if held > self.most {
            return Err(Why::NoRoom);
        }
        self.held = held;
        Ok(())
    }

    fn stop(&mut self, belt: usize, time: f64, why: Why) {
        let belt = belt as u32;
        self.stopped.get_or_insert(Stopped { belt, time, why });
    }
}

impl Leak {
    fn covers(&self, slat: usize, slats: f64) -> bool {
        let from_entry = 1.0 - (slat as f64 + 0.5) / slats;
        self.is_everywhere() || (self.from..=self.to).contains(&from_entry)
    }

    fn is_everywhere(&self) -> bool {
        self.from <= 0.0 && self.to >= 1.0
    }
}

impl Shape {
    fn width(&self) -> usize {
        if self.is_exponential || self.leaks.is_empty() {
            1
        } else {
            2 + self.leaks.len()
        }
    }

    /// The leaks' fractions as they can be: none is less than nothing, no share
    /// is more than all, and one that is not a number is none.
    ///
    /// isee has every fraction "forced to the nearest endpoint" of 0 to 1 ("Equation
    /// Tab"). One that is for a unit of time can be more, by the choice of the
    /// unit; that Stella makes 1 of it is unverified.
    fn fractions(&self, out: &mut Vec<f64>, given: &Arguments, first: usize) {
        let most = if self.is_exponential {
            f64::INFINITY
        } else {
            1.0
        };
        out.clear();
        let fractions = (0..self.leaks.len()).map(|k| given.number(first + k));
        out.extend(fractions.map(|f| f.max(0.0).min(most)));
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
            (0..slats).filter(|&i| l.covers(i, length)).count() as f64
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
                if !l.covers(i, length) {
                    continue;
                }
                let is_first = i + 1 == slats || !l.covers(i + 1, length);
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

/// What fractions that add up to 1 may be off by.
const ROUNDING: f64 = 1e-9;

impl Slats {
    fn len(&self, s: &Shape) -> usize {
        self.all.len() / s.width()
    }

    fn held(&self, s: &Shape) -> impl ExactSizeIterator<Item = f64> + Clone + '_ {
        self.all.chunks_exact(s.width()).map(|slat| slat[0])
    }

    /// Whether a leak takes from slat `i`. By a share of what came in, that goes
    /// by how long the belt was when it did: "the meaning of the leak zone is
    /// determined based on the transit time when the material entered"
    /// ("Traditional Conveyor Computation").
    #[inline(always)]
    fn leaks_at(&self, s: &Shape, l: &Leak, i: usize) -> bool {
        let slats = if s.is_exponential {
            self.all.len() as f64
        } else {
            self.all[i * s.width() + 1]
        };
        l.covers(i, slats)
    }

    /// What slat `i` keeps, after showing `take` what each leak takes from it.
    #[inline(always)]
    fn leak(
        &self,
        s: &Shape,
        dt: f64,
        fractions: &[f64],
        i: usize,
        mut take: impl FnMut(usize, f64),
    ) -> f64 {
        let slat = &self.all[i * s.width()..];
        let held = slat[0];
        let mut left = held;
        if s.is_exponential {
            let share = |k: usize| {
                if self.leaks_at(s, &s.leaks[k], i) {
                    held.max(0.0) * fractions[k] * dt
                } else {
                    0.0
                }
            };
            let wanted: f64 = (0..fractions.len()).map(share).sum();
            // Where they want more than there is they share it, and all of it is
            // all of it, with nothing left over from rounding.
            let takes_all = wanted > held && held > 0.0;
            let scale = if takes_all { held / wanted } else { 1.0 };
            (0..fractions.len()).for_each(|k| take(k, share(k) * scale));
            return if takes_all { 0.0 } else { held - wanted };
        }
        for k in 0..fractions.len() {
            if self.leaks_at(s, &s.leaks[k], i) {
                let gone = f64::min(fractions[k] * slat[2 + k], left);
                left -= gone;
                take(k, gone);
            }
        }
        left
    }

    /// Goes over the first `n` slats: shows `take` the slat, the leak and what it
    /// takes, then `keep` the slat and what stays. Returns what is then due of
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
        if !s.leaks.iter().any(|l| l.is_whole) {
            for i in 0..n {
                let left = self.leak(s, dt, fractions, i, |k, v| take(i, k, v));
                keep(i, left);
            }
            return Vec::new();
        }
        // "The fractional amount of the leakage is computed and accumulated until
        // it exceeds 1, then one unit of material is leaked" ("Traditional
        // Conveyor Computation"). The units come off nearest the exit first,
        // which is unverified.
        let mut due = self.due.clone();
        for i in 0..self.len(s) {
            self.leak(s, dt, fractions, i, |k, v| due[k] += v);
        }
        let mut units: Vec<f64> = due.iter().map(|d| d.floor()).collect();
        due.iter_mut().zip(&units).for_each(|(d, u)| *d -= u);
        let mut parts = vec![0.0; fractions.len()];
        for i in 0..n {
            parts.fill(0.0);
            self.leak(s, dt, fractions, i, |k, v| parts[k] = v);
            let mut left = self.all[i * s.width()];
            for (k, l) in s.leaks.iter().enumerate() {
                let wanted = match l.is_whole {
                    true if !self.leaks_at(s, l, i) => 0.0,
                    true => units[k],
                    false => parts[k],
                };
                let gone = f64::min(wanted, left);
                left -= gone;
                if l.is_whole {
                    units[k] -= gone;
                }
                take(i, k, gone);
            }
            keep(i, left);
        }
        due.iter().zip(&units).map(|(d, u)| d + u).collect()
    }

    /// Adds material to slat `i` of what is a belt of `depth` slats for what
    /// enters now.
    fn put(&mut self, s: &Shape, i: usize, amount: f64, depth: usize, reach: &[Reach]) {
        let slat = &mut self.all[i * s.width()..][..s.width()];
        // Of what is gone nothing more leaks.
        if slat[0] == 0.0 {
            slat.fill(0.0);
        }
        slat[0] += amount;
        if let [_, slats, takes @ ..] = slat {
            // Two lots on one slat leak where the one that came to the longer
            // belt does, which isee does not say. What is put further back than
            // new material enters has longer to leak its share.
            let depth = depth.max(i + 1) as f64;
            *slats = slats.max(depth);
            for ((take, l), r) in takes.iter_mut().zip(&s.leaks).zip(reach) {
                let across = if l.is_everywhere() { depth } else { r.across };
                if across > 0.0 {
                    *take += amount * r.left / across;
                }
            }
        }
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
        self.depth = n;
        self.due = vec![0.0; fractions.len()];
        self.all = vec![0.0; n * w];
        s.reach(n, fractions, reach);
        // The unit of time after the start that a slat leaves in.
        let unit = |i: usize| (i as f64 * dt + dt * STEP_TOLERANCE).floor() as usize;
        if !is_list {
            // "Conveyors are initialized to hold material the same way they would
            // in steady state" ("Traditional Conveyor Computation"): one unit's
            // ride, from slat to slat.
            self.put(s, n - 1, 1.0, n, reach);
            for i in (1..n).rev() {
                let left = self.leak(s, dt, fractions, i, |_, _| {});
                self.all.copy_within(i * w..(i + 1) * w, (i - 1) * w);
                self.all[(i - 1) * w] = left;
            }
            let ride: f64 = self.held(s).sum();
            let scale = if ride > 0.0 { numbers[0] / ride } else { 0.0 };
            // All of a slat's numbers but how many slats there were.
            let is_amount = |j: usize| j != 1;
            for slat in self.all.chunks_exact_mut(w) {
                let amounts = slat.iter_mut().enumerate().filter(|(j, _)| is_amount(*j));
                amounts.for_each(|(_, v)| *v *= scale);
            }
            // A discrete one has each unit of time's together where that begins
            // (XMILE 1.0 section 3.7.2). isee's page has another way to make them
            // whole, and which Stella does is unverified.
            for i in 1..n {
                if s.is_discrete && unit(i) == unit(i - 1) {
                    for j in (0..w).filter(|&j| is_amount(j)) {
                        let before = std::mem::take(&mut self.all[(i - 1) * w + j]);
                        self.all[i * w + j] += before;
                    }
                }
            }
            return;
        }
        // "Each entry in the list corresponds to a time unit, and its value will be
        // spread evenly over the slats within a time unit" ("Traditional Conveyor
        // Computation"), whether or not there are as many entries as slats.
        let mut i = 0;
        while i < n {
            let end = (i..n).find(|&j| unit(j) != unit(i)).unwrap_or(n);
            let all = numbers[unit(i).min(numbers.len() - 1)];
            if s.is_discrete {
                self.put(s, end - 1, all, n, reach);
            } else {
                let each = all / (end - i) as f64;
                (i..end).for_each(|j| self.put(s, j, each, n, reach));
            }
            i = end;
        }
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
            let slats = belts.slats(time, dt);
            match slats.and_then(|n| belts.resize(s, 0, n).map(|()| n)) {
                Ok(n) => {
                    let (belt, load) = (&mut belts.all[at].now, (is_list, &belts.weights[..]));
                    belt.load(s, dt, &belts.fractions, n, load, &mut belts.reach);
                    belt.held(s).sum()
                }
                Err(why) => {
                    belts.stop(at, time, why);
                    f64::NAN
                }
            }
        }
        Part::Out => {
            let port = given.number(0) as u32;
            s.fractions(&mut belts.fractions, given, 1);
            let now = &belts.all[at].now;
            let (mut kept, mut gone) = (0.0, 0.0);
            let n = if port == 0 { 1 } else { now.len(s) };
            let take = |_, k: usize, v| gone += if k as u32 + 1 == port { v } else { 0.0 };
            let keep = |i, left| kept = if i == 0 { left } else { kept };
            now.leaks(s, dt, &belts.fractions, n.min(now.len(s)), take, keep);
            if port == 0 { kept } else { gone }
        }
        Part::Move => {
            let mut next = std::mem::take(&mut belts.all[at].next);
            let moved = go_on(&mut next, s, dt, at, given, shared, belts);
            let total = next.held(s).sum();
            belts.all[at].next = next;
            if let Err(why) = moved {
                belts.stop(at, given.number(0), why);
            }
            total
        }
        Part::Turn => unreachable!("it is done once for all"),
        Part::Slat => {
            let slat = given.number(0).floor();
            let mut held = belts.all[at].now.held(s);
            let held = (slat >= 1.0).then(|| held.nth(slat as usize - 1));
            held.flatten().unwrap_or(f64::NAN)
        }
        Part::Each(reducer) => reduced(reducer, belts.all[at].now.held(s)),
        Part::Size => belts.all[at].now.len(s) as f64,
    }
}

/// Makes the belt `at` as it is a step on.
fn go_on(
    next: &mut Slats,
    s: &Shape,
    dt: f64,
    at: usize,
    given: &Arguments,
    shared: &Shared,
    belts: &mut Belts,
) -> Result<(), Why> {
    let (heeds, stands) = (given.holds(1), given.holds(2));
    if stands {
        next.clone_from(&belts.all[at].now);
        return Ok(());
    }
    let w = s.width();
    let depth = if heeds {
        belts.slats(given.number(0), dt)?
    } else {
        belts.all[at].now.depth
    };
    let old = belts.all[at].now.len(s);
    s.fractions(&mut belts.fractions, given, 3);
    {
        let now = &belts.all[at].now;
        next.depth = depth;
        next.all.clear();
        next.all.extend_from_slice(&now.all[w.min(now.all.len())..]);
        if !s.leaks.is_empty() {
            let keep = |i: usize, left| {
                if i > 0 {
                    next.all[(i - 1) * w] = left;
                }
            };
            next.due = now.leaks(s, dt, &belts.fractions, old, |_, _, _| {}, keep);
        }
    }
    // The belt is as long as the material on it needs, or as what enters now
    // does: it "is extended to accommodate a larger length, but not immediately
    // shortened for smaller lengths (unless no batches exist in the part that
    // would be truncated)" (XMILE 1.0 section 4.2.1).
    while next.len(s) > depth && next.all[next.all.len() - w] == 0.0 {
        next.all.truncate(next.all.len() - w);
    }
    let n = next.len(s).max(depth);
    belts.resize(s, old, n)?;
    next.all.resize(n * w, 0.0);
    let Belts {
        all,
        fractions,
        theirs,
        weights,
        shares,
        reach,
        ..
    } = belts;
    shares.clear();
    // What is put where material enters: all of it, where there is nothing to
    // spread it by.
    let mut entry = 0.0;
    let mut q = 3 + fractions.len();
    for place in &s.places {
        let amount = given.number(q);
        q += 1;
        weights.clear();
        match *place {
            Place::Entry => {}
            Place::Even => weights.resize(depth, 1.0),
            Place::Content => weights.extend(next.held(s)),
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
            Place::Source(leak) => {
                let (list, shape) = given.pair(q);
                let (from, shape) = (&all[given.listed(list)].now, &shared.shapes[shape as usize]);
                shape.fractions(theirs, given, q + 1);
                q += 1 + theirs.len();
                let n = from.len(shape) as u64;
                // To the slat as far along this belt, the one nearer the exit
                // where two are as near.
                let mirrored = |i: usize| (2 * i as u64 + 1) * depth as u64;
                let to = |i: usize| mirrored(i).div_ceil(2 * n) as usize - 1;
                weights.resize(depth, 0.0);
                let take = |i, k: usize, v: f64| {
                    if k as u32 == leak {
                        weights[to(i)] += v;
                    }
                };
                from.leaks(shape, dt, theirs, n as usize, take, |_, _| {});
            }
        }
        let all: f64 = weights.iter().sum();
        if all > 0.0 {
            shares.resize(n, 0.0);
            let each = shares.iter_mut().zip(&*weights);
            each.for_each(|(share, w)| *share += amount * w / all);
        } else {
            entry += amount;
        }
    }
    if entry != 0.0 || !shares.is_empty() {
        s.reach(depth, fractions, reach);
        next.put(s, depth - 1, entry, depth, reach);
        for (i, &share) in shares.iter().enumerate() {
            if share != 0.0 {
                next.put(s, i, share, depth, reach);
            }
        }
    }
    Ok(())
}
