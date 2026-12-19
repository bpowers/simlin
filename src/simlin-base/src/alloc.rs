// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/// Complementary error function approximation using Abramowitz & Stegun 26.2.17.
/// For z >= 0, erfc(z) ~ P(t) * exp(-z^2) where t = 1/(1 + p*z).
/// Maximum error |epsilon(z)| <= 1.5e-7.
pub fn erfc_approx(z: f64) -> f64 {
    if z < 0.0 {
        return 2.0 - erfc_approx(-z);
    }
    let a1: f64 = 0.254829592;
    let a2: f64 = -0.284496736;
    let a3: f64 = 1.421413741;
    let a4: f64 = -1.453152027;
    let a5: f64 = 1.061405429;
    let p: f64 = 0.3275911;

    let t = 1.0 / (1.0 + p * z);
    (((((a5 * t + a4) * t) + a3) * t + a2) * t + a1) * t * (-z * z).exp()
}

/// Standard normal CDF: Phi(x) = P(X <= x) for X ~ N(0,1).
/// Computed as 0.5 * erfc(-x / sqrt(2)).
pub fn normal_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    0.5 * erfc_approx(-x / std::f64::consts::SQRT_2)
}

/// Compute the allocation curve value q_i(p) for a single requester.
///
/// Given a "market price" p and a priority profile (ptype, ppriority, pwidth, pextra),
/// returns the fraction of the request that should be allocated, scaled by request amount.
///
/// The price p decreases as supply tightens. Higher ppriority means higher priority,
/// so requesters with higher ppriority maintain their allocation at lower prices.
/// The survival function (1 - CDF) is used: fraction = P(priority >= p).
///
/// The width of the rectangular and the triangular curve is all of it, half on
/// each side of the priority: Vensim's runs in
/// `test/test-models/tests/allocate_available` and `allocate_by_priority`.
pub fn alloc_curve(
    p: f64,
    request: f64,
    ptype: i32,
    ppriority: f64,
    pwidth: f64,
    pextra: f64,
) -> f64 {
    if request <= 0.0 {
        return 0.0;
    }
    let fraction = match ptype % 10 {
        0 => {
            // Fixed quantity: allocated when price is at or below priority
            if p <= ppriority { 1.0 } else { 0.0 }
        }
        1 => {
            // Rectangular: survival function of uniform distribution
            let half_width = pwidth / 2.0;
            let lo = ppriority - half_width;
            let hi = ppriority + half_width;
            if p <= lo {
                1.0
            } else if p >= hi {
                0.0
            } else {
                (hi - p) / (hi - lo)
            }
        }
        2 => {
            // Triangular: survival function of triangular distribution
            let half_width = pwidth / 2.0;
            let lo = ppriority - half_width;
            let hi = ppriority + half_width;
            if p <= lo {
                1.0
            } else if p >= hi {
                0.0
            } else if p <= ppriority {
                let t = (hi - p) / (hi - lo);
                1.0 - 2.0 * (1.0 - t) * (1.0 - t)
            } else {
                let t = (hi - p) / (hi - lo);
                2.0 * t * t
            }
        }
        3 => {
            // Normal: survival function P(X >= p) where X ~ N(ppriority, pwidth^2)
            if pwidth <= 0.0 {
                if p <= ppriority { 1.0 } else { 0.0 }
            } else {
                normal_cdf((ppriority - p) / pwidth)
            }
        }
        4 => {
            // Exponential: survival function of symmetric exponential
            if pwidth <= 0.0 {
                if p <= ppriority { 1.0 } else { 0.0 }
            } else {
                let z = (p - ppriority) / pwidth;
                if z > 0.0 {
                    0.5 * (-z).exp()
                } else {
                    1.0 - 0.5 * z.exp()
                }
            }
        }
        5 => {
            // Constant Elasticity of Substitution (CES)
            if p <= 0.0 {
                1.0
            } else if ppriority <= 0.0 {
                0.0
            } else {
                let ratio = ppriority / p;
                let q = ratio.powf(pextra);
                if q.is_infinite() { 1.0 } else { q / (1.0 + q) }
            }
        }
        _ => {
            if p <= ppriority {
                1.0
            } else {
                0.0
            }
        }
    };
    let alloc = request * fraction;
    if ptype >= 10 { alloc.floor() } else { alloc }
}

