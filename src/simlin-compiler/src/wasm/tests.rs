// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What there is to hold where nothing runs WebAssembly: what is made of a model,
//! and what is kept when it is edited. That the code gives what the interpreter does
//! is `src/engine/tests/generated.test.ts`, which runs it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::*;
use crate::compiled::compile;
use crate::finding::Limits;
use crate::run::{Method, Specs};
use crate::tests::many_conveyors::Maker;
use crate::tests::{compile as compile_text, in_loops, in_parts, text, written_out};

/// A host that does what a module would by the interpreter, as far as it is told how
/// many instructions the part has, and counts how often it is called.
#[derive(Debug)]
struct Interpreter(u32, Arc<AtomicU32>);

impl Call for Interpreter {
    fn call(&self, lent: &mut Lent) {
        lent.interpret(0, self.0);
        self.1.fetch_add(1, Relaxed);
    }
}

fn compiled(model: &str) -> Arc<Compiled> {
    Arc::new(compile(&text::read(model).0).unwrap())
}

/// The code of a model, and how many modules had to be made for it.
fn made(compiled: &Arc<Compiled>, before: Option<&Generated>) -> (Generated, usize) {
    let mut unmade = Unmade::new(compiled, before);
    let mut count = 0;
    while unmade.next().is_some() {
        unmade.made(Box::new(Interpreter(0, Arc::default())));
        count += 1;
    }
    (unmade.finish().unwrap(), count)
}

fn bytes(code: &Generated) -> usize {
    code.parts.iter().map(|part| part.module.bytes.len()).sum()
}

/// Some equations that read each other, for a few parts.
fn chain(change: &dyn Fn(usize) -> Option<&'static str>) -> String {
    let mut model = "stock s = 1 + e999\nrate = 0.1\ne0 = s * rate\n".to_string();
    for i in 1..1000 {
        let usual = format!("MAX(e{} - rate, s) / (e{} + {i})", i - 1, i / 2);
        let equation = change(i).map_or(usual, |own| own.replace("before", &format!("e{}", i - 1)));
        model += &format!("e{i} = {equation}\n");
    }
    model
}

/// Makes the code of each model that runs, as it is and with its arrays gone through and
/// taken apart, and says how many there were. What the reader takes instructions to be it
/// asserts as it goes: that nothing is written after it was read, above all.
fn read(models: impl Iterator<Item = String>) -> usize {
    let mut count = 0;
    for model in models {
        for limits in [Limits::default(), in_loops(), in_parts()] {
            if let Ok((compiled, _)) = compile_text(&model, limits) {
                made(&compiled, None);
                count += 1;
            }
        }
    }
    count
}

#[test]
fn instructions_are_what_they_are_read_as() {
    let mut models: Vec<String> = (1..=100).map(written_out::arrays).collect();
    for reducer in ["SUM", "MEAN", "MIN", "MAX", "PROD", "STDDEV"] {
        let head = "dim D = 3\ndim E = 4\nx[D] = D * TIME\nw[E] = E + TIME\n";
        let all = format!("{reducer}(x[*] * w[*])");
        models.push(format!("{head}y = {all}\nz = 2 + {all} / 3 + {all}"));
        models.push(format!("{head}y[D] = {reducer}(x[D] * w[*]) + D"));
    }
    models.extend((1..=50).map(|seed| Maker::model(seed, false, true)));
    let count = read(models.into_iter());
    assert!(count > 300, "{count}");
}

#[test]
#[ignore = "thousands of models; run under the gates profile"]
fn many_instructions_are_what_they_are_read_as() {
    let around_conveyors = (1..=5000).map(|seed| Maker::model(seed, false, true));
    let count = read(
        (1..=20_000)
            .map(written_out::arrays)
            .chain(around_conveyors),
    );
    assert!(count > 40_000, "{count}");
}

#[test]
fn an_edit_leaves_the_modules_of_other_equations() {
    let first = compiled(&chain(&|_| None));
    let (code, all) = made(&first, None);
    assert!(all > 6, "{all} modules");
    assert!(code.is_of(&first));

    // Another number is the same code.
    let model = chain(&|_| None);
    let other = compiled(&model.replace("rate = 0.1", "rate = 0.2"));
    assert!(code.is_of(&other));

    // One equation is one module, though it takes more instructions than it did, has
    // a new number in it and shares a value with another; or two, where the next ends
    // elsewhere for it.
    for own in ["before * 3", "(before - rate) * 7.25 + s / 11 - before * s"] {
        let edited = compiled(&chain(&|i| (i == 490).then_some(own)));
        assert!(!code.is_of(&edited));
        let (_, new) = made(&edited, Some(&code));
        assert!((1..=2).contains(&new), "{own}: {new} of {all} are new");
    }

    // The same after a table is another, which no instruction says.
    let table = |points: &str| compiled(&format!("table t = {points}\nx = LOOKUP(t, TIME)"));
    let before = table("(0,1) (2,5)");
    let (code, _) = made(&before, None);
    assert!(code.is_of(&before));
    for other in ["(0,1) (2,6)", "(0,1) (3,5)", "(0,1) (2,5) (3,5)"] {
        assert!(!code.is_of(&table(other)), "{other}");
    }

    // 0 and -0 are equal, and what is divided by them is not.
    let zero = table("(0,0) (2,5)");
    let (code, _) = made(&zero, None);
    assert!(code.is_of(&zero) && !code.is_of(&table("(0,-0) (2,5)")));
}

