// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Random models around one to three conveyors, each held to what the reader makes
//! of it ([`super::reader`], [`super::rides`]), which has the rules and nothing of
//! the crate. Whatever a model has, the two agree about all of it.
//!
//! Between them they have every option, up to three inflows and three leaks,
//! transit times that change, zones of leaks that meet, lists to start with, every way
//! to spread what comes on, conveyors that feed each other, also in a ring, and
//! equations that read places, flows and reductions. What they have too little of on
//! purpose is numbers that are the same by two ways of adding them up, for then either
//! is right.

use super::written_out::{Random, reads_the_same, values};
use super::*;

pub struct Maker {
    random: Random,
    /// Whether its loops will be asked for: then an equation can read what is on any
    /// conveyor, and nothing that they are not held to the definition of.
    for_loops: bool,
    /// Whether some take whole units.
    has_units: bool,
    dt: f64,
    text: String,
    /// What an equation can read that is known before it.
    known: Vec<String>,
    conveyors: Vec<Line>,
}

/// The line of a conveyor, while it is made.
struct Line {
    start: String,
    inflows: Vec<String>,
    outflows: Vec<String>,
    options: Vec<String>,
}

/// What an earlier conveyor lets go and nothing takes in yet.
struct Loose {
    name: String,
    is_leak: bool,
}

impl Maker {
    fn between(&mut self, low: f64, high: f64) -> f64 {
        let part = self.random.below(1_000_000) as f64 / 1e6;
        ((low + (high - low) * part) * 1e4).round() / 1e4
    }

    /// How far along a zone of a leak begins or ends: often where the middle of a place
    /// is, for some number of them.
    fn part_of_the_way(&mut self, low: f64, high: f64) -> f64 {
        let part = self
            .random
            .pick(&[0.125, 0.25, 0.3, 0.375, 0.5, 0.625, 0.7, 0.75]);
        if self.percent(50) && (low..=high).contains(&part) {
            part
        } else {
            self.between(low, high)
        }
    }

    fn percent(&mut self, n: usize) -> bool {
        self.random.below(100) < n
    }

    /// A number that may move about, by the time or by what something else is, and
    /// now and then is none for a while.
    fn wave(&mut self, low: f64, high: f64) -> String {
        let middle = self.between(low, high);
        let mut text = format!("({middle})");
        if self.percent(70) {
            let by = self.between(0.0, (high - low) / 2.0);
            let (often, from) = (self.between(0.2, 3.0), self.between(0.0, 6.0));
            text = format!("({middle} + {by} * SIN(TIME * {often} + {from}))");
        }
        if self.percent(if self.for_loops { 70 } else { 30 }) && !self.known.is_empty() {
            let other = self.random.below(self.known.len());
            let other = &self.known[other];
            text = format!("({text} * (0.5 + {other} / (50 + ABS({other}))))");
        }
        if self.percent(5) && !self.for_loops {
            let when = self.between(0.0, 10.0);
            text = format!("(IF ABS(TIME - {when}) < 1 THEN 0/0 ELSE {text})");
        }
        text
    }

    /// A variable, by its name.
    fn add(&mut self, name: String, equation: String) -> String {
        self.text += &format!("{name} = {equation}\n");
        name
    }

