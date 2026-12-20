// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The register machine: runs a list of instructions over one memory of
//! numbers.

mod allocate;

use std::cell::Cell;
use std::ops::Range;

use crate::arithmetic::{binary, from_library, pulse, ramp, sshape, truthy, unary};
use crate::belt::{self, Belts, Shape};
use crate::ir::{ArrayFunction, Binary, Reducer, Ternary};
use crate::program::{A, B, C, Code, Instruction, NAN_AT, NOWHERE};
use crate::table::Table;

/// What the instructions of a program read beside its memory.
pub struct Shared<'a> {
    pub places: &'a [u32],
    pub tables: &'a [Table],
    pub shapes: &'a [Shape],
}

/// What a run keeps beside its memory.
#[derive(Clone, Default, Debug)]
pub struct Kept {
    /// Where the last search of each lookup ended.
    pub hints: Vec<u32>,
    /// For each element of a fixed delay, the values it has taken in and not
    /// yet given back, and where the next goes.
    pub delays: Vec<(Vec<f64>, usize)>,
    pub belts: Belts,
}

/// Memory whose numbers can be read and written through any number of
/// references: what an instruction reads may be where it writes.
pub type Memory = [Cell<f64>];

#[inline(always)]
fn run_of(m: &Memory, at: u32, n: usize) -> &Memory {
    &m[at as usize..at as usize + n]
}

/// Lists every two-operand operation for a macro.
macro_rules! binaries {
    ($then:ident $($arg:tt)*) => {
        $then! { $($arg)* Add Sub Mul Div Lt Le Gt Ge Eq Ne And Or Max Min Pow Mod Quantum Rem }
    };
}
macro_rules! numbers {
    ($name:ident $first:literal $($op:ident)*) => {
        #[allow(non_upper_case_globals)]
        mod $name {
            use super::Binary;
            $(pub const $op: u8 = $first + Binary::$op as u8;)*
        }
    };
}
// What to do is one number, so that running an instruction takes one jump: the
// operation and which of its operands are arrays are told apart at once.
binaries!(numbers one 0);
binaries!(numbers array_array 20);
binaries!(numbers array_value 40);
binaries!(numbers value_array 60);
const OTHER: u8 = 80;
const COPY: u8 = 81;
const PICK: u8 = 82;
const SKIP_ZERO: u8 = 83;
const JUMP: u8 = 84;

/// The number the machine goes by for an instruction over `n` elements.
pub fn dispatch(code: Code, n: u32) -> u8 {
    match code {
        Code::ArrayArray(op) | Code::ArrayValue(op) | Code::ValueArray(op) if n == 1 => op as u8,
        Code::ArrayArray(op) => 20 + op as u8,
        Code::ArrayValue(op) => 40 + op as u8,
        Code::ValueArray(op) => 60 + op as u8,
        Code::Copy | Code::Fill if n == 1 => COPY,
        Code::Ternary(Ternary::Pick) if n == 1 => PICK,
        Code::SkipZero => SKIP_ZERO,
        Code::Jump => JUMP,
        _ => OTHER,
    }
}

pub fn run(code: &[Instruction], memory: &mut [f64], shared: &Shared, kept: &mut Kept) {
    let m = Cell::from_mut(memory).as_slice_of_cells();
    run_part(code, 0..code.len(), m, shared, kept);
}

/// Runs some of the instructions, which jump to none that is not among them.
pub fn run_part(
    code: &[Instruction],
    part: Range<usize>,
    m: &Memory,
    shared: &Shared,
    kept: &mut Kept,
) {
    let code = &code[..part.end];
    let mut at = part.start;
    while at < code.len() {
        let i = &code[at];
        at += 1;
        let get = |p: u32| m[p as usize].get();
        macro_rules! go {
            ($($op:ident)*) => {
                match i.op {
                    $(one::$op => m[i.d as usize].set(binary(Binary::$op, get(i.a), get(i.b))),)*
                    COPY => m[i.d as usize].set(get(i.a)),
                    PICK => m[i.d as usize].set(if get(i.a) != 0.0 { get(i.b) } else { get(i.c) }),
                    SKIP_ZERO => if get(i.a) == 0.0 { at = i.d as usize },
                    JUMP => at = i.d as usize,
                    $(array_array::$op => zip::<true, true>(m, i, |a, b| binary(Binary::$op, a, b)),)*
                    $(array_value::$op => zip::<true, false>(m, i, |a, b| binary(Binary::$op, a, b)),)*
                    $(value_array::$op => zip::<false, true>(m, i, |a, b| binary(Binary::$op, a, b)),)*
                    _ => other(i, m, &mut at, shared, kept),
                }
            };
        }
        binaries!(go);
    }
}

