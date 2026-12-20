// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Functional Core
//
//! Which of many boxes are near one: the search asks this of every box it
//! moves, and most of a large diagram is nowhere near.
//!
//! The plane is cut into strips, once across and once down, and each strip
//! holds one bit per box that touches it. What is near a box touches one of its
//! strips each way.

use simlin_diagram::common::Rect;

/// Strips each way, and how wide one is. What lies past the outermost strips is
/// held by them, so a box may be anywhere.
const STRIPS: usize = 64;
const WIDTH: f64 = 72.0;

#[derive(Clone)]
pub(crate) struct Near {
    /// Words of one strip's bits.
    words: usize,
    /// Where the first strip of each axis starts.
    origin: (f64, f64),
    /// Every strip's bits, across and down.
    xs: Vec<u64>,
    ys: Vec<u64>,
    /// The first and last strip each box touches: across, then down.
    spans: Vec<[u8; 4]>,
}

impl Near {
    pub(crate) fn new(boxes: &[Rect]) -> Near {
        let least = |of: fn(&Rect) -> f64| boxes.iter().map(of).fold(f64::INFINITY, f64::min);
        let most = |of: fn(&Rect) -> f64| boxes.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
        let middle = |a: f64, b: f64| if a <= b { (a + b) / 2.0 } else { 0.0 };
        let half = STRIPS as f64 * WIDTH / 2.0;
        let words = boxes.len().div_ceil(64);
        let mut near = Near {
            words,
            origin: (
                middle(least(|r| r.left), most(|r| r.right)) - half,
                middle(least(|r| r.top), most(|r| r.bottom)) - half,
            ),
            xs: vec![0; STRIPS * words],
            ys: vec![0; STRIPS * words],
            spans: vec![[0; 4]; boxes.len()],
        };
        for (i, b) in boxes.iter().enumerate() {
            let span = near.span(b, 0.0);
            near.spans[i] = span;
            near.mark(i, span, true);
        }
        near
    }

    #[inline]
    fn span(&self, r: &Rect, reach: f64) -> [u8; 4] {
        // A cast to an unsigned integer saturates, at zero below.
        let strip = |v: f64, from: f64| ((v - from) / WIDTH).min(STRIPS as f64 - 1.0) as u8;
        [
            strip(r.left - reach, self.origin.0),
            strip(r.right + reach, self.origin.0),
            strip(r.top - reach, self.origin.1),
            strip(r.bottom + reach, self.origin.1),
        ]
    }

    fn mark(&mut self, i: usize, span: [u8; 4], on: bool) {
        let (word, bit) = (i / 64, 1u64 << (i % 64));
        let words = self.words;
        for (bits, from, to) in [
            (&mut self.xs, span[0], span[1]),
            (&mut self.ys, span[2], span[3]),
        ] {
            for strip in from as usize..=to as usize {
                let at = &mut bits[strip * words + word];
                *at = if on { *at | bit } else { *at & !bit };
            }
        }
    }

    /// Box `i` is now `r`.
    #[inline]
    pub(crate) fn set(&mut self, i: usize, r: &Rect) {
        let span = self.span(r, 0.0);
        if span != self.spans[i] {
            self.mark(i, self.spans[i], false);
            self.mark(i, span, true);
            self.spans[i] = span;
        }
    }

    /// Call `visit` with every box that may come within `reach` of `r`, in
    /// order.
    #[inline]
    pub(crate) fn each(&self, r: &Rect, reach: f64, mut visit: impl FnMut(usize)) {
        let [left, right, top, bottom] = self.span(r, reach);
        for word in 0..self.words {
            let any = |bits: &[u64], from: u8, to: u8| {
                (from as usize..=to as usize)
                    .fold(0, |sum, strip| sum | bits[strip * self.words + word])
            };
            let mut bits = any(&self.xs, left, right) & any(&self.ys, top, bottom);
            while bits != 0 {
                visit(word * 64 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::{RngExt, SeedableRng};

    use super::*;
    use crate::scene::within;

    /// Nothing near is missed and nothing is named twice, however boxes move:
    /// small ones and ones across the whole plane, inside the strips and far
    /// past them, for more boxes than one word holds.
    #[test]
    fn everything_near_is_found_once() {
        let mut rng = StdRng::seed_from_u64(3);
        let mut random = |far: f64| {
            let (x, y) = (
                rng.random_range(-far..far).round(),
                rng.random_range(-far..far).round(),
            );
            let long = if rng.random_range(0..8) == 0 {
                3_000.0
            } else {
                120.0
            };
            Rect {
                left: x,
                right: x + rng.random_range(0.0..long),
                top: y,
                bottom: y + rng.random_range(0.0..long),
            }
        };
        for n in [0, 1, 63, 64, 65, 200] {
            let mut boxes: Vec<Rect> = (0..n).map(|_| random(900.0)).collect();
            let mut near = Near::new(&boxes);
            for step in 0..400 {
                let far = if step % 5 == 0 { 9_000.0 } else { 1_500.0 };
                if n > 0 {
                    let i = step % n;
                    boxes[i] = random(far);
                    near.set(i, &boxes[i]);
                }
                let ask = random(far);
                for reach in [0.0, 22.0] {
                    let mut found = Vec::new();
                    near.each(&ask, reach, |i| found.push(i));
                    assert!(found.windows(2).all(|w| w[0] < w[1]), "{found:?}");
                    for (i, b) in boxes.iter().enumerate() {
                        if within(&ask, b, reach) {
                            assert!(found.contains(&i), "{b:?} is near {ask:?}");
                        }
                    }
                }
            }
        }
    }

    /// And most of what is far is not.
    #[test]
    fn little_that_is_far_is_found() {
        let boxes: Vec<Rect> = (0..400)
            .map(|k| {
                let (x, y) = ((k % 20) as f64 * 100.0, (k / 20) as f64 * 100.0);
                Rect {
                    left: x,
                    right: x + 60.0,
                    top: y,
                    bottom: y + 30.0,
                }
            })
            .collect();
        let near = Near::new(&boxes);
        let mut found = 0;
        near.each(&boxes[210], 22.0, |_| found += 1);
        assert!(found <= 16, "{found} of 400");
    }
}
