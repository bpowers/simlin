// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Conveyors, by what is known of them from outside: the three real models that
//! have any, and random models held to what must be so of every conveyor and to
//! the bytecode VM, which has other rules in the few cases that [`Cause`] lists.
//!
//! What each rule is, and what it is from, is in simlin-compiler's `belt.rs` and
//! `lower/conveyor.rs`; `docs/design/conveyors.md` has them in prose.

use std::collections::{BTreeMap, BTreeSet};

use simlin_base::Results;
use simlin_base::common::Ident;
use simlin_base::datamodel::{self, Project};
use simlin_engine::simulation::Simulation;

use crate::recorded::{hold, in_short};

fn open(path: &str) -> Project {
    crate::corpus::open(path).unwrap_or_else(|| panic!("{path} opens"))
}

fn of_xmile(text: &str) -> Project {
    simlin_formats::open_xmile(&mut text.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn run(project: &Project) -> Result<Results, String> {
    let main = project.default_model().map_or("main", |m| &m.name);
    let simulation = Simulation::compile(project, main).map_err(|e| e.to_string())?;
    let mut run = simulation.run().map_err(|e| e.to_string())?;
    run.run_to_end().map_err(|e| e.to_string())?;
    Ok(run.into_results())
}

/// The same on the bytecode VM.
fn run_on_the_vm(project: &Project) -> Result<Results, String> {
    let main = project.default_model().map_or("main", |m| &m.name);
    let vm = simlin_engine::queue_compile::build_vm(project, main);
    let mut vm = vm.map_err(|e| e.to_string())?;
    vm.run_to_end().map_err(|e| e.to_string())?;
    Ok(vm.into_results())
}

fn series(results: &Results, name: &str) -> Vec<f64> {
    let at = results.offsets.get(&Ident::from_str_unchecked(name));
    let at = *at.unwrap_or_else(|| panic!("no value named {name}"));
    results.iter().map(|row| row[at]).collect()
}

/// Every name that is a variable's or one of its elements'.
fn elements(results: &Results, name: &str) -> Vec<String> {
    let of = |n: &str| {
        n == name
            || n.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('['))
    };
    let names = results.offsets.keys().map(|n| n.to_string());
    let mut names: Vec<String> = names.filter(|n| of(n)).collect();
    names.sort();
    names
}

/// The furthest that some values are from others, as a part of the largest.
fn apart(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let most = a.iter().chain(b).fold(1e-3, |m, v| f64::max(m, v.abs()));
    let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    off.fold(0.0, f64::max) / most
}

/// The run that is recorded beside it, all of its rows. The conveyor is in a macro,
/// all of what is on it leaks, and an equation reads the leak.
#[test]
fn depreciation_is_as_it_was_recorded() {
    let results = run(&open("test/conveyors/depreciate.stmx")).unwrap();
    let recorded = simlin_formats::load_csv("../../test/conveyors/depreciate.csv", b',').unwrap();
    for name in ["depreciated_amount", "new_capacity", "str", "dtime"] {
        assert_eq!(series(&results, name), series(&recorded, name), "{name}");
    }
    assert_eq!(series(&results, "depreciated_amount").len(), 31);
}

/// What an equation reads of one place on a conveyor, `belt[1]`, is nothing to say
/// anything of, for whoever lists what is wrong with a model (#948).
#[test]
fn a_model_that_reads_places_on_a_conveyor_has_nothing_wrong() {
    let project = open("test/conveyors/conveyor_containers.xmile");
    let told = simlin_engine::simulation::diagnostics(&project);
    assert!(told.is_empty(), "{told:?}");
    let results = run(&project).unwrap();
    let slats = ["exit_slat", "second_slat"].map(|name| series(&results, name));
    assert_eq!(
        slats.map(|of| of[..2].to_vec()),
        [[10.0, 10.0], [10.0, 10.0]]
    );
}

/// Everyone is in one of the stocks at every step, though four severities flow
/// through ten conveyors, and the two that are not arrayed take them all in.
#[test]
fn nobody_is_lost_between_severities() {
    let results = run(&open("test/conveyors/covid19_severity.stmx")).unwrap();
    let mut people = vec![0.0; results.step_count];
    for stock in [
        "uninfected_at_risk",
        "infected_not_contagious",
        "asymptomatic_contagious",
        "symptomatic_contagious",
        "symptomatic_not_contagious",
        "recovered",
        "tested_infected_not_contagious",
        "tested_asymptomatic_contagious",
        "tested_symptomatic_contagious",
        "tested_symptomatic_not_contagious",
        "cumulative_deaths",
    ] {
        let all = elements(&results, stock);
        assert!(all.len() == 1 || all.len() == 4, "{stock}: {all:?}");
        for name in all {
            let of = series(&results, &name).into_iter();
            people.iter_mut().zip(of).for_each(|(p, v)| *p += v);
        }
    }
    // One person arrives in the first step.
    assert_eq!(people[0], 1_000_000.0);
    let off = people[1..].iter().map(|p| (p - 1_000_001.0).abs());
    assert!(off.fold(0.0, f64::max) < 1e-8);
    let end = |name: &str| series(&results, name).pop().unwrap();
    assert!(end("cumulative_deaths") > 1000.0 && end("recovered") > 500_000.0);
}

/// Two conveyors in two modules, one with what enters it spread by a profile.
/// People are conserved in each, and what enters by the profile rides as long on
/// the mean as the model asks: 14 days, by its transit time of
/// `disease_duration / LOOKUPMEAN(profile, 1)`.
#[test]
fn a_profile_gives_the_illness_its_length() {
    let project = open("test/conveyors/sir_social_distancing_mixnot.stmx");
    let results = run(&project).unwrap();
    for model in ["not_mixing", "not_mixing_at_all", "perfect_mixing"] {
        let [s, i, r] = ["susceptible", "infected", "recovered"]
            .map(|stock| series(&results, &format!("{model}\u{b7}{stock}")));
        for k in 0..s.len() {
            assert!((s[k] + i[k] + r[k] - 1001.0).abs() < 1e-9, "{model} at {k}");
        }
        assert!(
            i.iter().fold(0.0, |m, v| f64::max(m, *v)) > 100.0,
            "{model}"
        );
    }
    // The area under what has recovered of one that fell ill alone would be the
    // mean; here the profile is asked for it, as the belt samples it.
    let transit = series(&results, "not_mixing\u{b7}transit_time")[0];
    let profile = project.models.iter().flat_map(|m| m.variables.iter());
    let profile = profile.filter_map(|v| match v {
        datamodel::Variable::Aux(a) if a.ident == "profile" => a.gf.clone(),
        _ => None,
    });
    let gf = profile.collect::<Vec<_>>().remove(0);
    let count = gf.y_points.len() as f64 - 1.0;
    let at = |x: f64| {
        let k = ((x * count) as usize).min(gf.y_points.len() - 2);
        let part = x * count - k as f64;
        gf.y_points[k] * (1.0 - part) + gf.y_points[k + 1] * part
    };
    let slats = (transit / 0.25).round();
    let weights = (0..slats as usize).map(|i| (i as f64 + 1.0, at((i as f64 + 0.5) / slats)));
    let (rides, all) = weights.fold((0.0, 0.0), |(m, a), (n, w)| (m + n * 0.25 * w, a + w));
    assert!((rides / all - 14.0).abs() < 0.13, "{}", rides / all);
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn chance(&mut self, p: f64) -> bool {
        self.part() < p
    }
    fn part(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 7) as usize % n
    }
    /// A number between two, of three decimals.
    fn between(&mut self, a: f64, b: f64) -> f64 {
        ((a + (b - a) * self.part()) * 1000.0).round() / 1000.0
    }
}

