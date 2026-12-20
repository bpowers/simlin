// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The arithmetic of equations: the one statement of what each operation gives,
//! for the compiler where it folds constants and the machine where it runs.

use crate::ir::{Binary, Unary};

/// Equality as equations mean it: exact, or within an epsilon, or within four
/// units in the last place.
///
/// Two values that are not numbers are equal. Their bits do not say: which of
/// them a processor gives, and with what sign, is an accident of how the
/// operation was compiled.
#[inline(always)]
pub fn approx_eq(a: f64, b: f64) -> bool {
    /// The numbers' order as integers', so that neighbours are one apart.
    #[inline(always)]
    fn ordered(f: f64) -> i64 {
        let bits = f.to_bits();
        (if bits >> 63 != 0 {
            !bits
        } else {
            bits ^ (1 << 63)
        }) as i64
    }
    if a == b || (a - b).abs() <= f64::EPSILON {
        return true;
    }
    if a.is_nan() || b.is_nan() {
        return a.is_nan() && b.is_nan();
    }
    ordered(a).wrapping_sub(ordered(b)).saturating_abs() <= 4
}

/// Whether a condition holds: any value but 0, one that is not a number
/// included.
#[inline(always)]
pub fn truthy(a: f64) -> bool {
    !approx_eq(a, 0.0)
}

/// `x` cut to a whole number of `q`s, and `x` itself where `q` is not above 0.
#[inline(always)]
pub fn quantum(x: f64, q: f64) -> f64 {
    if q <= 0.0 { x } else { (x / q).trunc() * q }
}

/// What is left of `l` with `r` taken from it a whole number of times, in the
/// sign of `r` (XMILE 1.0 section 3.3.1). It is exact: `l - r * floor(l / r)`
/// rounds, and 1e17 mod 3 would be 0.
pub fn modulo(l: f64, r: f64) -> f64 {
    let left = l % r;
    // Adding 0 makes a zero of either sign the one without.
    if left != 0.0 && (left < 0.0) != (r < 0.0) {
        left + r
    } else {
        left + 0.0
    }
}

/// How close to a whole number of steps a time has to be to count as that step,
/// in steps. A time a person writes as a step's (`0.3` at a step of `0.1`) is a
/// few units in the last place off it.
pub const STEP_TOLERANCE: f64 = 1e-6;

/// XMILE's `PULSE` (1.0 section 3.5.4): `volume / dt` for one step at `first`,
/// and again every `interval` where that is above 0. The step that has a pulse
/// is the first at or after the pulse's time.
pub fn pulse(time: f64, dt: f64, volume: f64, first: f64, interval: f64) -> f64 {
    let time = time + dt * STEP_TOLERANCE;
    if time < first || first.is_nan() {
        return 0.0;
    }
    let mut last = first;
    if interval > 0.0 {
        // The last to begin. The quotient can round down past it.
        let begun = ((time - first) / interval).floor();
        let nth = |n: f64| if n > 0.0 { first + n * interval } else { first };
        last = if nth(begun + 1.0) <= time {
            nth(begun + 1.0)
        } else {
            nth(begun)
        };
    }
    if time < last + dt { volume / dt } else { 0.0 }
}

/// `RAMP`: 0 until `start`, then `slope` for each unit of time until `end`, and
/// what it came to from there on.
pub fn ramp(time: f64, slope: f64, start: f64, end: f64) -> f64 {
    if time <= start || time.is_nan() || start.is_nan() {
        0.0
    } else if time >= end {
        slope * (end - start)
    } else {
        slope * (time - start)
    }
}

/// `SSHAPE`: an S from `bottom` to `top` as `x` goes from 0 to 1.
pub fn sshape(x: f64, bottom: f64, top: f64) -> f64 {
    bottom + (top - bottom) / (1.0 + from_library((-4.0 * (2.0 * x - 1.0)).exp()))
}

/// What the machine's maths library gives, whose last bit is another on another machine:
/// everything that is one of its functions goes through here, for tests to ask what of
/// an answer that bit decides ([`crate::shaken`]).
#[inline(always)]
pub fn from_library(v: f64) -> f64 {
    #[cfg(feature = "shaken")]
    let v = crate::shaken::shaken(v);
    v
}

/// What an operation gives for two values.
#[inline(always)]
pub fn binary(op: Binary, l: f64, r: f64) -> f64 {
    let truth = |b: bool| if b { 1.0 } else { 0.0 };
    match op {
        Binary::Add => l + r,
        Binary::Sub => l - r,
        Binary::Mul => l * r,
        Binary::Div => l / r,
        Binary::Lt => truth(l < r),
        Binary::Le => truth(l <= r),
        Binary::Gt => truth(l > r),
        Binary::Ge => truth(l >= r),
        Binary::Eq => truth(approx_eq(l, r)),
        Binary::Ne => truth(!approx_eq(l, r)),
        Binary::And => truth(truthy(l) && truthy(r)),
        Binary::Or => truth(truthy(l) || truthy(r)),
        // The second where they are equal, or where one is not a number.
        Binary::Max => {
            if l > r {
                l
            } else {
                r
            }
        }
        Binary::Min => {
            if l < r {
                l
            } else {
                r
            }
        }
        // Most of the powers that models have are squares. This is the nearest number to
        // one; glibc's `pow` gives its neighbour for one in some 1,600.
        Binary::Pow if r == 2.0 => l * l,
        Binary::Pow => from_library(l.powf(r)),
        Binary::Mod => modulo(l, r),
        Binary::Quantum => quantum(l, r),
        // Vensim's MODULO, which has the sign of what is divided: -9.9 and 3 give -0.9
        // in test/test-models/tests/rounding. XMILE's `mod` has the other.
        Binary::Rem => l - quantum(l, r),
    }
}

