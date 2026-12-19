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
pub fn allocate(d: &Memory, requests: &Memory, profiles: &[Profile], available: f64) {
    let wanted: f64 = requests.iter().map(|r| r.get()).filter(|r| *r > 0.0).sum();
    if available >= wanted || available <= 0.0 {
        let share = |r: f64| if available >= wanted { r.max(0.0) } else { 0.0 };
        return d
            .iter()
            .zip(requests)
            .for_each(|(d, r)| d.set(share(r.get())));
    }
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for [kind, priority, width, _] in profiles {
        // How far from a priority its curve still matters.
        let spread = match *kind as i32 % 10 {
            1 | 2 => *width,
            3 => width * 6.0,
            4 => width * 10.0,
            5 => priority * 10.0,
            _ => 1.0,
        };
        (low, high) = (low.min(priority - spread), high.max(priority + spread));
    }
    for _ in 0..100 {
        let middle = (low + high) / 2.0;
        let total: f64 = requests
            .iter()
            .zip(profiles)
            .map(|(r, p)| demand(middle, r.get(), *p))
            .sum();
        *(if total < available {
            &mut high
        } else {
            &mut low
        }) = middle;
        if (high - low).abs() < 1e-14 * (1.0 + high.abs()) {
            break;
        }
    }
    let price = (low + high) / 2.0;
    d.iter()
        .zip(requests)
        .zip(profiles)
        .for_each(|((d, r), p)| d.set(demand(price, r.get(), *p)));
}

/// How much of a request a price leaves, by the requester's demand curve.
fn demand(price: f64, request: f64, [kind, priority, width, extra]: Profile) -> f64 {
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