/// A value is worked out once in a module, however many want it: one that is worked out
/// for each has the right numbers and any size.
#[test]
fn a_shared_value_is_worked_out_once() {
    let size = |model: &str| bytes(&made(&compiled(model), None).0);
    // Each is a part of the next, and what is found of it is wanted twice there.
    let nested = |depth: usize| {
        let mut equation = "TIME / 3".to_string();
        for _ in 0..depth {
            equation = format!("LOOKUP(t, {equation})");
        }
        size(&format!("table t = (0,0) (1,2) (3,1)\nx = {equation}"))
    };
    let (few, many) = (nested(6), nested(12));
    assert!(many < 3 * few, "{few} and {many} bytes");

    // Something of all of an array that each of its elements wants, in one arm or the
    // other.
    let size = size(
        "dim D = 50\nx[D] = D * TIME\n\
         y[D] = IF x[D] > 9 THEN SQRT(SUM(x[*]) + D) / 3 / 5 / 7 ELSE EXP(D - MAX(x[*])) / 9 / 5",
    );
    assert!(size < 50 * 200, "{size} bytes");
}

/// What was measured (`src/engine/bench/pays.mjs`), of models that people made and of
/// equations that are each four instructions with an element.
#[test]
fn code_pays_where_it_was_measured_to() {
    let [world3, clearn, thousand] = [766.0, 13_626.0, 8.0 * 1000.0];
    for (size, times, does) in [
        (world3, 401.0, false),
        (world3, 3200.0, true),
        (clearn, 400.0, false),
        (clearn, 1001.0, true),
        (thousand, 200.0, false),
        (thousand, 1000.0, true),
        // What is large needs more steps, and not fewer: at 40 each run took three times
        // as long as by the interpreter, forty times over.
        (50.0 * thousand, 40.0, false),
        (50.0 * thousand, 800.0, false),
        (50.0 * thousand, 8000.0, true),
    ] {
        assert_eq!(
            pays(size, times),
            does,
            "{size} instructions, {times} times"
        );
    }
}

#[test]
fn code_is_made_for_a_run_that_is_long_enough() {
    let small = compiled("stock s = 1 + f\nf = s * 0.1\ng = f / 3");
    let run = |stop: f64, method| {
        let specs = Specs {
            start: 0.0,
            stop,
            dt: 1.0,
            save: stop,
            method,
        };
        Run::new(small.clone(), specs).unwrap()
    };
    assert!(!is_worth_it(&run(100_000.0, Method::Euler)));
    assert!(is_worth_it(&run(1_000_000.0, Method::Euler)));
    // It works its values out five times for each step.
    assert!(is_worth_it(&run(100_000.0 * 5.0, Method::RungeKutta4)));
    // What is left is what counts.
    let mut run = run(1_000_000.0, Method::Euler);
    run.to_step(900_000.0).unwrap();
    assert!(!is_worth_it(&run));

    // The interpreter does what is large as fast.
    let large = compiled("dim D = 1000\nx[D] = D * TIME\ny[D] = x[D] / 3 + SUM(x[*])");
    let run = Run::new(large, run.specs().clone()).unwrap();
    assert!(!is_worth_it(&run));
}

/// What a selection does is a number of the model like any other, and code is made for
/// what it is. A run that is given another is for the interpreter.
#[test]
fn code_is_not_for_a_run_with_another_action() {
    let model = "dim D = a b c\nw[D] = D - 1\nx[D] = D * TIME\nhow = 0\n\
        y = VECTOR SELECT(w[*], x[*], 0, how, 0)";
    let all = compiled(model);
    let (values, calls) = (all.values(), Arc::new(AtomicU32::new(0)));
    let place = |name: &str| values.iter().find(|v| v.0 == name).unwrap().1;
    let mut unmade = Unmade::new(&all, None);
    while unmade.next().is_some() {
        let count = all.program().step.len() as u32;
        unmade.made(Box::new(Interpreter(count, calls.clone())));
    }
    let code = Arc::new(unmade.finish().unwrap());
    let run = |how: Option<f64>| {
        let mut run = Run::new(all.clone(), text::read(model).1).unwrap();
        run.work_out_by(code.clone());
        if let Some(how) = how {
            assert!(run.set(place("how"), how));
        }
        run.to_end().unwrap();
        run.series(place("y")).collect::<Vec<f64>>()
    };
    // 1 and 2 times 2 and 3 times the time.
    assert_eq!(run(None), [0.0, 8.0, 16.0]);
    assert!(calls.swap(0, Relaxed) > 0);
    assert_eq!(run(Some(3.0)), [0.0, 6.0, 12.0]);
    assert_eq!(calls.load(Relaxed), 0);

    // A model that says another has code of its own.
    let edited = compiled(&model.replace("how = 0", "how = 3"));
    assert!(code.is_of(&all) && !code.is_of(&edited));
    let (of_edited, new) = made(&edited, Some(&code));
    assert!(new == 1 && of_edited.is_of(&edited) && !of_edited.is_of(&all));
}

#[test]
fn the_range_of_what_is_equal_ends_where_equality_does() {
    for n in [
        0.0,
        -0.0,
        1.0,
        -1.0,
        2020.0,
        1e-300,
        -1e300,
        0.1,
        5e-324,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let [least, most] = [false, true].map(|up| write::furthest(n, up));
        assert!(least <= n && n <= most && approx_eq(n, least) && approx_eq(n, most));
        assert!(least == f64::NEG_INFINITY || !approx_eq(n, least.next_down()));
        assert!(most == f64::INFINITY || !approx_eq(n, most.next_up()));
    }
}
