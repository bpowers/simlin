// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Sharing what there is among those who ask for it, as Vensim's
//! `ALLOCATE AVAILABLE` does.

use super::Memory;

/// A requester's profile: the kind of its demand curve, its priority, the
/// curve's width, and one more number that some kinds take.
pub type Profile = [f64; 4];

/// Shares `available` among the requests at the one price where the demands add
/// up to it.
///
/// Where a curve is a step there may be no such price: just below one the
/// demands are more than there is, and just above it less. Then those that are
/// on the step share what the others leave, in proportion to what they lose by
/// it, so what is given out is what there is. What Vensim does there is
/// unverified: no run checked in has a step. A curve in whole numbers gives what
/// it does above the price, and leaves the rest.
///
/// Curves that no price brings under what there is have no answer.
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
    // there is as much, each time twice as far.
    let mut reach = 1.0;
    while !falls_short(high) {
        if !high.is_finite() {
            return give(&|_, _| f64::NAN);
        }
        (low, high, reach) = (high, high + reach, reach * 2.0);
    }
    reach = 1.0;
    while falls_short(low) {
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
    let left = (available - total(high)) / (total(low) - total(high));
    give(&|r, p| {
        let above = demand(high, r, p);
        if p[0] >= 10.0 {
            above
        } else {
            above + left * (demand(low, r, p) - above)
        }
    });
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
                0.5 * (-z).exp()
            } else {
                1.0 - 0.5 * z.exp()
            }
        }
        5 if price <= 0.0 => 1.0,
        5 if priority <= 0.0 => 0.0,
        5 => {
            let q = (priority / price).powf(extra);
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
        powers.iter().fold(0.0, |sum, p| (sum + p) * t) * (-z * z).exp()
    }
    if x.is_nan() {
        x
    } else {
        0.5 * erfc(-x / std::f64::consts::SQRT_2)
    }
}