/// Why the two engines may differ, and which is right. isee's pages are those that
/// `belt.rs` cites.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cause {
    /// The leaks can take all that is on a slat. The VM has the leak of what is
    /// used up go on taking from whatever lands there next, or leaves 1e-14 that
    /// later material follows.
    EmptiedSlat,
    /// A linear leak on a part of a belt whose length changes. isee: where that is
    /// goes by "the transit time when the material entered"; the VM goes by the
    /// belt as it is.
    ZoneOfChangingBelt,
    /// A leak whose zone is too narrow for the middle of any slat, which the VM has
    /// leak nothing and say nothing.
    NarrowZone,
    /// A slat whose middle is where a leak's zone ends, which the VM has in it, and in
    /// the zone that begins there too: by isee's example a slat is in one of the two.
    EndOfAZone,
    /// A discrete belt, where parts add up to a whole unit but for their last bit: the
    /// VM waits for another step.
    PartsOfAUnit,
    /// More than the capacity to start with. isee: "the initial value will be
    /// decreased to match the capacity"; the VM lets nothing in until it is.
    MoreThanTheCapacity,
    /// An exponential leak's fraction above 1. isee: "numbers outside this range will
    /// be forced to the nearest endpoint"; the VM takes it for a rate.
    FractionAboveOne,
    /// A leak that is put where it was on another belt, where two slats are as
    /// near. Both mean the one nearer the exit; the VM lets rounding pick.
    Mirrored,
    /// Spread as what is there, on a belt that gets shorter with a linear leak.
    /// What is put past where material enters leaks the same in all, over another
    /// time; which is right nobody says.
    SpreadPastTheEntry,
    /// A discrete belt that starts with a total and has a linear leak: whether what
    /// is drawn together leaks as one or as what it was. Nobody says.
    DrawnTogether,
    /// A leak of whole units from an exponential belt, which the VM has as one of
    /// any amount.
    WholeUnitsOfAnExponential,
}