/// `d[i] = f(a[i], b[i])`, an operand that is not an array being the same for
/// all. Four at a time are read before any is written, so the loop needs no
/// proof that `d` is apart from the rest.
#[inline(always)]
fn zip<const A_ARRAY: bool, const B_ARRAY: bool>(
    m: &Memory,
    i: &Instruction,
    f: impl Fn(f64, f64) -> f64,
) {
    let n = i.n as usize;
    let d = run_of(m, i.d, n);
    let a = run_of(m, i.a, if A_ARRAY { n } else { 1 });
    let b = run_of(m, i.b, if B_ARRAY { n } else { 1 });
    let (a0, b0) = (a[0].get(), b[0].get());
    let four = |x: &Memory| -> [f64; 4] { std::array::from_fn(|j| x[j].get()) };
    let mut k = 0;
    while k + 4 <= n {
        let x = if A_ARRAY { four(&a[k..k + 4]) } else { [a0; 4] };
        let y = if B_ARRAY { four(&b[k..k + 4]) } else { [b0; 4] };
        let r: [f64; 4] = std::array::from_fn(|j| f(x[j], y[j]));
        d[k..k + 4].iter().zip(r).for_each(|(d, r)| d.set(r));
        k += 4;
    }
    while k < n {
        d[k].set(f(
            if A_ARRAY { a[k].get() } else { a0 },
            if B_ARRAY { b[k].get() } else { b0 },
        ));
        k += 1;
    }
}

