// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Lookup tables: the graphical functions of a model.

use crate::arithmetic::approx_eq;

/// How a table is read between its points and past its ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// On the line between two points, and level past the ends.
    Interpolate,
    /// On the line between two points, and on along the last one past the ends.
    Extrapolate,
    /// The next point's value.
    Forward,
    /// The last point's value.
    Backward,
}

/// A lookup table: the points of a graphical function, in ascending order of
/// `x`.
///
/// Two neighbours with one `x` are a step there. That XMILE's "ascending" (1.0
/// section 4.1.3) allows them is unverified.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub mode: Mode,
}

/// The first point at or above `at`, searching outward from `hint`: a table is
/// mostly read at a value that creeps, so the answer is usually what it was
/// last or the one beside it.
#[inline(always)]
fn at_or_above(x: &[f64], at: f64, hint: &mut u32) -> usize {
    let h = *hint as usize;
    if h > 0 && h + 1 < x.len() && x[h - 1] < at {
        if x[h] >= at {
            return h;
        }
        if x[h + 1] >= at {
            *hint = h as u32 + 1;
            return h + 1;
        }
    }
    let i = x.partition_point(|&v| v < at);
    *hint = i as u32;
    i
}

/// Where to read a table at `at`, which is level past its ends: the point there or
/// before it, and whether that has the value, as one at `at` and one at an end
/// do. Otherwise it is on the line from there to the next.
///
/// It is made a part of what calls it: a model like World3 is mostly lookups, and
/// takes a tenth longer to run where each is a call.
#[inline(always)]
pub fn between(x: &[f64], at: f64, hint: &mut u32) -> (usize, bool) {
    let last = x.len() - 1;
    if at < x[0] {
        return (0, true);
    }
    if at > x[last] {
        return (last, true);
    }
    let i = at_or_above(x, at, hint);
    if i == 0 {
        // What is not a number is at no point.
        (0, !at.is_nan())
    } else if approx_eq(x[i], at) {
        (i, true)
    } else {
        (i - 1, false)
    }
}

/// On the line from `inner` through `end`, past `end`. It is level where the
/// two share an `x`, which makes no line, and where they share a `y`: past the
/// end by infinity, the slope of 0 would give what is not a number.
fn past_end(end: (f64, f64), inner: (f64, f64), at: f64) -> f64 {
    let (dx, dy) = (end.0 - inner.0, end.1 - inner.1);
    if dx == 0.0 || dy == 0.0 {
        end.1
    } else {
        end.1 + (at - end.0) * (dy / dx)
    }
}

impl Table {
    /// The table of an element that has none: there is nothing in it to find.
    pub(crate) fn none() -> Table {
        Table {
            x: Vec::new(),
            y: Vec::new(),
            mode: Mode::Interpolate,
        }
    }

    /// What is wrong with it, if it cannot be looked up in.
    pub(crate) fn fault(&self) -> Option<String> {
        if self.x.len() != self.y.len() {
            return Some(format!(
                "the graphical function has {} x values and {} y values",
                self.x.len(),
                self.y.len()
            ));
        }
        if let Some(x) = self.x.iter().find(|x| !x.is_finite()) {
            return Some(format!("the graphical function has an x value that is {x}"));
        }
        let down = self.x.windows(2).find(|pair| pair[1] < pair[0])?;
        Some(format!(
            "the graphical function's x values are not in ascending order: {} comes after {}",
            down[1], down[0]
        ))
    }

    /// The mean of x up to `to`, the values at each saying how much there is of it.
    /// isee's page on `LOOKUPMEAN` has it "the expected value of X", by the area
    /// under the curve:
    /// <https://www.iseesystems.com/resources/help/v3/Content/08-Reference/07-Builtins/Graphical_builtins.htm>
    pub(crate) fn mean(&self, to: f64) -> f64 {
        let (mut area, mut moment) = (0.0, 0.0);
        let pairs = self.x.windows(2).zip(self.y.windows(2));
        for (x, y) in pairs.filter(|(x, _)| x[0] < to) {
            let (h, a) = (x[1].min(to) - x[0], y[0]);
            let b = match self.mode {
                Mode::Backward => a,
                Mode::Forward => y[1],
                Mode::Interpolate | Mode::Extrapolate => a + (y[1] - a) * h / (x[1] - x[0]),
            };
            area += h * (a + b) / 2.0;
            moment += x[0] * h * (a + b) / 2.0 + h * h * (a + 2.0 * b) / 6.0;
        }
        moment / area
    }

    /// The value at `at`. `hint` is where the last search ended, for the next
    /// one.
    #[inline(always)]
    pub(crate) fn at(&self, mode: Mode, at: f64, hint: &mut u32) -> f64 {
        let (x, y) = (&self.x[..], &self.y[..self.x.len()]);
        let point = |i: usize| (x[i], y[i]);
        let last = x.len().wrapping_sub(1);
        if x.is_empty() || at.is_nan() {
            return f64::NAN;
        }
        if mode == Mode::Interpolate {
            return self.on_line(at, hint);
        }
        if at < x[0] {
            return if mode == Mode::Extrapolate && last > 0 {
                past_end(point(0), point(1), at)
            } else {
                y[0]
            };
        }
        if at > x[last] {
            return if mode == Mode::Extrapolate && last > 0 {
                past_end(point(last), point(last - 1), at)
            } else {
                y[last]
            };
        }
        match mode {
            Mode::Backward => y[x.partition_point(|&v| v <= at) - 1],
            Mode::Forward => y[at_or_above(x, at, hint)],
            Mode::Interpolate | Mode::Extrapolate => self.on_line(at, hint),
        }
    }