/// A random model around one to three conveyors, as XMILE.
struct Maker {
    random: Random,
    dt: f64,
    is_arrayed: bool,
    text: String,
    /// The stocks there are so far, which any equation may read.
    stocks: Vec<String>,
    conveyors: Vec<Belt>,
    causes: BTreeSet<Cause>,
}

/// What the checks have to know of a conveyor.
struct Belt {
    name: String,
    inflows: Vec<String>,
    outflows: Vec<String>,
    /// For each leak a variable that is its fraction.
    fractions: Vec<String>,
    is_exponential: bool,
    has_capacity: bool,
}

/// An inflow of a conveyor, while it is made.
struct Entering {
    name: String,
    is_leak: bool,
    is_from_another: bool,
}

const ELEMENTS: [&str; 3] = ["a", "b", "c"];

impl Maker {
    /// The equation of a variable, one text for all of it or one for each element.
    fn body(&mut self, of: impl Fn(&mut Random) -> String) -> String {
        if !self.is_arrayed {
            return format!("<eqn>{}</eqn>", of(&mut self.random));
        }
        let dimension = "<dimensions><dim name=\"d\"/></dimensions>";
        if self.random.chance(0.5) {
            return format!("{dimension}<eqn>{}</eqn>", of(&mut self.random));
        }
        let elements = ELEMENTS.map(|e| {
            let text = of(&mut self.random);
            format!("<element subscript=\"{e}\"><eqn>{text}</eqn></element>")
        });
        format!("{dimension}{}", elements.concat())
    }