/// Everything that has no number of its own.
#[inline(never)]
fn other(i: &Instruction, m: &Memory, at: &mut usize, shared: &Shared, kept: &mut Kept) {
    let n = i.n as usize;
    let d = |k: usize| &m[i.d as usize + k];
    let get = |from: u32, k: usize| m[from as usize + k].get();
    match i.code {
        Code::ArrayArray(_)
        | Code::ArrayValue(_)
        | Code::ValueArray(_)
        | Code::SkipZero
        | Code::Jump => {
            unreachable!("it has a number of its own")
        }
        Code::Copy => (0..n).for_each(|k| d(k).set(get(i.a, k))),
        Code::Fill => {
            let v = get(i.a, 0);
            run_of(m, i.d, n).iter().for_each(|d| d.set(v));
        }
        Code::Gather => {
            let from = &shared.places[i.b as usize..][..n];
            run_of(m, i.d, n)
                .iter()
                .zip(from)
                .for_each(|(d, &p)| d.set(m[p as usize].get()));
        }
        Code::Window => {
            let d = run_of(m, i.d, n);
            let from = &shared.places[i.b as usize..];
            let by = shared.places[i.c as usize + get(i.a, 0) as usize];
            if by == NOWHERE {
                d.iter().for_each(|d| d.set(f64::NAN));
            } else if i.lanes == 1 {
                d.iter()
                    .zip(run_of(m, from[0] + by, n))
                    .for_each(|(d, x)| d.set(x.get()));
            } else {
                d.iter().zip(from).for_each(|(d, &p)| {
                    d.set(if p == NAN_AT {
                        f64::NAN
                    } else {
                        get(p + by, 0)
                    })
                });
            }
        }
        Code::Again => {
            let next = d(0).get() + 1.0;
            d(0).set(next);
            if next < f64::from(i.c) {
                *at -= i.b as usize;
            }
        }
        Code::Scatter => {
            let to = &shared.places[i.b as usize..][..n];
            run_of(m, i.a, n)
                .iter()
                .zip(to)
                .for_each(|(a, &p)| m[p as usize].set(a.get()));
        }
        Code::Place => {
            for k in 0..n {
                let v = get(i.a, if i.lanes != 0 { k } else { 0 }).floor();
                let there = v >= 1.0 && v <= f64::from(i.c);
                d(k).set(if there {
                    d(k).get() + (v - 1.0) * f64::from(i.b)
                } else {
                    f64::NAN
                });
            }
        }
        Code::Fetch => {
            for k in 0..n {
                let at = get(i.a, k);
                d(k).set(if at.is_nan() {
                    at
                } else {
                    get(i.b, at as usize)
                });
            }
        }
        Code::Unary(op) => (0..n).for_each(|k| d(k).set(unary(op, get(i.a, k)))),
        Code::Ternary(op) => {
            let (time, dt) = (get(0, 0), get(1, 0));
            match op {
                Ternary::If => three(m, i, |c, t, f| if truthy(c) { t } else { f }),
                Ternary::Pick => three(m, i, |c, t, f| if c != 0.0 { t } else { f }),
                Ternary::SafeDiv => three(m, i, |a, b, c| if b != 0.0 { a / b } else { c }),
                Ternary::Step => three(m, i, |height, at, now| if now > at { height } else { 0.0 }),
                Ternary::Sshape => three(m, i, sshape),
                Ternary::Pulse => three(m, i, |a, b, c| pulse(time, dt, a, b, c)),
                Ternary::Ramp => three(m, i, |a, b, c| ramp(time, a, b, c)),
            }
        }
        Code::Reduce(reducer) => reduce(reducer, m, i),
        Code::Fold(reducer) => fold(reducer, m, i),
        Code::Lookup(mode) => {
            let which = &shared.places[i.b as usize..];
            for k in 0..n {
                let x = get(i.a, if i.lanes & A != 0 { k } else { 0 });
                let table = &shared.tables[which[if i.lanes & B != 0 { k } else { 0 }] as usize];
                d(k).set(table.at(
                    mode.unwrap_or(table.mode),
                    x,
                    &mut kept.hints[i.c as usize + k],
                ));
            }
        }
        Code::Skip => {
            if !truthy(get(i.a, 0)) {
                *at = i.d as usize;
            }
        }
        Code::Shift => shift(m, i, &mut kept.delays),
        Code::Belt(part) => belt::run(part, i, m, shared, &mut kept.belts),
        Code::Select => select(m, i, shared.places),
        Code::Array(f) => array(f, m, i, shared.places),
        Code::Advance => {
            let dt = get(1, 0);
            (0..n).for_each(|k| {
                d(k).set(get(i.a, k) + get(i.b, if i.lanes != 0 { k } else { 0 }) * dt)
            });
        }
    }
}

/// `d[i] = f(a[i], b[i], c[i])`, an operand that is not an array being the same
/// for all.
#[inline(always)]
fn three(m: &Memory, i: &Instruction, f: impl Fn(f64, f64, f64) -> f64) {
    let n = i.n as usize;
    let step = |lane: u8| if i.lanes & lane != 0 { 1 } else { 0 };
    let of = |p: u32, lane: u8| run_of(m, p, (n - 1) * step(lane) + 1);
    let (d, a, b, c) = (run_of(m, i.d, n), of(i.a, A), of(i.b, B), of(i.c, C));
    let (sa, sb, sc) = (step(A), step(B), step(C));
    for k in 0..n {
        d[k].set(f(a[k * sa].get(), b[k * sb].get(), c[k * sc].get()));
    }
}

/// What a reduction of nothing is, for one that goes on from there.
pub fn nothing(reducer: Reducer) -> f64 {
    match reducer {
        Reducer::Product => 1.0,
        Reducer::Max => f64::NEG_INFINITY,
        Reducer::Min => f64::INFINITY,
        Reducer::Sum | Reducer::Mean | Reducer::Stddev => 0.0,
    }
}

