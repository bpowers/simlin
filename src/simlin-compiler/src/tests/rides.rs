// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A conveyor by the rules alone, for the reader of models ([`super::reader`]): it
//! follows each lot of material by itself, from where that comes on to where it
//! leaves, and shares nothing with the crate. It is written to be read beside
//! `docs/design/conveyors.md` and isee's pages, which that names, and not to be
//! fast.

use std::collections::BTreeMap;

/// What is written of a conveyor, but for its equations.
#[derive(Default)]
pub struct Rules {
    pub leaks: Vec<Zone>,
    /// Where each inflow puts what it brings.
    pub puts: Vec<Put>,
    pub is_exponential: bool,
    pub is_discrete: bool,
    pub ignores_earlier: bool,
}

/// A leak: the part of the way it is on, and whether whole units leak.
pub struct Zone {
    pub from: f64,
    pub to: f64,
    pub is_whole: bool,
}

pub enum Put {
    AtTheEntry,
    Evenly,
    AsWhatIsThere,
    /// By a table of a variable, over how far there is to go.
    By(Vec<(f64, f64)>),
    /// Where a leak took it from another conveyor, by that one's number and the
    /// leak's.
    AsItWas(usize, usize),
}

/// Material that came to one place by a ride of one length. How long that was says
/// nothing of what leaks from an exponential one, and there what is on a place is
/// one lot.
#[derive(Clone)]
struct Lot {
    holds: f64,
    /// How many steps it had to ride when it came on.
    ride: usize,
    /// For each leak, what its fraction is of.
    came: Vec<f64>,
}

impl Lot {
    /// So many times as much.
    fn times(&self, n: f64) -> Lot {
        Lot {
            holds: self.holds * n,
            ride: self.ride,
            came: self.came.iter().map(|c| c * n).collect(),
        }
    }
}

/// What is on a conveyor. A lot is found by how many steps it stays after this one;
/// on one place, the one with the longest ride is the first.
#[derive(Clone, Default)]
pub struct Belt {
    lots: BTreeMap<(usize, std::cmp::Reverse<usize>), Lot>,
    /// How many places it has, and how many steps what comes on now rides.
    pub places: usize,
    ride: usize,
    /// What leaks of whole units are owed, less than one of each.
    owed: Vec<f64>,
    /// What each inflow of a discrete one has brought short of a unit, and what has
    /// come on in this unit of time, which began at a time.
    pub parts: Vec<f64>,
    pub spent: f64,
    pub unit: f64,
}

/// What leaves a conveyor in a step.
pub struct Leaving {
    pub at_the_end: f64,
    /// For each leak, how much of it was how many steps from the end.
    pub leaks: Vec<BTreeMap<usize, f64>>,
    /// What stays, each lot where it was.
    stays: Belt,
    /// The leaks' fractions, and the time step.
    fractions: Vec<f64>,
    dt: f64,
}

impl Leaving {
    pub fn leaked(&self, leak: usize) -> f64 {
        self.leaks[leak].values().sum()
    }

    pub fn all(&self) -> f64 {
        self.at_the_end + (0..self.leaks.len()).map(|k| self.leaked(k)).sum::<f64>()
    }
}

/// "Rounded to the nearest DT", and never none.
fn steps(time: f64, dt: f64) -> usize {
    assert!(time > 0.0, "{time} is no transit time");
    (((time / dt) + 0.5).floor() as usize).max(1)
}

/// Which unit of time after the start something leaves in, that stays so many
/// steps first.
pub fn unit_of(stays: f64, dt: f64) -> f64 {
    (stays * dt + 1e-6 * dt).floor()
}

/// How many whole units there are, where parts that add up to one are one.
pub fn units(sum: f64) -> f64 {
    (sum + 1e-9).floor()
}

/// What goes of what is left where so much is to: all, if that is all but for
/// rounding.
fn goes(wanted: f64, left: f64) -> f64 {
    let is_all = left - wanted <= 1e-9 * wanted;
    if is_all { left } else { wanted }
}