    fn no_equation(&self) -> &'static str {
        if self.is_arrayed {
            "<dimensions><dim name=\"d\"/></dimensions>"
        } else {
            ""
        }
    }

    /// A number that moves about, now and then with a stock.
    fn wave(&mut self, low: f64, high: f64) -> String {
        let stock = (self.random.chance(0.3) && !self.stocks.is_empty())
            .then(|| self.stocks[self.random.below(self.stocks.len())].clone());
        self.body(|r| {
            let middle = r.between(low, high);
            let mut text = middle.to_string();
            if r.chance(0.7) {
                let (by, often) = (r.between(0.0, (high - low) / 2.0), r.between(0.2, 3.0));
                text = format!(
                    "{middle} + {by}*SIN(TIME*{often} + {})",
                    r.between(0.0, 6.0)
                );
            }
            if let Some(s) = &stock {
                text = format!("({text})*(0.5 + {s}/(50 + ABS({s})))");
            }
            text
        })
    }

    fn add(&mut self, tag: &str, name: &str, more: &str, body: &str) {
        self.text += &format!("<{tag} name=\"{name}\"{more}>{body}</{tag}>\n");
    }

    fn tank(&mut self, name: &str, body: &str, inflow: Option<&str>) {
        let inflow = inflow.map_or(String::new(), |f| format!("<inflow>{f}</inflow>"));
        self.add("stock", name, "", &format!("{body}{inflow}"));
        self.stocks.push(name.to_string());
    }

    /// An option of a conveyor, now and then: the name of a variable that is it.
    fn option(&mut self, chance: f64, name: String, low: f64, high: f64) -> Option<String> {
        self.random.chance(chance).then(|| {
            let body = self.wave(low, high);
            self.add("aux", &name, "", &body);
            name
        })
    }

    /// The `k`th conveyor. `loose` is what earlier ones let go and nothing takes in
    /// yet, with what is in its text, and whether it is a leak.
    fn conveyor(&mut self, k: usize, loose: &mut Vec<(String, String, bool)>) {
        let (is_exponential, is_discrete) = (self.random.chance(0.3), self.random.chance(0.25));
        let leaks = self.random.below(4);
        let mut inflows: Vec<(Entering, String)> = Vec::new();
        for (name, body, is_leak) in std::mem::take(loose) {
            if self.random.chance(0.6) {
                let is_from_another = true;
                inflows.push((
                    Entering {
                        name,
                        is_leak,
                        is_from_another,
                    },
                    body,
                ));
            } else {
                loose.push((name, body, is_leak));
            }
        }
        let is_fed = !inflows.is_empty();
        for j in 0..1 + self.random.below(2) {
            let (name, body) = (format!("in{k}_{j}"), self.wave(-5.0, 60.0));
            let (is_leak, is_from_another) = (false, false);
            inflows.push((
                Entering {
                    name,
                    is_leak,
                    is_from_another,
                },
                body,
            ));
        }

        let (varies, slats) = (self.random.chance(0.3), 1 + self.random.below(12));
        let has_linear_leak = leaks > 0 && !is_exponential;
        let dt = self.dt;
        // A list has a number for a unit of time, and no more than there are.
        let time = ((slats as f64 * dt - 1e-9).ceil() as usize).min(5);
        let is_list = !varies && time > 1 && self.random.chance(0.4);
        let length = self.body(|r| {
            let one = |r: &mut Random, n: usize| {
                let over = if r.chance(0.3) { r.part() * 0.4 } else { 0.0 };
                (n as f64 + over) * dt
            };
            let first = one(r, slats);
            if !varies {
                return first.to_string();
            }
            let (then, second) = (r.between(0.0, 12.0), 1 + r.below(12));
            let second = one(r, second);
            let sways = if r.chance(0.4) { dt * 2.0 } else { 0.0 };
            format!(
                "MAX({dt}, (IF TIME &gt; {then} THEN {second} ELSE {first}) + {sways}*SIN(TIME))"
            )
        });
        self.add("aux", &format!("len{k}"), "", &length);

        let mut belt = Belt {
            name: format!("belt{k}"),
            inflows: Vec::new(),
            outflows: vec![format!("out{k}")],
            fractions: Vec::new(),
            is_exponential,
            has_capacity: false,
        };
        for (n, (f, body)) in inflows.into_iter().enumerate() {
            let mut more = String::new();
            let mut spread = |how: &str| more = format!(" isee:spreadflow=\"{how}\"");
            let mut by = String::new();
            let can_mirror = f.is_from_another && f.is_leak;
            match self.random.below(if can_mirror { 8 } else { 6 }) {
                3 => spread("even"),
                4 => {
                    spread("dest");
                    if varies && has_linear_leak {
                        self.causes.insert(Cause::SpreadPastTheEntry);
                    }
                }
                5 => {
                    spread("dist");
                    by = format!("<isee:distrib_eq>profile{k}_{n}</isee:distrib_eq>");
                    let points = 2 + self.random.below(8);
                    let y: Vec<String> = (0..points)
                        .map(|_| self.random.between(-0.3, 1.0).to_string())
                        .collect();
                    // Written by either end of the belt ([`Maker::project`]).
                    let table = format!("PROFILE({})", y.join(","));
                    self.add("aux", &format!("profile{k}_{n}"), "", &table);
                }
                6 | 7 => {
                    spread("source");
                    self.causes.insert(Cause::Mirrored);
                }
                _ => {}
            }
            self.add("flow", &f.name, &more, &format!("{body}{by}"));
            belt.inflows.push(f.name);
        }

        let end = self.no_equation().to_string();
        loose.push((format!("out{k}"), end.clone(), false));
        for j in 0..leaks {
            let (name, fraction) = (format!("leak{k}_{j}"), format!("part{k}_{j}"));
            let most = if self.random.chance(0.2) { 1.2 } else { 0.5 };
            let of_it = self.wave(0.0, most);
            self.add("aux", &fraction, "", &of_it);
            // As Stella writes it, or as XMILE has it.
            let mut body = if self.random.chance(0.5) {
                format!("{end}<eqn>{fraction}</eqn><leak/>")
            } else {
                format!("{end}<leak>{fraction}</leak>")
            };
            if self.random.chance(0.15) {
                body += "<leak_integers/>";
                self.causes.insert(if is_exponential {
                    Cause::WholeUnitsOfAnExponential
                } else {
                    // Units come off the slats nearest the exit, whatever is there.
                    Cause::EmptiedSlat
                });
            }
            if self.random.chance(0.4) {
                let from = self.random.between(0.0, 0.9);
                let to = self.random.between(from, 1.0);
                body = format!("{body}ZONE({from},{to})");
                let lengths = if varies { 1..=16 } else { slats..=slats };
                let middles = |n: usize| (0..n).map(move |i| (i as f64 + 0.5) / n as f64);
                let has_a_slat = |n: usize| middles(n).any(|m| from <= m && m < to);
                if !lengths.clone().all(has_a_slat) {
                    self.causes.insert(Cause::NarrowZone);
                }
                if lengths.clone().any(|n| middles(n).any(|m| m == to)) {
                    self.causes.insert(Cause::EndOfAZone);
                }
                if varies && !is_exponential {
                    self.causes.insert(Cause::ZoneOfChangingBelt);
                }
            }
            belt.outflows.push(name.clone());
            belt.fractions.push(fraction);
            loose.push((name, body, true));
        }

        let mut options = String::new();
        let tag = |tag: &str, name: Option<String>, holds: &str| {
            name.map_or(String::new(), |n| format!("<{tag}>{n}{holds}</{tag}>"))
        };
        let capacity = self.option(0.35, format!("cap{k}"), 5.0, 400.0);
        belt.has_capacity = capacity.is_some();
        options += &tag("capacity", capacity, "");
        options += &tag(
            "in_limit",
            self.option(0.35, format!("limit{k}"), 1.0, 60.0),
            "",
        );
        options += &tag(
            "sample",
            self.option(0.2, format!("sample{k}"), -1.0, 1.0),
            " &gt; 0",
        );
        if !is_fed {
            options += &tag(
                "arrest",
                self.option(0.2, format!("arrest{k}"), -1.0, 0.4),
                " &gt; 0",
            );
        }
        let start = if is_list {
            let n = 2 + self.random.below(time - 1);
            if is_discrete {
                self.causes.insert(Cause::PartsOfAUnit);
            }
            let all: Vec<String> = (0..n)
                .map(|_| self.random.between(0.0, 50.0).to_string())
                .collect();
            format!("{end}<eqn>{}</eqn>", all.join(", "))
        } else {
            if is_discrete && has_linear_leak && dt < 1.0 {
                self.causes.insert(Cause::DrawnTogether);
            } else if is_discrete {
                self.causes.insert(Cause::PartsOfAUnit);
            }
            self.body(|r| match r.chance(0.3) {
                true => "0".to_string(),
                false => r.between(1.0, 300.0).to_string(),
            })
        };
        // The VM takes a list only where the time is a number.
        let length = if is_list {
            (slats as f64 * dt).to_string()
        } else {
            format!("len{k}")
        };
        let flag = |is: bool, name: &str| {
            if is {
                format!(" {name}=\"true\"")
            } else {
                String::new()
            }
        };
        let flags = flag(is_discrete, "discrete") + &flag(is_exponential, "exponential_leak");
        let flows = |tag: &str, all: &[String]| -> String {
            all.iter().map(|f| format!("<{tag}>{f}</{tag}>")).collect()
        };
        let body = format!(
            "{start}{}{}<conveyor{flags}><len>{length}</len>{options}</conveyor>",
            flows("inflow", &belt.inflows),
            flows("outflow", &belt.outflows)
        );
        self.add("stock", &belt.name.clone(), "", &body);
        self.stocks.push(belt.name.clone());
        if !self.is_arrayed {
            for of in ["MEAN(B)", "SIZE(B)", "B[1]", "B[4]"] {
                let of = of.replace('B', &belt.name);
                let name = format!("read{}_{k}", self.stocks.len() + self.text.len());
                self.add("aux", &name, "", &format!("<eqn>{of}</eqn>"));
            }
        }
        self.conveyors.push(belt);
    }

    fn new(seed: u64) -> Maker {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..8).for_each(|_| _ = random.next());
        let mut m = Maker {
            dt: [1.0, 0.5, 0.25, 0.125, 0.1, 1.0 / 3.0][random.below(6)],
            is_arrayed: random.chance(0.3),
            random,
            text: String::new(),
            stocks: Vec::new(),
            conveyors: Vec::new(),
            causes: BTreeSet::new(),
        };
        let start = m.wave(5.0, 60.0);
        m.tank("tank", &start, None);
        let mut loose = Vec::new();
        for k in 0..1 + m.random.below(3) {
            m.conveyor(k, &mut loose);
        }
        for (name, body, _) in loose {
            m.add("flow", &name, "", &body);
            let start = m.body(|_| "0".to_string());
            m.tank(&format!("sink_{name}"), &start, Some(&name));
        }
        m
    }

    /// The model, its profiles written with 0 at the exit, or as the VM reads them
    /// with 0 at the entry. `more` is what else is in it, by its variables' text.
    fn project(&self, is_for_the_vm: bool, more: &str) -> Project {
        let mut text = String::new();
        for line in self.text.lines() {
            // An attribute of the flow, where its zone was put down.
            let line = match line.split_once("ZONE(") {
                Some((before, after)) => {
                    let (zone, after) = after.split_once(')').unwrap();
                    let (from, to) = zone.split_once(',').unwrap();
                    let zone = format!("<flow leak_start=\"{from}\" leak_end=\"{to}\" ");
                    format!("{before}{after}").replacen("<flow ", &zone, 1)
                }
                None => line.to_string(),
            };
            let line = match line.split_once("PROFILE(") {
                Some((before, after)) => {
                    let (points, after) = after.split_once(')').unwrap();
                    let mut y: Vec<&str> = points.split(',').collect();
                    if is_for_the_vm {
                        y.reverse();
                    }
                    format!(
                        "{before}<eqn>0+0</eqn><gf><xscale min=\"0\" max=\"1\"/><ypts>{}</ypts></gf>{after}",
                        y.join(",")
                    )
                }
                None => line,
            };
            text += &line;
            text.push('\n');
        }
        let start = 3.0 * f64::from(u8::from(self.text.len().is_multiple_of(5)));
        of_xmile(&format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<xmile version=\"1.0\" xmlns=\"http://docs.oasis-open.org/xmile/ns/XMILE/v1.0\" xmlns:isee=\"http://iseesystems.com/XMILE\">
<header><name>random</name><vendor>test</vendor><product version=\"1.0\">test</product></header>
<sim_specs method=\"Euler\"><start>{start}</start><stop>15</stop><dt>{}</dt></sim_specs>
<dimensions><dim name=\"d\"><elem name=\"a\"/><elem name=\"b\"/><elem name=\"c\"/></dim></dimensions>
<model><variables>
{text}{more}</variables></model></xmile>",
            self.dt
        ))
    }

    /// The causes that only a run shows.
    fn find_causes(&mut self, results: &Results) {
        let ends: &[&str] = if self.is_arrayed {
            &["[a]", "[b]", "[c]"]
        } else {
            &[""]
        };
        for belt in &self.conveyors {
            for end in ends {
                let of = |name: &String| series(results, &format!("{name}{end}"));
                let fractions: Vec<Vec<f64>> = belt.fractions.iter().map(of).collect();
                let held = of(&belt.name);
                if belt.has_capacity {
                    let k = belt.name.trim_start_matches("belt");
                    let most = series(results, &format!("cap{k}{end}"))[0];
                    if held[0] >= most.max(0.0) * (1.0 - 1e-9) {
                        self.causes.insert(Cause::MoreThanTheCapacity);
                    }
                }
                let is_above = |f: &Vec<f64>| f.iter().any(|f| *f > 1.0);
                if belt.is_exponential && fractions.iter().any(is_above) {
                    self.causes.insert(Cause::FractionAboveOne);
                }
                for i in 0..held.len() {
                    let scale = if belt.is_exponential { self.dt } else { 1.0 };
                    let all: f64 = fractions.iter().map(|f| f[i].max(0.0) * scale).sum();
                    if all >= 1.0 {
                        self.causes.insert(Cause::EmptiedSlat);
                    }
                }
            }
        }
    }

    /// What must be so of every conveyor: what is on it goes up by what enters and
    /// down by what leaves, and nothing is ever less than none.
    fn hold(&self, results: &Results, what: &str) {
        for belt in &self.conveyors {
            for name in elements(results, &belt.name) {
                let end = &name[belt.name.len()..];
                let of = |name: &String| series(results, &format!("{name}{end}"));
                let held = series(results, &name);
                let inflows: Vec<Vec<f64>> = belt.inflows.iter().map(of).collect();
                let outflows: Vec<Vec<f64>> = belt.outflows.iter().map(of).collect();
                let most = held.iter().fold(1.0, |m, v| f64::max(m, *v));
                for i in 0..held.len() {
                    let all = inflows.iter().chain(&outflows).map(|f| f[i]);
                    let least = all.fold(held[i], f64::min);
                    assert!(least >= 0.0, "{what}: {name} has {least} at {i}");
                    if i + 1 < held.len() {
                        let of = |flows: &[Vec<f64>]| flows.iter().map(|f| f[i]).sum::<f64>();
                        let net = (of(&inflows) - of(&outflows)) * self.dt;
                        let off = (held[i + 1] - held[i] - net).abs() / most;
                        assert!(off < 1e-13, "{what}: {name} loses {off} at {i}");
                    }
                }
            }
        }
    }

    /// Everything that is on a conveyor or flows, with a dimension where it has one.
    fn moving(&self) -> impl Iterator<Item = &String> {
        let all = self.conveyors.iter();
        all.flat_map(|b| b.inflows.iter().chain(&b.outflows).chain([&b.name]))
    }

    /// What reads a flow or a conveyor reads what that comes to, whatever its name
    /// puts it before.
    fn hold_readers(&self, results: &Results, seed: u64) {
        let mut readers = String::new();
        for name in self.moving().collect::<BTreeSet<_>>() {
            for first in ["a_", "z_"] {
                let dimension = self.no_equation();
                readers +=
                    &format!("<aux name=\"{first}{name}\">{dimension}<eqn>{name}*2</eqn></aux>\n");
            }
        }
        let read = run(&self.project(false, &readers)).unwrap();
        for name in self.moving() {
            for element in elements(results, name) {
                let alone = series(results, &element);
                assert_eq!(series(&read, &element), alone, "seed {seed}: {element}");
                let twice: Vec<f64> = alone.iter().map(|v| v * 2.0).collect();
                for first in ["a_", "z_"] {
                    let reader = series(&read, &format!("{first}{element}"));
                    assert_eq!(reader, twice, "seed {seed}: {first}{element}");
                }
            }
        }
    }
}

