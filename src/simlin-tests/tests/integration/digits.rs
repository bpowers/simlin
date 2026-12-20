// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Lines of words and numbers that are written down and held to later, on any machine.
//!
//! A number is written with the digits that hold: seven, or as many as are the same
//! however the last bit of the maths library goes, and it is held to those. A `~`
//! after it says that there are fewer than seven, so `0.0369~` is right to a unit in its
//! last digit, and `0e-15~` is nothing, but for a rounding that comes to 1e-15 at most.

use std::fmt::Write as _;

/// What comes before a number in a line that is not yet written.
const NUMBER: char = '\u{1}';
/// What comes before the four numbers of a series, which are the end of their line.
const SERIES: char = '\u{2}';

/// How many digits are written at most.
const DIGITS: i32 = 7;

/// How far the values of a number can be apart, of a unit in its last digit. They are
/// from a few ways that the last bit could go, and there are others.
const APART: f64 = 0.1;

/// A number, for a line.
pub fn number(v: f64) -> String {
    format!("{NUMBER}{:016x}", v.to_bits())
}

/// A series, for the end of a line: its value at the start, at a third and at the end
/// of a run, and its mean, or what it is where those are one number.
pub fn in_short(series: impl ExactSizeIterator<Item = f64> + Clone) -> String {
    let rows = series.len();
    let at = |k: usize| series.clone().nth(k).expect("a run has a row");
    let finite = series.clone().filter(|v| v.is_finite());
    let (sum, n) = finite.fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
    let mean = sum / f64::from(n.max(1));
    let first = at(0);
    let is_one = series.clone().all(|v| v.to_bits() == first.to_bits());
    let of = [
        first,
        at(rows / 3),
        at(rows - 1),
        if is_one { first } else { mean },
    ];
    let mut out = String::from(SERIES);
    for v in of {
        let _ = write!(out, "{:016x}", v.to_bits());
    }
    out
}

/// What a line is made of.
enum Part<'a> {
    Words(&'a str),
    Number(f64),
    Series([f64; 4]),
}

fn parts(line: &str) -> Vec<Part<'_>> {
    let read = |hex: &str| f64::from_bits(u64::from_str_radix(hex, 16).expect("a number"));
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find([NUMBER, SERIES]) {
        out.push(Part::Words(&rest[..at]));
        let (mark, after) = rest[at..].split_at(1);
        if mark.starts_with(NUMBER) {
            out.push(Part::Number(read(&after[..16])));
            rest = &after[16..];
        } else {
            out.push(Part::Series(
                [0, 1, 2, 3].map(|k| read(&after[k * 16..][..16])),
            ));
            rest = &after[64..];
        }
    }
    out.push(Part::Words(rest));
    out
}

/// The power of ten of a number's first digit.
fn magnitude(v: f64) -> i32 {
    let text = format!("{:e}", v.abs());
    let (_, power) = text.split_once('e').expect("it is written so");
    power.parse().expect("a power")
}

/// A number with all its seven digits.
fn whole(v: f64) -> String {
    let v: f64 = format!("{v:.*e}", DIGITS as usize - 1)
        .parse()
        .expect("a number");
    if v == 0.0 || !v.is_finite() || (1e-4..1e9).contains(&v.abs()) {
        format!("{}", v + 0.0)
    } else {
        format!("{v:e}")
    }
}

/// A number that came out as these values, the first of them the usual one, with the
/// digits that hold; nothing if it is a number in some of them alone.
fn written(values: &[f64]) -> Option<String> {
    let usual = values[0];
    let is_same = |v: &f64| *v == usual || v.is_nan() && usual.is_nan();
    if values.iter().all(is_same) {
        return Some(whole(usual));
    }
    if values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let far = values
        .iter()
        .fold(0.0, |far, v| f64::max(far, (v - usual).abs()));
    let mut unit = magnitude(far / APART) + 1;
    if usual != 0.0 {
        let last = magnitude(usual) + 1 - DIGITS;
        if unit <= last {
            return Some(whole(usual));
        }
        unit = unit.max(last);
    }
    let digits = magnitude(usual) - unit;
    let text = format!("{usual:.*e}", digits.max(0) as usize);
    // Rounded up it can have a digit more.
    let is_none = digits < 0 && (usual / 10f64.powi(unit)).round() == 0.0;
    Some(match digits {
        _ if usual == 0.0 || is_none => format!("0e{unit}~"),
        ..0 => format!("{}e{unit}~", usual.signum()),
        _ => text + "~",
    })
}