impl Zone {
    /// Whether a place is in it, that is the `n`th of so many from the entry: if its
    /// middle is, of two zones that meet there in the later one; or, where no place's
    /// is, if the zone's middle is on it, or at its end.
    fn has(&self, n: usize, of: usize) -> bool {
        let is_in = |n: usize| {
            let middle = (2 * n + 1) as f64 / (2 * of) as f64;
            self.from <= middle && middle < self.to
        };
        let own = (self.from + self.to) / 2.0 * of as f64;
        is_in(n) || !(0..of).any(is_in) && n == ((own - 1e-9).ceil() as usize).max(1) - 1
    }

    fn places(&self, of: usize) -> f64 {
        (0..of).filter(|&n| self.has(n, of)).count() as f64
    }
}

impl Rules {
    fn fractions(&self, given: &[f64]) -> Vec<f64> {
        // "Numbers outside this range will be forced to the nearest endpoint."
        let one = |f: &f64| if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) };
        given.iter().map(one).collect()
    }

    /// For each leak, what of a unit its fraction is of where that rides so long:
    /// what is left of it where the leak's zone starts, or all of it.
    fn of_a_unit(&self, ride: usize, fractions: &[f64]) -> Vec<f64> {
        let mut of = vec![None; self.leaks.len()];
        let mut left = 1.0;
        let mut in_turn: Vec<usize> = (0..self.leaks.len()).collect();
        in_turn.sort_by(|&a, &b| self.leaks[a].from.total_cmp(&self.leaks[b].from));
        for n in 0..ride {
            // What each takes on this place, by where its zone begins. "The amount of
            // material at the start of the leak zone" is less what every zone took that
            // is over by there.
            let mut takes: Vec<(usize, f64)> = Vec::new();
            for &k in &in_turn {
                let zone = &self.leaks[k];
                if zone.has(n, ride) {
                    let is_over = |j: usize| self.leaks[j].to <= zone.from;
                    let passed = takes.iter().filter(|t| is_over(t.0));
                    let there = left - passed.map(|t| t.1).sum::<f64>();
                    let whole = if self.ignores_earlier {
                        1.0
                    } else {
                        there.max(0.0)
                    };
                    let whole = *of[k].get_or_insert(whole);
                    takes.push((k, fractions[k] * whole / zone.places(ride)));
                }
            }
            let gone: f64 = takes.iter().map(|t| t.1).sum();
            left = f64::max(left - gone, 0.0);
        }
        of.into_iter().map(|of| of.unwrap()).collect()
    }

    /// What each leak is due from a lot that stays so many steps after this one, on
    /// a belt of so many places.
    fn due(&self, lot: &Lot, stays: usize, places: usize, f: &[f64], dt: f64) -> Vec<f64> {
        let mut left = lot.holds;
        let of = if self.is_exponential {
            places
        } else {
            lot.ride
        };
        let n = of - 1 - stays;
        let one = |(k, zone): (usize, &Zone)| match zone.has(n, of) {
            false => 0.0,
            true if self.is_exponential => f[k] * dt * lot.holds,
            true => {
                let due = goes(f[k] * lot.came[k] / zone.places(of), left);
                left -= due;
                due
            }
        };
        let mut all: Vec<f64> = self.leaks.iter().enumerate().map(one).collect();
        let sum: f64 = all.iter().sum();
        if self.is_exponential && goes(sum, lot.holds) == lot.holds && sum > 0.0 {
            all.iter_mut().for_each(|due| *due *= lot.holds / sum);
        }
        all
    }
}

