// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The maths library as it could be on another machine.
//!
//! The C library's sines, exponentials, logarithms and powers are right but for their
//! last bit, and which way that goes is another from one system to the next. A test that
//! compares what a model gives with what it gave has to know which digits that bit
//! decides, and finds out by moving it.

use std::sync::atomic::{AtomicU64, Ordering};

static HOW: AtomicU64 = AtomicU64::new(0);

/// Has every result of the maths library moved by its last bit from now on, in every run
/// there is: not at all for 0, up for 1, down for 2, and for any other number up, down or
/// not at all by chance, the same result always the same way.
pub fn shake(how: u64) {
    HOW.store(how, Ordering::Relaxed);
}

/// A result as the last [`shake`] has it. One that is exact is so on every machine: such
/// a number ends in zeros.
pub(crate) fn shaken(v: f64) -> f64 {
    let bits = v.to_bits();
    if !v.is_finite() || bits.trailing_zeros() >= 16 {
        return v;
    }
    let mix = |x: u64| {
        let x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x ^ x >> 32
    };
    match HOW.load(Ordering::Relaxed) {
        0 => v,
        1 => v.next_up(),
        2 => v.next_down(),
        how => match mix(mix(bits) ^ how) % 3 {
            0 => v,
            1 => v.next_up(),
            _ => v.next_down(),
        },
    }
}
