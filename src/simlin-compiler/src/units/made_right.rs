// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Random models whose units are right by how they are made: each equation is
//! put together to have the units that its variable is to have.
//!
//! So nothing is to be said of one, whichever of its variables do not say their
//! units; and when one of them says other units, that has to be found there.
//! Nothing here asks the check what an expression's units are.

use crate::check_units;
use crate::tests::text;
use crate::tests::written_out::Random;

/// Exponents of a metre, a kilogram, money and a day.
type Unit = [i32; 4];
const BASE: [&str; 4] = ["m", "kg", "usd", "day"];
const DAY: Unit = [0, 0, 0, 1];
const NONE: Unit = [0; 4];

fn times(a: Unit, b: Unit, n: i32) -> Unit {
    std::array::from_fn(|i| a[i] + n * b[i])
}

fn show(unit: Unit) -> String {
    let one = |(name, n): (&str, i32)| format!("{name}^{n}");
    let powers = BASE.into_iter().zip(unit).filter(|p| p.1 != 0).map(one);
    let powers: Vec<String> = powers.collect();
    if powers.is_empty() {
        "dmnl".to_string()
    } else {
        powers.join("*")
    }
}

struct Variable {
    name: String,
    unit: Unit,
    /// What comes before its units in its line.
    line: String,
    /// Whether its equation is no more than a number.
    is_number: bool,
    says: bool,
}

struct Maker {
    random: Random,
    variables: Vec<Variable>,
}

impl Maker {
    /// A unit that no more than two things are in.
    fn unit(&mut self) -> Unit {
        let mut unit = NONE;
        for _ in 0..2 {
            unit[self.random.below(4)] = self.random.below(3) as i32 - 1;
        }
        unit
    }

    fn add(&mut self, name: String, unit: Unit, line: String, is_number: bool) {
        self.variables.push(Variable {
            name,
            unit,
            line,
            is_number,
            says: true,
        });
    }

    /// The name of a variable with these units: one there is, or a new number.
    fn leaf(&mut self, unit: Unit) -> String {
        let is_value = |name: &str| !name.starts_with("arr") && !name.starts_with("tab");
        let is_it = |v: &&Variable| v.unit == unit && is_value(&v.name);
        let some: Vec<String> = self
            .variables
            .iter()
            .filter(is_it)
            .map(|v| v.name.clone())
            .collect();
        if !some.is_empty() && self.random.below(3) > 0 {
            return some[self.random.below(some.len())].clone();
        }
        let name = format!("n{}", self.variables.len());
        self.add(name.clone(), unit, format!("{name} = 3"), true);
        name
    }

    /// The name of a new array with these units.
    fn array(&mut self, unit: Unit, depth: usize) -> String {
        let equation = self.of(unit, depth - 1);
        let name = format!("arr{}", self.variables.len());
        let line = format!("{name}[D] = {equation} * D");
        self.add(name.clone(), unit, line, false);
        name
    }

