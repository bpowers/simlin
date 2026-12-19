// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Finding the units that nobody gave, and with them the claims that are false.

use std::collections::VecDeque;

use super::algebra::{DIMENSIONLESS, UnitId};
use super::check::{Checker, Claim, Why};

/// The most powers of base units that may be written down for the sake of
/// variables that nobody gave any. No model comes near it. Without it a chain of
/// products that was made for the purpose would take its length squared.
pub const MOST: usize = 1 << 20;

/// What is looked at next: a claim that is ready, or an unknown that nothing has
/// given.
enum Next {
    Claim(u32),
    Unknown(usize),
}

impl Checker<'_> {
    /// Works through the claims from those with one unknown left.
    ///
    /// Units that nothing gives get a unit of their own to stand in for them,
    /// which shows what is contradictory among variables that nobody gave any.
    /// So do the inputs of a model that is used in another, before what they are
    /// given is looked at: then the model is worked out by itself, and a wrong
    /// argument is what is blamed, and not the function.
    pub fn solve(&mut self) {
        // The claims each unknown is in, side by side.
        let count = self.of.len();
        let mut first = vec![0u32; count + 1];
        self.unknowns
            .iter()
            .for_each(|u| first[u.0 as usize + 1] += 1);
        (0..count).for_each(|v| first[v + 1] += first[v]);
        let mut at = first.clone();
        let mut uses = vec![0u32; self.unknowns.len()];
        let mut has_equation = vec![false; count];
        let mut ready: [VecDeque<u32>; 4] = Default::default();
        for c in 0..self.claims.len() as u32 {
            let mut open = 0;
            for u in self.unknowns(c) {
                let v = self.unknowns[u].0 as usize;
                uses[at[v] as usize] = c;
                at[v] += 1;
                // Some were found after the claim was made.
                open += u32::from(self.of[v].is_none());
            }
            let claim = &mut self.claims[c as usize];
            claim.open = open;
            has_equation[claim.at.var.0 as usize] |= matches!(claim.why, Why::Equation(_));
            self.look_at(c, &mut ready);
        }
        // Of the rest, those that no equation gives, plain numbers mostly, are
        // the first to get a stand-in.
        let used = (0..count).filter(|&v| first[v] < first[v + 1]);
        let (others, plain): (Vec<usize>, Vec<usize>) = used.partition(|&v| has_equation[v]);
        let is_port = |v: &usize| self.is_port.get(*v) == Some(&true);
        let mut ports: VecDeque<usize> = (0..count).filter(is_port).collect();
        let mut rest: VecDeque<usize> = plain.into_iter().chain(others).collect();
        loop {
            let (own, later) = ready.split_at_mut(1);
            let next = own[0].pop_front().map(Next::Claim);
            let next = next.or_else(|| ports.pop_front().map(Next::Unknown));
            let next = next.or_else(|| {
                let claim = later.iter_mut().find_map(VecDeque::pop_front);
                claim.map(Next::Claim)
            });
            let found = match next.or_else(|| rest.pop_front().map(Next::Unknown)) {
                None => break,
                Some(Next::Claim(c)) => {
                    let claim = &mut self.claims[c as usize];
                    claim.is_ready = false;
                    if claim.open == 0 {
                        self.settle(c);
                        None
                    } else {
                        self.last_unknown(c)
                    }
                }
                Some(Next::Unknown(v)) if self.of[v].is_some() => None,
                Some(Next::Unknown(_)) if self.units.size() >= MOST => break,
                Some(Next::Unknown(v)) => Some((v, self.units.stand_in())),
            };
            let Some((v, unit)) = found else { continue };
            self.of[v] = Some(unit);
            for &c in &uses[first[v] as usize..first[v + 1] as usize] {
                self.claims[c as usize].open -= 1;
                self.look_at(c, &mut ready);
            }
        }
    }

    fn unknowns(&self, c: u32) -> std::ops::Range<usize> {
        let (start, end) = self.claims[c as usize].unknowns;
        start as usize..end as usize
    }

    /// Has a claim wait for its turn if it has no more than one unknown left, but
    /// for one whose units are all known: that is true or not, whatever else is
    /// found.
    fn look_at(&mut self, c: u32, ready: &mut [VecDeque<u32>; 4]) {
        let Claim { open, is_ready, .. } = self.claims[c as usize];
        if open > 1 || is_ready {
            return;
        }
        if open == 0 {
            let (unit, _) = self.total(c);
            if self.is_certain(unit) {
                return self.settle(c);
            }
        }
        self.claims[c as usize].is_ready = true;
        ready[self.turn(c)].push_back(c);
    }

    /// How soon to use a claim that is ready: the first are what units are found
    /// by, and a later one that contradicts them is what is blamed.
    ///
    /// They are taken in the order a person would: what a variable's own
    /// equation says and all that a model that is used in another does, then
    /// what the inputs of such a model are given, then what a stock and its
    /// flows say of each other, then what a variable's uses want.
    fn turn(&self, c: u32) -> usize {
        let Claim { at, why, .. } = self.claims[c as usize];
        let var = self.flat.var(at.var);
        let is_used = self.flat.scopes[var.scope as usize].by.is_some();
        match why {
            Why::Equation(_) if self.is_port[at.var.0 as usize] => 1,
            Why::Equation(_) if self.of[at.var.0 as usize].is_none() => 0,
            _ if is_used || !var.written => 0,
            Why::Flow(_) => 2,
            _ => 3,
        }
    }

    /// What a claim comes to by the units found so far, and the unknown left
    /// over if there is one.
    fn total(&mut self, c: u32) -> (UnitId, Option<(u32, i32)>) {
        let mut unit = self.claims[c as usize].known;
        let mut left = None;
        for u in self.unknowns(c) {
            let (v, e) = self.unknowns[u];
            match self.of[v as usize] {
                Some(found) => unit = self.units.times(unit, found, e),
                None => left = Some((v, e)),
            }
        }
        (self.settled(unit), left)
    }

    /// The one unknown left in a claim, and what it has to be, if there is such a
    /// unit. If there is not, that shows when it is given a stand-in.
    fn last_unknown(&mut self, c: u32) -> Option<(usize, UnitId)> {
        let (unit, left) = self.total(c);
        let (v, e) = left?;
        let found = self.units.power(unit, -1);
        let found = self.units.root(found, e)?;
        Some((v as usize, found))
    }

    /// Sees whether a claim with nothing left to find is true. One that is not
    /// may still say what a unit is that stands in for another.
    fn settle(&mut self, c: u32) {
        let (mut unit, _) = self.total(c);
        if unit == DIMENSIONLESS {
            return;
        }
        let powers = self.units.powers(unit).iter();
        let stand_ins = powers.filter(|p| self.units.name(p.0).is_none());
        if let Some(&(base, e)) = stand_ins.min_by_key(|p| p.1.unsigned_abs()) {
            let rest = self.units.without(unit, base, e);
            let found = self.units.power(rest, -1);
            if let Some(found) = self.units.root(found, e) {
                self.stands_for.insert(base, found);
                return;
            }
            if !self.is_certain(rest) {
                return;
            }
            unit = rest;
        }
        let Claim { at, why, .. } = self.claims[c as usize];
        self.untrue.push((at, why, unit));
    }

    /// A unit with what every stand-in turned out to be in its place. That can
    /// have stand-ins in it that are known by now, whose units are put into it
    /// first and stay there: a long row of them is gone through once.
    pub fn settled(&mut self, mut unit: UnitId) -> UnitId {
        let mut inside: Vec<u32> = Vec::new();
        loop {
            let of = inside.last().map_or(unit, |base| self.stands_for[base]);
            let Some((base, e, found)) = self.known_stand_in(of) else {
                if inside.pop().is_none() {
                    return unit;
                }
                continue;
            };
            if self.known_stand_in(found).is_some() {
                inside.push(base);
                continue;
            }
            let rest = self.units.without(of, base, e);
            let settled = self.units.times(rest, found, e);
            match inside.last() {
                Some(&base) => _ = self.stands_for.insert(base, settled),
                None => unit = settled,
            }
        }
    }

    /// The first factor of a unit that is a stand-in of which it is known what it
    /// stands for, and what that is.
    fn known_stand_in(&self, unit: UnitId) -> Option<(u32, i32, UnitId)> {
        if self.stands_for.is_empty() {
            return None;
        }
        let mut powers = self.units.powers(unit).iter();
        powers.find_map(|&(base, e)| Some((base, e, *self.stands_for.get(&base)?)))
    }

    /// Whether a unit has no stand-in in it.
    pub fn is_certain(&self, unit: UnitId) -> bool {
        let mut powers = self.units.powers(unit).iter();
        powers.all(|p| self.units.name(p.0).is_some())
    }
}