/// Perform the ALLOCATE AVAILABLE computation across all requesters.
///
/// Uses bisection search to find the market-clearing "price" p such that
/// the sum of all allocations equals the available supply (or total demand
/// if supply exceeds it). No more is given out than there is, whatever the
/// profiles: where demand steps over the supply at one price (a width of 0,
/// whole units), those the step belongs to have a part of it in proportion, and
/// where no price brings it under the supply (an elasticity of 0), all are cut
/// in proportion. A fixed quantity is given whole or not at all. Vensim's runs
/// have none of these: unverified.
pub fn allocate_available(
    requests: &[f64],
    profiles: &[(f64, f64, f64, f64)],
    avail: f64,
) -> Vec<f64> {
    let n = requests.len();
    if n == 0 {
        return vec![];
    }

    let total_demand: f64 = requests.iter().filter(|r| **r > 0.0).sum();
    if avail >= total_demand {
        return requests.iter().map(|&r| r.max(0.0)).collect();
    }
    if avail <= 0.0 {
        return vec![0.0; n];
    }

    // Find the search range from priority values
    let mut p_min = f64::INFINITY;
    let mut p_max = f64::NEG_INFINITY;
    for (ptype, ppriority, pwidth, _pextra) in profiles.iter() {
        let pt = (*ptype as i32) % 10;
        let spread = match pt {
            0 => 1.0,
            1 | 2 => *pwidth,
            3 => pwidth * 6.0,
            4 => pwidth * 10.0,
            5 => ppriority * 10.0,
            _ => 1.0,
        };
        p_min = p_min.min(ppriority - spread);
        p_max = p_max.max(ppriority + spread);
    }

    let at = |p: f64, i: usize| {
        let (pt, pp, pw, pe) = profiles[i];
        alloc_curve(p, requests[i], pt as i32, pp, pw, pe)
    };
    let demand = |p: f64| -> f64 { (0..n).map(|i| at(p, i)).sum() };

    // The curves with a tail ask for something at any price, so the range is
    // widened until the demand at its ends is on either side of the supply.
    let mut step = (p_max - p_min).max(1.0);
    while demand(p_max) > avail && p_max < f64::INFINITY {
        p_min = p_max;
        p_max += step;
        step *= 2.0;
    }
    while demand(p_min) < avail && p_min > f64::NEG_INFINITY {
        p_min -= step;
        step *= 2.0;
    }

    // Bisection search for the market-clearing price
    let mut lo = p_min;
    let mut hi = p_max;
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if demand(mid) < avail {
            hi = mid;
        } else {
            lo = mid;
        }
        if (hi - lo).abs() < 1e-14 * (1.0 + hi.abs()) {
            break;
        }
    }

    // `lo` asks for the supply or more and `hi` for less, and between them is
    // the price, or the step in the demand that has no price at the supply.
    let (at_lo, at_hi) = (demand(lo), demand(hi));
    if at_lo <= avail {
        return (0..n).map(|i| at(lo, i)).collect();
    }
    let (part, cut) = if at_hi > avail {
        (0.0, avail / at_hi)
    } else {
        ((avail - at_hi) / (at_lo - at_hi), 1.0)
    };
    (0..n)
        .map(|i| {
            let ptype = profiles[i].0 as i32;
            let part = if (1..=5).contains(&(ptype % 10)) {
                part
            } else {
                0.0
            };
            let given = (at(hi, i) + part * (at(lo, i) - at(hi, i))) * cut;
            if ptype >= 10 { given.floor() } else { given }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of curve, in fractions and in whole units.
    const KINDS: [f64; 12] = [
        0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
    ];

    /// Hold an allocation to what it is: nobody has less than nothing or more
    /// than they asked for, no more is given out than there is, and all of what
    /// is short is given out, but for the part of a unit whole units leave and a
    /// fixed quantity there is not enough for.
    fn assert_shared_out(requests: &[f64], profiles: &[(f64, f64, f64, f64)], avail: f64) {
        let given = allocate_available(requests, profiles, avail);
        let what = format!("{requests:?} by {profiles:?} of {avail}: {given:?}");
        let demand: f64 = requests.iter().map(|r| r.max(0.0)).sum();
        for ((given, asked), profile) in given.iter().zip(requests).zip(profiles) {
            let asked = asked.max(0.0);
            assert!(*given >= 0.0 && *given <= asked * (1.0 + 1e-12), "{what}");
            if profile.0 >= 10.0 && avail < demand {
                assert_eq!(given.fract(), 0.0, "{what}");
            }
            if profile.0 == 0.0 {
                assert!(*given == 0.0 || *given == asked, "{what}");
            }
        }
        let total: f64 = given.iter().sum();
        assert!(total <= avail * (1.0 + 1e-9), "{total} given out, {what}");
        if profiles
            .iter()
            .all(|profile| (1.0..=5.0).contains(&profile.0))
        {
            let short = avail.min(demand);
            assert!(total >= short * (1.0 - 1e-9), "{total} given out, {what}");
        }
    }

    #[test]
    fn no_more_is_given_out_than_there_is() {
        for kind in KINDS {
            for (priority, width, extra) in [
                (1.0, 1.0, 1.0),
                (5.0, 2.0, 0.5),
                (3.0, 0.0, 2.0),
                (0.5, 1.0, 0.1),
                (2.0, 1.0, 0.0),
                (-3.0, 4.0, 1.0),
                (0.0, 1e-3, 1.0),
                (1e6, 10.0, 3.0),
                (2.0, -1.0, -1.0),
            ] {
                let profile = (kind, priority, width, extra);
                let beside = (kind, priority + 1.0, width, extra);
                for avail in [1e-6, 0.001, 1.0, 10.0, 60.0, 99.999, 199.0, 299.9999, 400.0] {
                    for (requests, profiles) in [
                        (vec![100.0], vec![profile]),
                        (vec![100.0; 3], vec![profile; 3]),
                        (vec![100.0, 40.5], vec![profile, beside]),
                        (vec![100.0, -5.0, 0.0], vec![profile, beside, profile]),
                        (vec![100.0, 100.0], vec![profile, (1.0, 1.0, 1.0, 0.0)]),
                        (vec![1e9, 1e-3], vec![profile, beside]),
                    ] {
                        assert_shared_out(&requests, &profiles, avail);
                    }
                }
            }
        }
    }

    /// Requests that are alike have the same share however far out the price is,
    /// and one with twice the pull has the more.
    #[test]
    fn a_price_far_past_the_priorities_is_found() {
        let ces = |priority: f64| (5.0, priority, 1.0, 1.0);
        for given in allocate_available(&[100.0; 3], &[ces(1.0); 3], 10.0) {
            assert!((given - 10.0 / 3.0).abs() < 1e-9, "{given}");
        }
        // 100 p/(p + x) for p of 1 and 2 add up to 1 at x = 298.334.
        let given = allocate_available(&[100.0; 2], &[ces(1.0), ces(2.0)], 1.0);
        assert!((given[0] - 0.334_074_896).abs() < 1e-8, "{given:?}");
        assert!((given[1] - 0.665_925_104).abs() < 1e-8, "{given:?}");
    }

    /// With a width of 0 the higher priority is served first, and equal ones
    /// share what is left for them.
    #[test]
    fn equal_priorities_with_no_width_share() {
        let profiles = [2.0, 1.0, 1.0].map(|priority| (1.0, priority, 0.0, 0.0));
        let given = allocate_available(&[10.0, 10.0, 30.0], &profiles, 20.0);
        assert_eq!(given, [10.0, 2.5, 7.5]);
    }
}