    #[inline(always)]
    fn on_line(&self, at: f64, hint: &mut u32) -> f64 {
        let (i, is_there) = between(&self.x, at, hint);
        if is_there {
            self.y[i]
        } else {
            (at - self.x[i]) * self.slope(i) + self.y[i]
        }
    }

    /// How fast it rises from a point to the next.
    pub(crate) fn slope(&self, i: usize) -> f64 {
        (self.y[i + 1] - self.y[i]) / (self.x[i + 1] - self.x[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(points: &[(f64, f64)]) -> Table {
        Table {
            x: points.iter().map(|p| p.0).collect(),
            y: points.iter().map(|p| p.1).collect(),
            mode: Mode::Interpolate,
        }
    }

    #[test]
    fn each_mode_between_the_points_and_past_the_ends() {
        let t = table(&[(0.0, 1.0), (2.0, 5.0), (4.0, 5.0), (5.0, 3.0)]);
        let at = |mode, x| t.at(mode, x, &mut 0);
        for (mode, want) in [
            (Mode::Interpolate, [1.0, 1.0, 3.0, 5.0, 4.0, 3.0, 3.0]),
            (Mode::Extrapolate, [-1.0, 1.0, 3.0, 5.0, 4.0, 3.0, 1.0]),
            (Mode::Forward, [1.0, 1.0, 5.0, 5.0, 3.0, 3.0, 3.0]),
            (Mode::Backward, [1.0, 1.0, 1.0, 5.0, 5.0, 3.0, 3.0]),
        ] {
            assert_eq!(
                [-1.0, 0.0, 1.0, 2.0, 4.5, 5.0, 6.0].map(|x| at(mode, x)),
                want,
                "{mode:?}"
            );
            assert!(at(mode, f64::NAN).is_nan());
        }
    }

    #[test]
    fn a_step_and_a_lone_point() {
        let step = table(&[(0.0, 1.0), (1.0, 2.0), (1.0, 7.0), (2.0, 7.0)]);
        let at = |mode, x| step.at(mode, x, &mut 0);
        assert_eq!(
            [
                at(Mode::Interpolate, 1.0),
                at(Mode::Forward, 1.0),
                at(Mode::Backward, 1.0)
            ],
            [2.0, 2.0, 7.0]
        );
        assert_eq!(at(Mode::Interpolate, 1.5), 7.0);
        let one = table(&[(3.0, 9.0)]);
        for mode in [
            Mode::Interpolate,
            Mode::Extrapolate,
            Mode::Forward,
            Mode::Backward,
        ] {
            assert_eq!([0.0, 3.0, 8.0].map(|x| one.at(mode, x, &mut 0)), [9.0; 3]);
        }
        // Two points with one x at an end make no line to go on along, and a
        // level line is level for ever.
        let edge = table(&[(0.0, 1.0), (0.0, 2.0), (1.0, 2.0)]);
        assert_eq!(
            [-1.0, f64::INFINITY].map(|x| edge.at(Mode::Extrapolate, x, &mut 0)),
            [1.0, 2.0]
        );
        assert!(Table::none().at(Mode::Interpolate, 0.0, &mut 0).is_nan());
    }

    /// Wherever the last search ended, the answer is the same.
    #[test]
    fn a_hint_changes_nothing() {
        let t = table(
            &(0..9)
                .map(|i| (f64::from(i), f64::from(i * i)))
                .collect::<Vec<_>>(),
        );
        for mode in [Mode::Interpolate, Mode::Forward] {
            for hint in 0..9 {
                for x in (0..33).map(|i| f64::from(i) / 4.0) {
                    assert_eq!(
                        t.at(mode, x, &mut { hint }),
                        t.at(mode, x, &mut 0),
                        "{x} from {hint}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_wrong_with_a_table() {
        assert_eq!(table(&[(0.0, 1.0), (0.0, 2.0)]).fault(), None);
        assert_eq!(Table::none().fault(), None);
        let says = |t: Table, what: &str| {
            assert!(
                t.fault().is_some_and(|f| f.contains(what)),
                "{:?}",
                t.fault()
            )
        };
        says(
            table(&[(2.0, 0.0), (1.0, 1.0)]),
            "not in ascending order: 1 comes after 2",
        );
        says(
            table(&[(0.0, 0.0), (f64::NAN, 1.0)]),
            "an x value that is NaN",
        );
        says(
            table(&[(0.0, 0.0), (f64::INFINITY, 1.0)]),
            "an x value that is inf",
        );
        says(
            Table {
                x: vec![1.0, 2.0],
                y: vec![1.0],
                mode: Mode::Interpolate,
            },
            "2 x values and 1 y values",
        );
    }
}