/// A reduction from `so_far` on. A mean's is its sum.
#[inline(always)]
fn combine(reducer: Reducer, so_far: f64, xs: impl Iterator<Item = f64>) -> f64 {
    match reducer {
        Reducer::Product => xs.fold(so_far, |s, x| s * x),
        Reducer::Max => xs.fold(so_far, |s, x| if x > s { x } else { s }),
        Reducer::Min => xs.fold(so_far, |s, x| if x < s { x } else { s }),
        Reducer::Sum | Reducer::Mean | Reducer::Stddev => xs.fold(so_far, |s, x| s + x),
    }
}

/// A part of a reduction, in the order that `reduce` goes.
fn fold(reducer: Reducer, m: &Memory, i: &Instruction) {
    let c = i.c as usize;
    if c == 1 && matches!(reducer, Reducer::Sum | Reducer::Mean) {
        return zip::<true, true>(m, &Instruction { b: i.d, ..*i }, |x, so_far| so_far + x);
    }
    for (k, d) in run_of(m, i.d, i.n as usize).iter().enumerate() {
        let xs = run_of(m, i.a + (k * c) as u32, c).iter().map(Cell::get);
        d.set(combine(reducer, d.get(), xs));
    }
}

fn reduce(reducer: Reducer, m: &Memory, i: &Instruction) {
    let c = i.c as usize;
    for (k, d) in run_of(m, i.d, i.n as usize).iter().enumerate() {
        let xs = run_of(m, i.a + (k * c) as u32, c).iter().map(Cell::get);
        d.set(reduced(reducer, xs));
    }
}

/// Some values as one.
#[inline(always)]
pub fn reduced(reducer: Reducer, xs: impl ExactSizeIterator<Item = f64> + Clone) -> f64 {
    let count = xs.len() as f64;
    let all = combine(reducer, nothing(reducer), xs.clone());
    match reducer {
        Reducer::Mean => all / count,
        Reducer::Stddev => {
            let mean = all / count;
            let squares = xs.fold(0.0, |s, x| s + (x - mean) * (x - mean));
            (squares / count).sqrt()
        }
        _ => all,
    }
}

/// What an action of a selection does with the values: how it combines them, and
/// whether each is weighed first by its selection. The rule is Vensim's, recovered
/// from its output in test/test-models/tests/vector_select: 0 to 4 combine
/// selection times value, and 6 to 10 the values alone. 5 raises the values to the
/// selection, and any other gives no number: they are no reduction.
pub fn action(action: f64) -> Option<(Reducer, bool)> {
    // A cast makes 0 of what is no number.
    let action = if action.is_nan() {
        -1
    } else {
        action.round() as i32
    };
    let reducer = match action {
        0 | 6 => Reducer::Sum,
        1 | 7 => Reducer::Product,
        2 | 8 => Reducer::Min,
        3 | 9 => Reducer::Max,
        4 | 10 => Reducer::Mean,
        _ => return None,
    };
    Some((reducer, action < 5))
}

/// Weighs values by a selection and combines them, as an action says.
fn select(m: &Memory, i: &Instruction, places: &[u32]) {
    let c = i.c as usize;
    let [selection, values, none, how] = places[i.b as usize..][..4] else {
        unreachable!("there are four")
    };
    for k in 0..i.n {
        let from = k * i.c;
        let pairs = run_of(m, selection + from, c)
            .iter()
            .zip(run_of(m, values + from, c));
        let picked: Vec<(f64, f64)> = pairs
            .map(|(s, x)| (s.get(), x.get()))
            .filter(|p| p.0 != 0.0)
            .collect();
        let how = m[(how + k) as usize].get();
        let found = match action(how) {
            _ if picked.is_empty() => m[(none + k) as usize].get(),
            Some((reducer, weighs)) => {
                let one = |&(s, x): &(f64, f64)| if weighs { s * x } else { x };
                reduced(reducer, picked.iter().map(one))
            }
            None if how.round() == 5.0 => picked
                .iter()
                .map(|&(s, x)| from_library(x.powf(s)))
                .product(),
            None => f64::NAN,
        };
        m[(i.d + k) as usize].set(found);
    }
}