/// Whether a value is the number that was written.
fn holds(written: &str, v: f64) -> bool {
    let (text, has_fewer) = match written.strip_suffix('~') {
        Some(text) => (text, true),
        None => (written, false),
    };
    let Ok(was) = text.parse::<f64>() else {
        return false;
    };
    if !was.is_finite() || was == 0.0 && !has_fewer {
        return was == v || was.is_nan() && v.is_nan();
    }
    let unit = if has_fewer {
        let (digits, power) = text.split_once('e').unwrap_or((text, "0"));
        let decimals = digits.split_once('.').map_or(0, |d| d.1.len() as i32);
        power.parse::<i32>().unwrap_or(0) - decimals
    } else {
        magnitude(was) + 1 - DIGITS
    };
    (v - was).abs() <= 10f64.powi(unit) * (1.0 + 1e-6)
}

/// The four numbers of a series, or the one that all of them are.
fn of_series(texts: [String; 4]) -> String {
    if texts.iter().all(|t| *t == texts[0]) {
        return texts[0].clone();
    }
    let [first, third, last, mean] = texts;
    format!("{first} {third} {last} mean {mean}")
}

/// A line as a person reads it, given how it came out with the last bit of the maths
/// library going one way and another; nothing if its words turn on that.
pub fn write(lines: &[&str]) -> Option<String> {
    let all: Vec<Vec<Part>> = lines.iter().map(|l| parts(l)).collect();
    if all.iter().any(|p| p.len() != all[0].len()) {
        return None;
    }
    let mut out = String::new();
    for (k, part) in all[0].iter().enumerate() {
        match part {
            Part::Words(words) => {
                let is_so = |p: &Vec<Part>| matches!(p[k], Part::Words(w) if w == *words);
                if !all.iter().all(is_so) {
                    return None;
                }
                out += words;
            }
            Part::Number(_) => {
                let one = |p: &Vec<Part>| match p[k] {
                    Part::Number(v) => Some(v),
                    _ => None,
                };
                out += &written(&all.iter().map(one).collect::<Option<Vec<f64>>>()?)?;
            }
            Part::Series(_) => {
                let of = |i: usize| {
                    let one = |p: &Vec<Part>| match p[k] {
                        Part::Series(s) => Some(s[i]),
                        _ => None,
                    };
                    written(&all.iter().map(one).collect::<Option<Vec<f64>>>()?)
                };
                out += &of_series([of(0)?, of(1)?, of(2)?, of(3)?]);
            }
        }
    }
    Some(out)
}

/// Whether a line is the one that was written.
pub fn is_same(was: &str, now: &str) -> bool {
    let mut rest = was;
    for part in parts(now) {
        let end = rest.find([' ', ',', ':', ')']).unwrap_or(rest.len());
        let (is_so, after) = match part {
            Part::Words(words) => match rest.strip_prefix(words) {
                Some(after) => (true, after),
                None => (false, rest),
            },
            Part::Number(v) => (holds(&rest[..end], v), &rest[end..]),
            Part::Series(s) => {
                let numbers: Vec<&str> = rest.split(' ').filter(|w| *w != "mean").collect();
                let of = |k: usize| numbers.get(if numbers.len() == 1 { 0 } else { k });
                let all = s
                    .iter()
                    .enumerate()
                    .all(|(k, v)| of(k).is_some_and(|w| holds(w, *v)));
                (all && [1, 4].contains(&numbers.len()), "")
            }
        };
        if !is_so {
            return false;
        }
        rest = after;
    }
    rest.is_empty()
}