    /// An expression that has these units, and is no number.
    fn of(&mut self, unit: Unit, depth: usize) -> String {
        if depth == 0 {
            return self.leaf(unit);
        }
        let kind = self.random.below(39);
        let mut one = |unit| self.of(unit, depth - 1);
        match kind {
            0 => format!("({} + {})", one(unit), one(unit)),
            1 => format!("({} - {})", one(unit), one(unit)),
            2 => format!("MAX({}, 0)", one(unit)),
            3 => format!("MIN({}, {})", one(unit), one(unit)),
            4 | 5 => {
                let by = self.unit();
                let (a, b) = (
                    self.of(by, depth - 1),
                    self.of(times(unit, by, -1), depth - 1),
                );
                format!("({a} * {b})")
            }
            6 | 7 => {
                let by = self.unit();
                let (a, b) = (
                    self.of(times(unit, by, 1), depth - 1),
                    self.of(by, depth - 1),
                );
                format!("({a} / {b})")
            }
            8 => {
                let of = self.unit();
                let (a, b) = (self.of(of, depth - 1), self.of(of, depth - 1));
                let (then, otherwise) = (self.of(unit, depth - 1), self.of(unit, depth - 1));
                format!("(IF {a} > {b} THEN {then} ELSE {otherwise})")
            }
            9 => format!("(2.5 * {})", one(unit)),
            10 => format!("(-{})", one(unit)),
            11 => format!("ABS({} + 1)", one(unit)),
            12 => format!("SQRT({})", one(times(NONE, unit, 2))),
            13 if unit.iter().all(|n| n % 2 == 0) => format!("(({})^2)", one(unit.map(|n| n / 2))),
            14 => format!(
                "(({})^1.5 / {})",
                one(times(NONE, unit, 2)),
                one(times(NONE, unit, 2))
            ),
            15 => format!("PREVIOUS({}, {})", one(unit), one(unit)),
            16 => format!("INIT({})", one(unit)),
            17 => format!("SMTH1({}, {})", one(unit), one(DAY)),
            18 => format!("DELAY3({}, {}, {})", one(unit), one(DAY), one(unit)),
            19 => format!("({} * TREND({}, 3, 0) * TIME)", one(unit), one(unit)),
            20 => format!("SAFEDIV({} * {}, {}, 0)", one(unit), one(DAY), one(DAY)),
            21 => {
                let by = self.unit();
                let a = self.of(unit, depth - 1);
                let (b, c) = (
                    self.of(times(unit, by, -1), depth - 1),
                    self.of(by, depth - 1),
                );
                format!("mix({a}, {b}, {c})")
            }
            22 => format!("SUM({}[*])", self.array(unit, depth)),
            23 => format!("DELAY({}, {})", one(unit), one(DAY)),
            // `D` has two elements.
            25 if unit.iter().all(|n| n % 2 == 0) => {
                format!("PROD({}[*])", self.array(unit.map(|n| n / 2), depth))
            }
            24 => format!("({} + STEP(2, 3))", one(unit)),
            26 => format!("REM({}, {})", one(unit), one(unit)),
            27 => format!("QUANTUM({}, {})", one(unit), one(unit)),
            28 => format!("({} MOD 3)", one(unit)),
            29 => {
                let of = self.unit();
                let at = self.of(of, depth - 1);
                let (low, high) = (self.of(unit, depth - 1), self.of(unit, depth - 1));
                format!("SSHAPE({at}, {low}, {high})")
            }
            30 => {
                let of = self.unit();
                let at = self.of(of, depth - 1);
                let name = format!("tab{}", self.variables.len());
                let line = format!("table {name} = (0,1) (1,2)");
                self.add(name.clone(), unit, line, true);
                format!("LOOKUP({name}, {at})")
            }
            31 => {
                let of = self.unit();
                let (by, array) = (self.array(of, depth), self.array(unit, depth));
                format!("VECTOR SELECT({by}[*], {array}[*], 0, 0, 0)")
            }
            32 => format!("({} + RAMP(1, 2) + PULSE(1, 2))", one(unit)),
            33 => format!("MEAN({}, {}, 1)", one(unit), one(unit)),
            34 => {
                let array = self.array(unit, depth);
                format!("(MAX({array}[*]) + MEAN({array}[*]) - STDDEV({array}[*]))")
            }
            35 => {
                // Each element by an equation of its own, and one read by where
                // it is.
                let (a, b) = (self.of(unit, depth - 1), self.of(unit, depth - 1));
                let name = format!("arr{}", self.variables.len());
                self.add(name.clone(), unit, format!("{name}[p] = {a}"), false);
                // What the units are is said with the first element.
                self.add(name.clone(), unit, format!("{name}[q] = 1 * {b}"), true);
                format!("{name}[INT(TIME)]")
            }
            // One branch of these is never taken.
            36 => format!("(IF 1 THEN {} ELSE {})", one(unit), one(unit)),
            37 => format!("(IF 1 > 2 THEN {} ELSE {})", one(unit), one(unit)),
            38 => format!("DELAYN({}, {}, 2, {})", one(unit), one(DAY), one(unit)),
            _ if unit == DAY => "(TIME - INITIAL_TIME)".to_string(),
            _ => self.leaf(unit),
        }
    }

    /// A conveyor of these units, with what flows out of it and leaks from it: what
    /// flows out has no equation, and a leak's is the fraction that leaks.
    fn conveyor(&mut self, i: usize, unit: Unit) -> String {
        let rate = times(unit, DAY, -1);
        let is_exponential = self.random.below(2) == 0;
        let fraction = if is_exponential {
            times(NONE, DAY, -1)
        } else {
            NONE
        };
        let (own, other) = (self.of(fraction, 1), self.leaf(fraction));
        let mut line = format!(
            "conveyor x{i} = y{i} + f{i} - o{i} - l{i}! - k{i}!({other}) | len {}",
            self.of(DAY, 1)
        );
        if is_exponential {
            line += " | exponential";
        }
        for (option, unit) in [("capacity", unit), ("limit", rate)] {
            if self.random.below(2) == 0 {
                line += &format!(" | {option} {}", self.of(unit, 1));
            }
        }
        for option in ["sample", "arrest"] {
            if self.random.below(3) == 0 {
                let of = self.unit();
                line += &format!(" | {option} {} > {}", self.of(of, 1), self.of(of, 1));
            }
        }
        // Last, since an option that waits for a flow may go round in a circle.
        self.add(format!("o{i}"), rate, format!("o{i} = 0"), true);
        self.add(format!("l{i}"), rate, format!("l{i} = 1 * {own}"), true);
        // Nothing reads the equation of a leak that says its fraction.
        self.add(format!("k{i}"), rate, format!("k{i} = {other}"), true);
        line
    }

