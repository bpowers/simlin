// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Sharing what there is among those who ask for it, as Vensim's
//! `ALLOCATE AVAILABLE` does.

use super::Memory;
use crate::arithmetic::from_library;

/// A requester's profile: the kind of its demand curve, its priority, the
/// curve's width, and one more number that some kinds take.
pub type Profile = [f64; 4];

/// Shares `available` among the requests at the one price where the demands add
/// up to it. No more is given out than there is, whatever the curves are.
///
/// Where a curve is a step there may be no such price: just below one the
/// demands are more than there is, and just above it less. Then those that are
/// on the step share what the others leave, in proportion to what they lose by
/// it; in whole numbers, less what does not come to one. A fixed quantity (kind
/// 0) is given whole or not at all. Where no price brings the demands under what
/// there is, as with an elasticity of 0, all are cut alike. What Vensim does in
/// any of these is unverified: no run checked in has one.
pub fn allocate(d: &Memory, requests: &Memory, profiles: &[Profile], available: f64) {
    let give = |share: &dyn Fn(f64, &Profile) -> f64| {
        let each = d.iter().zip(requests).zip(profiles);
        each.for_each(|((d, r), p)| d.set(share(r.get(), p)));
    };
    let wanted: f64 = requests.iter().map(|r| r.get()).filter(|r| *r > 0.0).sum();
    if available >= wanted {
        return give(&|r, _| r.max(0.0));
    }
    if available <= 0.0 {
        return give(&|_, _| 0.0);
    }
    let total = |price: f64| -> f64 {
        let demands = requests.iter().zip(profiles);
        demands.map(|(r, p)| demand(price, r.get(), p)).sum()
    };
    let falls_short = |price| total(price) < available;
    let priorities = || profiles.iter().map(|p| p[1]);
    let mut low = priorities().fold(f64::INFINITY, f64::min);
    let mut high = priorities().fold(f64::NEG_INFINITY, f64::max);
    // Out to where there is less demand than there is to give, and to where
    // there is as much, each time twice as far. There may be no such place.
    let mut reach = 1.0;
    while !falls_short(high) && high < f64::INFINITY {
        (low, high, reach) = (high, high + reach, reach * 2.0);
    }
    reach = 1.0;
    while falls_short(low) && low > f64::NEG_INFINITY {
        (low, high, reach) = (low - reach, low, reach * 2.0);
    }
    for _ in 0..100 {
        let middle = (low + high) / 2.0;
        *(if falls_short(middle) {
            &mut high
        } else {
            &mut low
        }) = middle;
        if (high - low).abs() < 1e-14 * (1.0 + high.abs()) {
            break;
        }
    }
    let (most, least) = (total(low), total(high));
    if most <= available {
        return give(&|r, p| demand(low, r, p));
    }
    // How much of the step there is enough for, or how much of everything.
    let (part, cut) = if least > available {
        (0.0, available / least)
    } else {
        ((available - least) / (most - least), 1.0)
    };
    give(&|r, p| {
        let above = demand(high, r, p);
        let part = if is_fixed(p[0]) { 0.0 } else { part };
        let share = (above + part * (demand(low, r, p) - above)) * cut;
        if p[0] >= 10.0 { share.floor() } else { share }
    });
}

/// Whether a kind of curve is that of a fixed quantity, in fractions or in whole
/// numbers.
fn is_fixed(kind: f64) -> bool {
    !(1..=5).contains(&(kind as i32 % 10))
}

/// How much of a request a price leaves, by the requester's demand curve.
fn demand(price: f64, request: f64, &[kind, priority, width, extra]: &Profile) -> f64 {
    if request <= 0.0 {
        return 0.0;
    }
    let kind = kind as i32;
    let step = if price <= priority { 1.0 } else { 0.0 };
    // The width of a uniform or triangular curve is all of it (Vensim's output
    // in test/test-models/tests/allocate_*).
    let (from, to) = (priority - width / 2.0, priority + width / 2.0);
    let fraction = match kind % 10 {
        1 | 2 if price <= from => 1.0,
        1 | 2 if price >= to => 0.0,
        1 => (to - price) / (to - from),
        2 => {
            let t = (to - price) / (to - from);
            if price <= priority {
                1.0 - 2.0 * (1.0 - t) * (1.0 - t)
            } else {
                2.0 * t * t
            }
        }
        3 | 4 if width <= 0.0 => step,
        3 => normal((priority - price) / width),
        4 => {
            let z = (price - priority) / width;
            if z > 0.0 {
                0.5 * from_library((-z).exp())
            } else {
                1.0 - 0.5 * from_library(z.exp())
            }
        }
        5 if price <= 0.0 => 1.0,
        5 if priority <= 0.0 => 0.0,
        5 => {
            let q = from_library((priority / price).powf(extra));
            if q.is_infinite() { 1.0 } else { q / (1.0 + q) }
        }
        _ => step,
    };
    let share = request * fraction;
    if kind >= 10 { share.floor() } else { share }
}

/// The normal distribution's cumulative probability (Abramowitz and Stegun
/// 7.1.26).
fn normal(x: f64) -> f64 {
    fn erfc(z: f64) -> f64 {
        if z < 0.0 {
            return 2.0 - erfc(-z);
        }
        let t = 1.0 / (1.0 + 0.3275911 * z);
        let powers = [
            1.061405429,
            -1.453152027,
            1.421413741,
            -0.284496736,
            0.254829592,
        ];
        powers.iter().fold(0.0, |sum, p| (sum + p) * t) * from_library((-z * z).exp())
    }
    if x.is_nan() {
        x
    } else {
        0.5 * erfc(-x / std::f64::consts::SQRT_2)
    }
}