#[test]
fn a_number_is_written_with_the_digits_that_hold() {
    let bit = f64::EPSILON;
    for (values, text) in [
        (&[0.123456789][..], "0.1234568"),
        (&[0.5, 0.5 + bit], "0.5"),
        (&[2e9, 2e9], "2e9"),
        (&[-3.0, -3.0], "-3"),
        (&[f64::NAN, f64::NAN], "NaN"),
        // Apart by 2e-6, so to 1e-4.
        (&[0.123456789, 0.123458789], "1.235e-1~"),
        (&[-0.123456789, -0.123458789], "-1.235e-1~"),
        (&[123456.0, 123556.0], "1.2e5~"),
        // By as much as it is itself, or more.
        (&[1.0, 1.09], "1e0~"),
        (&[1.0, 2.0], "0e2~"),
        (&[7.0, 7.5], "1e1~"),
        (&[-7.0, -7.5], "-1e1~"),
        (&[3e-17, -5e-17], "0e-15~"),
        (&[0.0, 5e-17], "0e-15~"),
    ] {
        let lines: Vec<String> = values.iter().map(|v| number(*v)).collect();
        let lines: Vec<&str> = lines.iter().map(|l| &l[..]).collect();
        assert_eq!(write(&lines).as_deref(), Some(text), "{values:?}");
        for v in values {
            assert!(is_same(text, &number(*v)), "{v} is {text}");
        }
    }
    // One that is a number on some machines only.
    let [a, b] = [1.0, f64::NAN].map(number);
    assert_eq!(write(&[&a, &b]), None);
}

#[test]
fn a_number_that_is_another_does_not_hold() {
    for (was, is, is_not) in [
        ("0.1234568", 0.12345675, 0.1234571),
        ("0.5", 0.5000001, 0.500001),
        ("0", 0.0, 1e-300),
        ("0", -0.0, -1e-300),
        ("1.235e-1~", 0.1235999, 0.1237),
        ("1e0~", 1.9, -0.1),
        ("0e-15~", -1e-15, 2e-15),
        ("-3", -3.0, 3.0),
        ("NaN", f64::NAN, 0.0),
        ("inf", f64::INFINITY, f64::NEG_INFINITY),
        ("inf", f64::INFINITY, 1e300),
        ("7", 7.0, f64::NAN),
    ] {
        assert!(is_same(was, &number(is)), "{is} is {was}");
        assert!(!is_same(was, &number(is_not)), "{is_not} is not {was}");
    }
}

#[test]
fn a_line_is_held_word_by_word_and_number_by_number() {
    let line = |share: f64, score: f64, way: &str| {
        format!("b1 share {} score {}: {way}", number(share), number(score))
    };
    let was = write(&[&line(0.25, -1e38, "a > b")]).unwrap();
    assert_eq!(was, "b1 share 0.25 score -1e38: a > b");
    assert!(is_same(&was, &line(0.25, -1e38, "a > b")));
    // However large another number of it is.
    assert!(!is_same(&was, &line(0.75, -1e38, "a > b")));
    assert!(!is_same(&was, &line(0.25, 1e38, "a > b")));
    assert!(!is_same(&was, &line(0.25, -1e38, "a > b > c")));
    assert!(!is_same(&was, &line(0.25, -1e38, "a >")));
    assert_eq!(
        write(&[&line(0.25, 1.0, "a > b"), &line(0.25, 1.0, "b > a")]),
        None
    );

    let series = |of: &[f64]| format!("x {}", in_short(of.iter().copied()));
    let rises = write(&[&series(&[1.0, 2.0, 6.0])]).unwrap();
    assert_eq!(rises, "x 1 2 6 mean 3");
    assert!(is_same(&rises, &series(&[1.0, 2.0, 6.0])));
    for other in [[1.0, 2.0, 6.1], [1.0, 2.1, 6.0], [1.0, 1.0, 1.0]] {
        assert!(!is_same(&rises, &series(&other)));
    }
    // One that only rounding moves is one number, here and where it stays the same.
    let [still, moves] = [[0.3, 0.3, 0.3], [0.3, 0.1 + 0.2, 0.3]].map(|s| series(&s));
    for (a, b) in [(&still, &moves), (&moves, &still)] {
        let was = write(&[a, b]).unwrap();
        assert_eq!(was, "x 0.3");
        assert!(is_same(&was, a) && is_same(&was, b));
    }
    assert!(!is_same("x 0.3", &series(&[0.3, 0.3, 0.4])));
}