    /// The `k`th conveyor, which may take in what is loose and leaves more that is.
    fn conveyor(&mut self, k: usize, loose: &mut Vec<Loose>) {
        let mut line = Line {
            start: String::new(),
            inflows: Vec::new(),
            outflows: vec![format!("out{k}")],
            options: Vec::new(),
        };
        let mut inflows = Vec::new();
        for f in std::mem::take(loose) {
            if self.percent(60) {
                inflows.push((f.name, true, f.is_leak));
            } else {
                loose.push(f);
            }
        }
        let is_fed = !inflows.is_empty();
        for j in 0..1 + self.random.below(3) {
            let asked = self.wave(-5.0, 60.0);
            inflows.push((self.add(format!("in{k}_{j}"), asked), false, false));
        }
        // In any order: those of another conveyor are not always first.
        for i in (1..inflows.len()).rev() {
            let j = self.random.below(i + 1);
            inflows.swap(i, j);
        }
        for (j, (name, is_theirs, is_leak)) in inflows.into_iter().enumerate() {
            let ways = if is_theirs && is_leak { 8 } else { 6 };
            let put = match self.random.below(ways) {
                3 => "@even".to_string(),
                4 => "@content".to_string(),
                5 => {
                    let n = 1 + self.random.below(8);
                    let point = |i| {
                        let y = self.between(-0.3, 1.0);
                        format!("({},{y})", i as f64 / n as f64)
                    };
                    let points: Vec<String> = (0..=n).map(point).collect();
                    self.text += &format!("table t{k}_{j} = {}\n", points.join(" "));
                    format!("@t{k}_{j}")
                }
                6 | 7 => "@source".to_string(),
                _ => String::new(),
            };
            line.inflows.push(name + &put);
        }

        let is_exponential = self.percent(40);
        let slats = 1 + self.random.below(12);
        let time = |m: &mut Maker, slats: usize| {
            let over = if m.percent(30) {
                m.between(0.0, 0.4)
            } else {
                0.0
            };
            (slats as f64 + over) * m.dt
        };
        let first = time(self, slats);
        let mut length = first.to_string();
        let is_constant = self.percent(60);
        if !is_constant {
            let (when, other) = (self.between(0.0, 12.0), 1 + self.random.below(12));
            let other = time(self, other);
            let sways = if self.percent(40) { 2.0 * self.dt } else { 0.0 };
            length = format!(
                "MAX({}, (IF TIME > {when} THEN {other} ELSE {length}) + {sways} * SIN(TIME))",
                self.dt
            );
        }
        let mut length = (length, first);
        if !is_constant || self.percent(50) {
            length.0 = self.add(format!("len{k}"), length.0);
        }
        line.options.push(format!("len {}", length.0));
        // Where the last zone ended, for the next to begin there.
        let mut met = None;
        for j in 0..self.random.below(4) {
            // Some are to take more than all.
            let most = self.random.pick(&[0.5, 0.5, 0.5, 1.2]);
            let fraction = self.wave(0.0, most);
            let mut name = format!("leak{k}_{j}");
            let mut flow = format!("{name}!");
            if self.percent(50) {
                let part = self.add(format!("part{k}_{j}"), fraction);
                flow += &format!("({part})");
                self.add(name.clone(), "0".into());
            } else {
                name = self.add(name, fraction);
            }
            if self.percent(25) {
                flow += "!whole";
            }
            if self.percent(50) {
                let from = match met.filter(|_| self.percent(60)) {
                    Some(end) => end,
                    None => self.part_of_the_way(0.0, 0.95),
                };
                // One in some is too narrow for the middle of a place.
                let most = if self.percent(30) { from + 0.05 } else { 1.0 };
                let to = self.part_of_the_way(from, most);
                flow += &format!("!{from}..{to}");
                met = Some(to).filter(|to| *to < 0.95);
            }
            line.outflows.push(flow);
            loose.push(Loose {
                name,
                is_leak: true,
            });
        }
        // The one that is no leak has no place of its own among them.
        let at = self.random.below(line.outflows.len());
        line.outflows.swap(0, at);
        loose.push(Loose {
            name: format!("out{k}"),
            is_leak: false,
        });

        for (option, percent, low, high) in [
            ("capacity", 40, 5.0, 400.0),
            ("limit", 40, 1.0, 60.0),
            ("sample", 25, -1.0, 1.0),
            ("arrest", if is_fed { 0 } else { 25 }, -1.0, 0.4),
        ] {
            if self.percent(percent) {
                let of = if option == "capacity" && self.for_loops {
                    // What one starts with waits for this.
                    format!("{} + tank / 9", self.between(low, high))
                } else {
                    self.wave(low, high)
                };
                let of = self.add(format!("{option}{k}"), of);
                let holds = ["sample", "arrest"].contains(&option);
                let holds = if holds { " > 0" } else { "" };
                line.options.push(format!("{option} {of}{holds}"));
            }
        }
        for (option, is_so) in [
            ("exponential", is_exponential),
            ("discrete", self.percent(35) && self.has_units),
            ("ignore", self.percent(30)),
        ] {
            if is_so {
                line.options.push(option.into());
            }
        }
        // Whole numbers too, for what is counted in units.
        let some = |m: &mut Maker, most: f64| match m.random.below(4) {
            0 => 0.0,
            1 => m.between(0.0, most).round(),
            _ => m.between(0.0, most),
        };
        // A list is no longer than a number that is the time.
        let is_number = length.0.starts_with(|c: char| c.is_ascii_digit());
        let most = if is_number {
            (length.1 - 1e-9).ceil() as usize
        } else {
            5
        };
        line.start = if self.percent(30) && most > 1 && !self.for_loops {
            let all =
                (0..2 + self.random.below(most.min(5) - 1)).map(|_| some(self, 50.0).to_string());
            all.collect::<Vec<_>>().join(", ")
        } else {
            some(self, 300.0).to_string()
        };
        self.conveyors.push(line);
        if self.for_loops {
            return;
        }

        let belt = format!("belt{k}");
        for (j, of) in [
            "MEAN(B)",
            "MAX(B)",
            "MIN(B)",
            "STDDEV(B)",
            "SIZE(B)",
            "B[1]",
            "B[4]",
        ]
        .into_iter()
        .enumerate()
        {
            self.add(format!("read{k}_{j}"), of.replace('B', &belt));
        }
        self.known.push(belt);
        self.known.extend(loose.iter().map(|f| f.name.clone()));
    }