impl Belt {
    /// One that starts with a total, or with what leaves in each unit of time.
    pub fn new(rules: &Rules, time: f64, given: &[f64], start: &[f64], dt: f64) -> Belt {
        let (n, f) = (steps(time, dt), rules.fractions(given));
        let mut belt = Belt {
            places: n,
            ride: n,
            owed: vec![0.0; f.len()],
            parts: vec![0.0; rules.puts.len()],
            ..Belt::default()
        };
        // The places that are left in one unit of time, the first and the last.
        let unit = |stays: usize| unit_of(stays as f64, dt);
        let together = |stays: usize| {
            let all = (0..n).filter(|&s| unit(s) == unit(stays));
            (all.clone().count(), all.max().unwrap())
        };
        if let [total] = start {
            // "The same way they would in steady state": a unit, at every place of
            // its ride.
            let mut one = Lot {
                holds: 1.0,
                ride: if rules.is_exponential { 0 } else { n },
                came: rules.of_a_unit(n, &f),
            };
            let mut ride = Vec::new();
            for stays in (0..n).rev() {
                ride.push((stays, one.clone()));
                let gone: f64 = rules.due(&one, stays, n, &f, dt).iter().sum();
                one.holds -= goes(gone, one.holds);
            }
            let sum: f64 = ride.iter().map(|(_, lot)| lot.holds).sum();
            let all = ride.iter_mut();
            all.for_each(|(_, lot)| *lot = lot.times(total / sum));
            // "Every slat holds an integer quantity. Any leftover from this
            // distribution is put in the slat that will exit first."
            if rules.leaks.iter().any(|zone| zone.is_whole) {
                let (_, mut first) = ride.pop().unwrap();
                first.holds = *total;
                for (_, lot) in &mut ride {
                    let units = self::units(lot.holds);
                    let stays = lot.times(if lot.holds > 0.0 {
                        units / lot.holds
                    } else {
                        1.0
                    });
                    let came = first.came.iter_mut().zip(lot.came.iter().zip(&stays.came));
                    came.for_each(|(first, (all, stays))| *first += all - stays);
                    first.holds -= units;
                    *lot = stays;
                }
                ride.push((0, first));
            }
            for (stays, lot) in ride {
                let at = if rules.is_discrete {
                    together(stays).1
                } else {
                    stays
                };
                belt.add(at, lot);
            }
        } else {
            for stays in 0..n {
                let all = start[(unit(stays) as usize).min(start.len() - 1)];
                let (places, last) = together(stays);
                let holds = match rules.is_discrete {
                    false => all / places as f64,
                    true if stays == last => all,
                    true => 0.0,
                };
                belt.put(rules, stays, holds, &f);
            }
        }
        belt.take_empty_away();
        belt
    }

    /// Adds a lot to what is there. What came there by a ride as long is one with
    /// it.
    fn add(&mut self, stays: usize, lot: Lot) {
        let at = (stays, std::cmp::Reverse(lot.ride));
        if let Some(there) = self.lots.get_mut(&at) {
            there.holds += lot.holds;
            let both = there.came.iter_mut().zip(lot.came);
            both.for_each(|(there, came)| *there += came);
        } else {
            self.lots.insert(at, lot);
        }
    }

    /// Puts material where it stays so many steps, which it rides as long as what
    /// comes on now does, or longer if that is what there is to go.
    fn put(&mut self, rules: &Rules, stays: usize, holds: f64, fractions: &[f64]) {
        if holds == 0.0 {
            return;
        }
        let mut ride = self.ride.max(stays + 1);
        let of = rules.of_a_unit(ride, fractions);
        let came = of.into_iter().map(|of| of * holds).collect();
        if rules.is_exponential {
            ride = 0;
        }
        self.add(stays, Lot { holds, ride, came });
    }

    fn take_empty_away(&mut self) {
        self.lots.retain(|_, lot| lot.holds != 0.0);
    }

    /// What each place holds, from the end.
    pub fn held(&self) -> Vec<f64> {
        let mut held = vec![0.0; self.places];
        self.lots
            .iter()
            .for_each(|(at, lot)| held[at.0] += lot.holds);
        held
    }

    pub fn total(&self) -> f64 {
        self.lots.values().map(|lot| lot.holds).sum()
    }