/// What an operation gives for one value.
#[inline(always)]
pub fn unary(op: Unary, a: f64) -> f64 {
    match op {
        Unary::Not => {
            if truthy(a) {
                0.0
            } else {
                1.0
            }
        }
        Unary::Abs => a.abs(),
        Unary::Arccos => from_library(a.acos()),
        Unary::Arcsin => from_library(a.asin()),
        Unary::Arctan => from_library(a.atan()),
        Unary::Cos => from_library(a.cos()),
        Unary::Cosh => from_library(a.cosh()),
        Unary::Exp => from_library(a.exp()),
        // XMILE 1.0 asks for the floor (note 7). Vensim's INTEGER is `Trunc`: of -9.9
        // it is -9 in test/test-models/tests/rounding.
        Unary::Int => a.floor(),
        Unary::Ln => from_library(a.ln()),
        Unary::Log10 => from_library(a.log10()),
        // A half goes to the even one, as Python has it. Stella has a ROUND too, and
        // whether that does the same is unverified.
        Unary::Round => a.round_ties_even(),
        Unary::Sign => {
            if a > 0.0 {
                1.0
            } else if a < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        Unary::Sin => from_library(a.sin()),
        Unary::Sinh => from_library(a.sinh()),
        Unary::Sqrt => a.sqrt(),
        Unary::Tan => from_library(a.tan()),
        Unary::Tanh => from_library(a.tanh()),
        Unary::Trunc => a.trunc(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NAN: f64 = f64::NAN;

    #[test]
    fn equality_allows_for_rounding() {
        assert!(
            approx_eq(0.1 + 0.2, 0.3)
                && approx_eq(1e17, 1e17 + 32.0)
                && approx_eq(NAN, -NAN)
                && approx_eq(0.0, -0.0)
        );
        assert!(
            !approx_eq(1.0, 1.0 + 1e-9)
                && !approx_eq(NAN, 0.0)
                && !approx_eq(1.0, NAN)
                && !approx_eq(f64::INFINITY, NAN)
        );
        assert!(
            approx_eq(f64::INFINITY, f64::INFINITY) && !approx_eq(f64::INFINITY, -f64::INFINITY)
        );
        assert!(truthy(NAN) && truthy(-0.5) && !truthy(1e-17));
    }

    /// By its definition: on for the step from each pulse's time on.
    #[test]
    fn a_pulse_is_on_for_one_step() {
        for (first, interval, dt) in [
            (3.0, 0.0, 1.0),
            (3.0, 4.0, 0.5),
            (0.0, 0.3, 0.1),
            (0.3, 0.9, 0.3),
            (2.0, 0.7, 0.25),
            (5.0, -1.0, 1.0),
            (1e6, 0.1, 0.1),
        ] {
            for step in 0..200u32 {
                let time = f64::from(step) * dt + if first == 1e6 { 1e6 - 1.0 } else { 0.0 };
                let near = time + dt * STEP_TOLERANCE;
                let count = if interval > 0.0 { 2000 } else { 1 };
                let on = (0..count)
                    .map(|n| first + f64::from(n) * interval)
                    .any(|at| near >= at && near < at + dt);
                assert_eq!(
                    pulse(time, dt, 5.0, first, interval),
                    if on { 5.0 / dt } else { 0.0 },
                    "{time} {first} {interval} {dt}"
                );
            }
        }
        // Faster than time moves is always on, and it does not count its way
        // there.
        for (first, interval) in [(0.0, 1e-22), (0.0, 1e-320), (0.0, 0.1)] {
            assert_eq!(pulse(1e6, 1.0, 4.0, first, interval), 4.0);
        }
        assert_eq!(pulse(1e6, 1.0, 4.0, 0.0, 2.0), 4.0);
        assert_eq!(pulse(1e6 + 1.0, 1.0, 4.0, 0.0, 2.0), 0.0);
        assert_eq!(
            [
                pulse(NAN, 1.0, 4.0, 0.0, 1.0),
                pulse(1.0, 1.0, 4.0, NAN, 1.0),
                pulse(3.0, 1.0, 4.0, 0.0, NAN)
            ],
            [0.0; 3]
        );
        assert_eq!(
            [
                pulse(0.0, 1.0, 4.0, 0.0, f64::INFINITY),
                pulse(9.0, 1.0, 4.0, 0.0, f64::INFINITY)
            ],
            [4.0, 0.0]
        );
    }

    #[test]
    fn a_ramp_stops_at_its_end() {
        let at = |t| ramp(t, 2.0, 1.0, 4.0);
        assert_eq!(
            [at(0.0), at(1.0), at(2.0), at(4.0), at(9.0), at(NAN)],
            [0.0, 0.0, 2.0, 6.0, 6.0, 0.0]
        );
        assert_eq!(ramp(5.0, 2.0, NAN, 9.0), 0.0);
    }
}