    /// The text of a model.
    pub fn model(seed: u64, for_loops: bool, has_units: bool) -> String {
        let mut m = Maker {
            random: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            for_loops,
            has_units,
            dt: 1.0,
            text: String::new(),
            known: Vec::new(),
            conveyors: Vec::new(),
        };
        (0..8).for_each(|_| _ = m.random.below(2));
        m.dt = m.random.pick(&[1.0, 0.5, 0.25, 0.125, 0.1, 1.0 / 3.0]);
        let first = m.wave(5.0, 60.0);
        let tank = m.add("flow".into(), first);
        m.text += &format!("stock tank = 20 + {tank}\n");
        m.known.push("tank".into());
        let mut loose = Vec::new();
        let count = 1 + m.random.below(3);
        if for_loops {
            m.known.extend((0..count).map(|k| format!("belt{k}")));
            m.known.push("store".into());
            m.text += "storing = out0 - store * 0.1\nstock store = 10 + storing\n";
        }
        for k in 0..count {
            m.conveyor(k, &mut loose);
        }
        // What the last one lets go comes round to the first.
        let is_arrested = m.conveyors[0]
            .options
            .iter()
            .any(|o| o.starts_with("arrest"));
        // What it brings on again itself takes up the room that it leaves, and what
        // rounding makes of that is no loop.
        if for_loops {
            loose.retain(|f| !f.name.starts_with("out0") && !f.name.starts_with("leak0"));
        }
        if m.percent(30) && !is_arrested && !loose.is_empty() {
            let by = m.random.below(loose.len());
            let put = if loose[by].is_leak { "@source" } else { "" };
            let put = if m.percent(50) { put } else { "" };
            m.conveyors[0]
                .inflows
                .push(format!("{}{put}", loose[by].name));
        }
        let last = m.random.pick(&[12.0, 25.0, 40.0]);
        let mut text = format!("run 0 to {} by {}\n{}", last * m.dt, m.dt, m.text);
        for (k, c) in m.conveyors.iter().enumerate() {
            let (ins, outs) = (c.inflows.join(" + "), c.outflows.join(" - "));
            let options = c.options.join(" | ");
            text += &format!(
                "conveyor belt{k} = {} + {ins} - {outs} | {options}\n",
                c.start
            );
        }
        text
    }
}

fn holds(seed: u64) {
    let text = Maker::model(seed, false, true);
    let ran = values(compile(&text, Limits::default()), (0, &[]));
    let ran = ran.unwrap_or_else(|f| panic!("seed {seed}: {f:?}\n{text}"));
    // A table is no value to compare.
    let is_table = |name: &str| text.contains(&format!("table {name} = "));
    let ran = ran.into_iter().filter(|v| !is_table(&v.0)).collect();
    // Some go round and round in what is put as what is there is, which makes more of
    // the last bit each time.
    if let Err(difference) = reads_the_same(&ran, &text, (0, &[]), 1e-6) {
        panic!("seed {seed}: {difference} by a reader of its own\n{text}");
    }
}

#[test]
fn conveyors_do_what_the_rules_say() {
    (1..=100).for_each(holds);
}

#[test]
#[ignore = "a hundred thousand models; run under the gates profile"]
fn many_conveyors_do_what_the_rules_say() {
    (1..=100_000).for_each(holds);
}