/// Where some values are when they are in order, those that are not numbers last. Ones
/// that are equal keep their order; what Vensim does with them is unverified.
fn in_order(xs: &Memory, up: bool) -> Vec<usize> {
    let mut at: Vec<usize> = (0..xs.len()).collect();
    at.sort_by(|&a, &b| {
        let (a, b) = (xs[a].get(), xs[b].get());
        let order = if up {
            a.partial_cmp(&b)
        } else {
            b.partial_cmp(&a)
        };
        order.unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()))
    });
    at
}

/// An array function, once for each of `n` groups. `places[b..]` are its
/// arguments'. For a map they are where the places are that it counts from, its
/// offsets, and where the variable starts that it counts along, and how many
/// elements there are to count over: a variable of a function that is called
/// for each element has so many for each call.
fn array(function: ArrayFunction, m: &Memory, i: &Instruction, places: &[u32]) {
    let size = i.c as usize;
    let args = &places[i.b as usize..];
    for k in 0..i.n as usize {
        let d = run_of(m, i.d + (k * size) as u32, size);
        let group = |arg: u32, width: usize| run_of(m, arg + (k * width) as u32, width);
        let one = |arg: u32| m[arg as usize + k].get();
        match function {
            // A line with no number in it, as one that there is not, has no order.
            ArrayFunction::SortOrder | ArrayFunction::Rank
                if group(args[0], size).iter().all(|x| x.get().is_nan()) =>
            {
                d.iter().for_each(|d| d.set(f64::NAN));
            }
            ArrayFunction::SortOrder => {
                let up = one(args[1]).round() == 1.0;
                let order = in_order(group(args[0], size), up);
                order.iter().zip(d).for_each(|(&at, d)| d.set(at as f64));
            }
            ArrayFunction::Rank => {
                // Any direction above 0 is up (Vensim's documentation of VECTOR
                // RANK, as GH #1026 has it).
                let order = in_order(group(args[0], size), one(args[1]) > 0.0);
                order
                    .iter()
                    .enumerate()
                    .for_each(|(rank, &at)| d[at].set(rank as f64 + 1.0));
            }
            ArrayFunction::ElmMap => {
                // The places that offsets count from, and the elements they
                // stay among.
                let bases = &places[args[0] as usize + k * size..];
                let (start, len) = (args[2], args[3]);
                for ((d, offset), &base) in d.iter().zip(group(args[1], size)).zip(bases) {
                    let at = f64::from(base) + offset.get().round();
                    let there = base != NAN_AT && {
                        let first = f64::from(base - (base - start) % len);
                        at >= first && at < first + f64::from(len)
                    };
                    d.set(if there {
                        m[at as usize].get()
                    } else {
                        f64::NAN
                    });
                }
            }
            ArrayFunction::AllocateAvailable => {
                let profiles = group(args[1], 4 * size).chunks(4);
                let profiles: Vec<[f64; 4]> =
                    profiles.map(|p| [0, 1, 2, 3].map(|c| p[c].get())).collect();
                allocate::allocate(d, group(args[0], size), &profiles, one(args[2]));
            }
            ArrayFunction::AllocateByPriority => {
                let width = one(args[3]);
                let priorities = group(args[1], size).iter();
                let profiles: Vec<[f64; 4]> =
                    priorities.map(|p| [1.0, p.get(), width, 0.0]).collect();
                allocate::allocate(d, group(args[0], size), &profiles, one(args[4]));
            }
        }
    }
}

/// How many values a fixed delay of `time` holds in the run that `clock`, the
/// first of memory, is of: a whole number of steps, and no more than the run
/// has, since what goes in after that does not come out.
pub fn held([_, dt, start, stop]: [f64; 4], time: f64) -> f64 {
    (time / dt)
        .round()
        .max(1.0)
        .min(((stop - start) / dt).ceil() + 2.0)
}