    pub fn leaving(&self, rules: &Rules, given: &[f64], dt: f64) -> Leaving {
        let f = rules.fractions(given);
        let mut stays = self.clone();
        let mut leaks = vec![BTreeMap::new(); f.len()];
        let due = |(at, lot): (&(usize, _), &Lot)| rules.due(lot, at.0, self.places, &f, dt);
        let due: Vec<Vec<f64>> = self.lots.iter().map(due).collect();
        // Whole units, of all that is owed.
        let mut units: Vec<f64> = vec![0.0; f.len()];
        for (k, _) in rules.leaks.iter().enumerate().filter(|(_, z)| z.is_whole) {
            let all = self.owed[k] + due.iter().map(|due| due[k]).sum::<f64>();
            units[k] = self::units(all);
            stays.owed[k] = all - units[k];
        }
        for ((at, lot), due) in stays.lots.iter_mut().zip(&due) {
            for (k, zone) in rules.leaks.iter().enumerate() {
                let of = if rules.is_exponential {
                    self.places
                } else {
                    lot.ride
                };
                let wants = match zone.is_whole {
                    false => due[k],
                    true if zone.has(of - 1 - at.0, of) => units[k],
                    true => 0.0,
                };
                let gone = goes(wants, lot.holds);
                lot.holds -= gone;
                if zone.is_whole {
                    units[k] = f64::max(units[k] - gone, 0.0);
                }
                *leaks[k].entry(at.0).or_insert(0.0) += gone;
            }
        }
        let owed = stays.owed.iter_mut().zip(units);
        owed.for_each(|(owed, unit)| *owed += unit);
        let ends = |lots: &BTreeMap<_, Lot>| {
            let of = |(at, lot): (&(usize, _), &Lot)| if at.0 == 0 { lot.holds } else { 0.0 };
            lots.iter().map(of).sum()
        };
        Leaving {
            at_the_end: ends(&stays.lots),
            leaks,
            stays,
            fractions: f,
            dt,
        }
    }

    /// The belt a step on, where what is new rides for a time, if that is heeded.
    /// Each inflow brings so much, and another conveyor's leak from where it says.
    pub fn next<'a>(
        &self,
        rules: &Rules,
        leaving: &Leaving,
        time: Option<f64>,
        brings: &[f64],
        from: impl Fn(usize) -> (&'a Leaving, usize),
    ) -> Belt {
        let mut next = leaving.stays.clone();
        next.take_empty_away();
        let lots = std::mem::take(&mut next.lots).into_iter();
        let lots = lots.filter(|(at, _)| at.0 > 0);
        next.lots = lots.map(|(at, lot)| ((at.0 - 1, at.1), lot)).collect();
        next.ride = time.map_or(self.ride, |time| steps(time, leaving.dt));
        let longest = next.lots.keys().map(|at| at.0 + 1).max().unwrap_or(0);
        next.places = next.ride.max(longest);
        let there = next.held();
        let n = next.ride;
        let mut lands = vec![0.0; next.places];
        for (put, &brings) in rules.puts.iter().zip(brings) {
            let parts: Vec<f64> = match put {
                Put::AtTheEntry => Vec::new(),
                Put::Evenly => vec![1.0; n],
                Put::AsWhatIsThere => there.clone(),
                Put::By(table) => {
                    let to_go = |stays: usize| (stays as f64 + 0.5) / n as f64;
                    (0..n)
                        .map(|s| f64::max(looked_up(table, to_go(s)), 0.0))
                        .collect()
                }
                Put::AsItWas(other, leak) => {
                    let mut parts = vec![0.0; n];
                    let (leaving, places) = from(*other);
                    for (stays, gone) in &leaving.leaks[*leak] {
                        // The place whose middle is as far along, or nearest to it,
                        // and of two the one nearer the end.
                        let far = |s: &usize| ((2 * s + 1) * places).abs_diff((2 * stays + 1) * n);
                        parts[(0..n).min_by_key(far).unwrap()] += gone;
                    }
                    parts
                }
            };
            let sum: f64 = parts.iter().sum();
            if sum > 0.0 {
                let all = lands.iter_mut().zip(parts);
                all.for_each(|(lands, part)| *lands += brings * part / sum);
            } else {
                lands[n - 1] += brings;
            }
        }
        for (stays, lands) in lands.into_iter().enumerate() {
            next.put(rules, stays, lands, &leaving.fractions);
        }
        next
    }
}

/// What a table has for an x: between two points along the line, and past the ends
/// what those have.
fn looked_up(table: &[(f64, f64)], x: f64) -> f64 {
    let after = table.iter().position(|p| p.0 >= x);
    match after {
        Some(0) => table[0].1,
        None => table[table.len() - 1].1,
        Some(i) => {
            let ((x0, y0), (x1, y1)) = (table[i - 1], table[i]);
            y0 + (y1 - y0) * (x - x0) / (x1 - x0)
        }
    }
}
