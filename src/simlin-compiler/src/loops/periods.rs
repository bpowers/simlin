// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Which loops drove a run, and when.

/// A stretch of rows, both ends in it, over which one set of loops made up most
/// of what went on.
#[derive(Clone, PartialEq, Debug)]
pub struct Period {
    pub first: usize,
    pub last: usize,
    /// The loops, by the numbers they were given with, the strongest at its
    /// first row first.
    pub loops: Vec<usize>,
    /// Their shares together, on average.
    pub share: f64,
}

/// Loops equal by construction differ in their last bits, on which a lead must
/// not change hands: neither from one loop to another, nor from one sign to the
/// other, nor from one loop to two.
const TIE: f64 = 1e-9;
/// What is half of all activity, near enough.
const HALF: f64 = 0.5 * (1.0 - TIE);

/// The periods of one group of loops, given the number and the share at every
/// row of each, the most important first. At a row the reinforcing or the
/// balancing loops win by their sum, a tie going to the reinforcing, and the
/// fewest of the winners that make half of all activity are the set (the
/// reference's definition of dominance, section 2.1). Where the winners make
/// less than half, no period runs.
pub fn periods(shares: &[(usize, &[f64])]) -> Vec<Period> {
    let rows = shares.iter().map(|s| s.1.len()).min().unwrap_or(0);
    let mut out: Vec<Period> = Vec::new();
    // Whether the last period runs up to the row before, and the sum of its
    // shares.
    let (mut open, mut sum) = (false, 0.0);
    for t in 0..rows {
        let side = |up: bool| {
            let at = shares.iter().map(|s| s.1[t]);
            at.map(move |s| {
                if s.is_finite() && (s > 0.0) == up {
                    s.abs()
                } else {
                    0.0
                }
            })
        };
        let up = side(true).sum::<f64>() >= side(false).sum::<f64>() * (1.0 - TIE);
        let mut left: Vec<f64> = side(up).collect();
        let (mut loops, mut share) = (Vec::new(), 0.0);
        while share < HALF
            && let Some(i) = strongest(&left)
        {
            loops.push(shares[i].0);
            share += std::mem::take(&mut left[i]);
        }
        if share < HALF {
            open = false;
            continue;
        }
        let sorted = |loops: &[usize]| {
            let mut loops = loops.to_vec();
            loops.sort_unstable();
            loops
        };
        match out.last_mut() {
            Some(p) if open && sorted(&p.loops) == sorted(&loops) => {
                sum += share;
                (p.last, p.share) = (t, sum / (t + 1 - p.first) as f64);
            }
            _ => {
                (open, sum) = (true, share);
                out.push(Period {
                    first: t,
                    last: t,
                    loops,
                    share,
                });
            }
        }
    }
    out
}

/// The largest share, the first of those that tie, if there is one.
fn strongest(shares: &[f64]) -> Option<usize> {
    let largest = shares.iter().copied().fold(0.0, f64::max);
    let ties = |&s: &f64| s >= largest * (1.0 - TIE);
    shares.iter().position(ties).filter(|_| largest > 0.0)
}