/// Takes in a value for each element and gives back the one that went in the
/// delay time ago, `d` holding the first value until there is one. The delay is
/// what it was the first time.
fn shift(m: &Memory, i: &Instruction, delays: &mut [(Vec<f64>, usize)]) {
    let clock = [0, 1, 2, 3].map(|c| m[c].get());
    for k in 0..i.n as usize {
        let (held_back, at) = &mut delays[i.c as usize + k];
        let d = &m[i.d as usize + k];
        let (last, time) = (m[i.a as usize + k].get(), m[i.b as usize + k].get());
        if time.is_nan() {
            d.set(time);
            continue;
        }
        if held_back.is_empty() {
            held_back.resize(held(clock, time) as usize, last);
        }
        held_back[*at] = d.get();
        *at = (*at + 1) % held_back.len();
        d.set(held_back[*at]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one instruction on some numbers and gives those it wrote.
    fn one(mut memory: Vec<f64>, code: Code, i: [u32; 5], places: &[u32]) -> Vec<f64> {
        let [n, d, a, b, c] = i;
        let i = Instruction {
            code,
            op: dispatch(code, n),
            lanes: A | B | C,
            n,
            d,
            a,
            b,
            c,
        };
        run(
            &[i],
            &mut memory,
            &Shared {
                places,
                tables: &[],
                shapes: &[],
            },
            &mut Kept::default(),
        );
        memory
    }

    #[test]
    fn what_is_no_number_sorts_last() {
        // Enough of them that a sort by an order that is not one would notice.
        let xs: Vec<f64> = (0..200)
            .map(|i| {
                if i % 3 == 0 {
                    f64::NAN
                } else {
                    f64::from(i * 7 % 50)
                }
            })
            .collect();
        let cells: Vec<Cell<f64>> = xs.iter().map(|&x| Cell::new(x)).collect();
        for up in [true, false] {
            let sorted: Vec<f64> = in_order(&cells, up).iter().map(|&at| xs[at]).collect();
            let numbers = sorted.iter().take_while(|x| !x.is_nan()).count();
            assert!(numbers == 133 && sorted[numbers..].iter().all(|x| x.is_nan()));
            assert!(sorted[..numbers].is_sorted_by(|a, b| if up { a <= b } else { a >= b }));
        }
    }

    #[test]
    fn a_selection_is_combined_by_its_action() {
        // The selection, the values, the value for none, and the action.
        let of = |action: f64| {
            let memory = vec![2.0, 0.0, 1.0, 3.0, 5.0, 4.0, -1.0, action, 0.0];
            one(memory, Code::Select, [1, 8, 0, 0, 3], &[0, 3, 6, 7])[8]
        };
        let want = [10.0, 24.0, 4.0, 6.0, 5.0, 36.0, 7.0, 12.0, 3.0, 4.0, 3.5];
        assert_eq!(std::array::from_fn::<f64, 11, _>(|a| of(a as f64)), want);
        let none = one(
            vec![0.0, 0.0, 1.0, 1.0, -9.0, 0.0, 7.0],
            Code::Select,
            [1, 6, 0, 0, 2],
            &[0, 2, 4, 5],
        );
        assert_eq!(none[6], -9.0);
    }

    #[test]
    fn a_reduction_can_go_on_from_a_part() {
        let xs = [3.0, -1.0, 4.0, 1.5, -5.0, 9.0];
        for reducer in [Reducer::Sum, Reducer::Product, Reducer::Max, Reducer::Min] {
            let whole = one(
                [&[0.0][..], &xs].concat(),
                Code::Reduce(reducer),
                [1, 0, 1, 0, 6],
                &[],
            )[0];
            let mut m = [&[nothing(reducer)][..], &xs].concat();
            m = one(m, Code::Fold(reducer), [1, 0, 1, 0, 3], &[]);
            m = one(m, Code::Fold(reducer), [1, 0, 4, 0, 3], &[]);
            assert_eq!(m[0], whole, "{reducer:?}");
        }
    }
}