    fn new(seed: u64) -> Maker {
        let mut m = Maker {
            random: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            variables: Vec::new(),
        };
        for i in 0..6 {
            let unit = m.unit();
            let equation = m.of(unit, 2);
            if i % 3 == 2 {
                // Before what flows in, which a capacity cannot wait for.
                let is_conveyor = m.random.below(2) == 0;
                let conveyor = is_conveyor.then(|| m.conveyor(i, unit));
                let flow = m.of(times(unit, DAY, -1), 1);
                let line = format!("f{i} = 1 * {flow}");
                m.add(format!("f{i}"), times(unit, DAY, -1), line, false);
                m.add(
                    format!("y{i}"),
                    unit,
                    format!("y{i} = 1 * {equation}"),
                    false,
                );
                let stock = format!("stock x{i} = y{i} + f{i}");
                let line = conveyor.unwrap_or(stock);
                m.add(format!("x{i}"), unit, line, false);
            } else {
                m.add(
                    format!("x{i}"),
                    unit,
                    format!("x{i} = 1 * {equation}"),
                    false,
                );
            }
        }
        m
    }

    fn text(&self) -> String {
        let mut text = String::from("clock day\ndim D = p q\n");
        for v in &self.variables {
            text += &v.line;
            if v.says {
                text += &format!(" ~ {}", show(v.unit));
            }
            text += "\n";
        }
        text + "model mix(a, b, c) = mix
            a = 0
            b = 0
            c = 0
            mix = a + part ~ a
            part = b * c ~ b*c"
    }
}

/// The model of a seed, right and with one variable wrong.
fn hold(seed: u64) {
    let mut m = Maker::new(seed);
    let said = |m: &Maker| -> Vec<(String, String)> {
        let found = check_units(&text::read(&m.text()).0).into_iter();
        found
            .map(|f| (f.variable.unwrap_or_default(), f.message))
            .collect()
    };
    let compiled = crate::compile(&text::read(&m.text()).0);
    assert!(compiled.is_ok(), "seed {seed}: {compiled:?}\n{}", m.text());
    assert_eq!(said(&m), [], "seed {seed}\n{}", m.text());

    // One that says other units, where all say some. A number may have any.
    let whole: Vec<usize> = (0..m.variables.len())
        .filter(|&i| !m.variables[i].is_number)
        .collect();
    let i = whole[m.random.below(whole.len())];
    let unit = m.variables[i].unit;
    let by = m.random.below(4);
    m.variables[i].unit[by] += 5;
    let (name, found) = (m.variables[i].name.clone(), said(&m));
    let of_it = found.iter().find(|f| f.0 == name);
    let text = m.text();
    assert!(
        of_it.is_some(),
        "seed {seed}: not {name} in {found:?}\n{text}"
    );
    let line = |name: &str| -> String {
        let all = m.variables.iter().filter(|v| v.name == name);
        all.map(|v| &v.line[..]).collect()
    };
    for (other, what) in &found {
        let is_near = *other == name || line(other).contains(&name) || line(&name).contains(other);
        assert!(
            is_near,
            "seed {seed}: {name} is wrong, not {other}: {what}\n{text}"
        );
    }
    m.variables[i].unit = unit;

    // Whichever of them say nothing.
    for of in [2, 5, 20] {
        for v in &mut m.variables {
            v.says = m.random.below(of) == 0;
        }
        assert_eq!(said(&m), [], "seed {seed}, 1 in {of}\n{}", m.text());
    }
}

#[test]
fn what_is_right_is_not_told_of_and_what_is_wrong_is_found() {
    (1..=200).for_each(hold);
}

#[test]
#[ignore = "thousands of models; run under the gates profile"]
fn what_is_right_is_never_told_of_and_what_is_wrong_is_always_found() {
    (1..=50_000).for_each(hold);
}