/// What a conveyor and its flows do in random models that are written as a file is:
/// simlin-compiler's own random models have the rules, and this has what a file says
/// them by.
#[test]
fn random_conveyors_give_what_is_recorded() {
    let section = |seed: u64| {
        let made = Maker::new(seed);
        let results = run(&made.project(false, "")).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let of = made.moving().flat_map(|name| elements(&results, name));
        let of: BTreeSet<String> = of.collect();
        let line = |name: &String| format!("{name} {}", in_short(&series(&results, name)));
        (format!("seed {seed}"), of.iter().map(line).collect())
    };
    hold(
        "conveyors.txt",
        &(1..=60).map(section).collect::<Vec<_>>(),
        true,
    );
}

/// How the engines compared, by the causes that a model has.
type Tally = BTreeMap<Vec<Cause>, [usize; 2]>;

/// Checks the model of a seed, and says which causes it has and whether the two
/// engines agree on it.
fn check(seed: u64) -> (Vec<Cause>, Option<String>) {
    let mut m = Maker::new(seed);
    let new = run(&m.project(false, "")).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    m.hold(&new, &format!("seed {seed}"));
    m.hold_readers(&new, seed);
    m.find_causes(&new);
    let old = run_on_the_vm(&m.project(true, "")).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    let mut names: Vec<_> = new
        .offsets
        .keys()
        .filter(|n| old.offsets.contains_key(*n))
        .collect();
    names.sort();
    assert!(names.len() > m.conveyors.len() * 3, "seed {seed}");
    let differ = names.into_iter().find_map(|name| {
        let (a, b) = (series(&old, name.as_str()), series(&new, name.as_str()));
        let is_number = |(a, b): (&f64, &f64)| a.is_nan() == b.is_nan();
        let same = a.iter().zip(&b).all(is_number)
            && apart(
                &a.iter()
                    .map(|v| if v.is_nan() { 0.0 } else { *v })
                    .collect::<Vec<_>>(),
                &b.iter()
                    .map(|v| if v.is_nan() { 0.0 } else { *v })
                    .collect::<Vec<_>>(),
            ) < 1e-11;
        let at = || a.iter().zip(&b).position(|(a, b)| (a - b).abs() > 1e-9);
        (!same).then(|| format!("{name} at {:?}", at()))
    });
    (m.causes.into_iter().collect(), differ)
}

/// Checks the models of some seeds. Where the two engines differ a model has a
/// cause, and each cause does make some differ: one that no longer does goes from
/// the list.
fn sweep(seeds: std::ops::RangeInclusive<u64>) -> Tally {
    let mut tally = Tally::new();
    for seed in seeds {
        let (causes, differ) = check(seed);
        let is_explained = !causes.is_empty() || differ.is_none();
        assert!(
            is_explained,
            "seed {seed}: nothing should differ, and {differ:?} does"
        );
        tally.entry(causes).or_default()[usize::from(differ.is_some())] += 1;
    }
    tally
}

#[test]
fn random_conveyors_keep_what_they_are_given() {
    let tally = sweep(1..=100);
    let same: usize = tally.values().map(|[same, _]| same).sum();
    // Many are the same though they have a cause.
    assert!(same > 20, "{same} of {tally:?}");
}

#[test]
#[ignore = "tens of thousands of models on two engines; run under the gates profile"]
fn many_random_conveyors_are_what_both_engines_make_of_them() {
    let tally = sweep(1..=20_000);
    let alone = tally.iter().filter(|(causes, _)| causes.len() < 2);
    for (causes, [same, differ]) in alone {
        println!("{same:7} same, {differ:6} not: {causes:?}");
    }
    use Cause::*;
    for cause in [
        EmptiedSlat,
        ZoneOfChangingBelt,
        NarrowZone,
        EndOfAZone,
        PartsOfAUnit,
        MoreThanTheCapacity,
        FractionAboveOne,
        Mirrored,
        SpreadPastTheEntry,
        DrawnTogether,
        WholeUnitsOfAnExponential,
    ] {
        let alone = tally.get(&vec![cause]).copied().unwrap_or_default();
        assert!(
            alone[1] > 0,
            "{cause:?} alone makes no difference: {alone:?}"
        );
    }
}
