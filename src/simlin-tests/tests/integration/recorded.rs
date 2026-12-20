// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What every model under `test/` gives, held to what it gave when it was last
//! recorded: its numbers, what is said of it, as it is and broken in many ways,
//! its feedback loops and its links.
//!
//! The recordings are text, a section for each model, so that a change of the
//! engine shows in a diff what it changes for a person. To write them anew:
//!
//! ```bash
//! RECORD=1 scripts/gates.sh recorded
//! ```
//!
//! That says which models it changes. It drops none, and records none as not running
//! that ran, but for those that are named: `DROP=test/a.mdl,test/b.stmx`.
//!
//! They hold on every machine: a number is written with the digits that the last bit of
//! the maths library leaves alone ([`crate::digits`]), and a word that turns on that bit
//! is not recorded at all, since then it is the engine that lets rounding decide.
//!
//! They say what is, and not what is right. Where a tool has said what is right,
//! its own output is the measure, in `simulate.rs` and its neighbours, and a
//! recording that disagrees with that is the one that is wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use rayon::prelude::*;
use simlin_base::canonicalize;
use simlin_base::common::{CanonicalElementName, ErrorCode, Ident};
use simlin_base::datamodel::{Equation, Project};
use simlin_base::results::Results;
use simlin_engine::loops::{self, LoopSummary};
use simlin_engine::{Compilation, Run, Simulation, loop_advice, units};
use simlin_engine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity};

use crate::corpus::{corpus, open, read};
use crate::digits::{in_short, is_same, number, write};
use crate::ways_to_break::{BREAKS, broken};

/// What a model gives, as the lines of its section, none for one that has
/// nothing to say.
type Say = fn(&Project) -> Vec<String>;

/// Every recording but those of what is broken.
const RECORDINGS: [(&str, Say); 4] = [
    ("runs.txt", runs),
    ("said.txt", said),
    ("loops.txt", loops),
    ("links.txt", links),
];

fn file(name: &str) -> PathBuf {
    PathBuf::from("recorded").join(name)
}

/// The lines of two sections that are not in both, but for how many there are.
fn difference(was: &[&str], now: &[&str]) -> Option<String> {
    let same = was.iter().zip(now).take_while(|(a, b)| is_same(a, b));
    let from = same.count();
    let (was, now) = (&was[from..], &now[from..]);
    if was.is_empty() && now.is_empty() {
        return None;
    }
    let same = was.iter().rev().zip(now.iter().rev());
    let end = same.take_while(|(a, b)| is_same(a, b)).count();
    let some = |what: &str, lines: &[&str]| {
        let mut text = String::new();
        for line in lines.iter().take(5) {
            let line = write(&[line]).unwrap_or_default();
            let _ = write!(text, "\n    {what} {line}");
        }
        if lines.len() > 5 {
            let _ = write!(text, "\n    {what} and {} lines more", lines.len() - 5);
        }
        text
    };
    let (was, now) = (&was[..was.len() - end], &now[..now.len() - end]);
    Some(some("was", was) + &some("now", now))
}

/// Sections, each with its name, whose numbers are not written yet.
pub type Sections = Vec<(String, Vec<String>)>;

/// The ways that the last bit of the maths library goes as models are recorded: as it
/// does here, always up, always down, and by chance.
const WAYS: u64 = 12;

/// What asks for a recording. One that is empty is not set.
fn asked(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// What `of` gives as the last bit of the maths library goes each way. No two such
/// questions are asked at once: every run there is goes that way.
#[cfg(feature = "shaken")]
fn shaken<T>(of: &dyn Fn() -> T) -> Vec<T> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let one = |way| {
        simlin_compiler::shaken::shake(way);
        of()
    };
    let all = (0..WAYS).map(one).collect();
    simlin_compiler::shaken::shake(0);
    all
}

#[cfg(not(feature = "shaken"))]
fn shaken<T>(_: &dyn Fn() -> T) -> Vec<T> {
    panic!(
        "a recording is written by `RECORD=1 scripts/gates.sh recorded`, which asks for {WAYS} ways of the maths library"
    )
}

/// The sections of a recording, by their names.
fn sections_of(text: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut all: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut section = "";
    for line in text.lines() {
        match line.strip_prefix("== ") {
            Some(name) => section = name,
            None => all.entry(section).or_default().push(line),
        }
    }
    all
}

/// Holds sections to a recording, or writes it. `all` is whether these are all there
/// are.
pub fn hold(name: &str, all: bool, sections: &dyn Fn() -> Sections) {
    if asked("RECORD").is_some() {
        if all {
            record(name, &shaken(sections));
        }
        return;
    }
    let text = std::fs::read_to_string(file(name)).expect("the recording is there");
    let mut recorded = sections_of(&text);
    let sections = sections();
    let mut wrong = Vec::new();
    for (section, now) in &sections {
        let was = recorded.remove(&section[..]).unwrap_or_default();
        let now: Vec<&str> = now.iter().flat_map(|l| l.lines()).collect();
        wrong.extend(difference(&was, &now).map(|what| format!("{section}{what}")));
    }
    if all {
        let gone = recorded.keys();
        wrong.extend(gone.map(|name| format!("{name}\n    is recorded and not there")));
    }
    assert!(
        wrong.is_empty(),
        "{} of {name} are not as recorded (if that is meant, RECORD=1 scripts/gates.sh recorded):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The sections that a recording has and is to lose: those that are not `there` any more,
/// and those of a model that ran and does not.
fn lost<'a>(
    was: &BTreeMap<&'a str, Vec<&str>>,
    now: &BTreeMap<&str, Vec<&str>>,
    there: &BTreeSet<&str>,
) -> Vec<&'a str> {
    let runs = |of: Option<&Vec<&str>>| of.is_some_and(|l| l[0].contains(" rows, "));
    let is_lost = |section: &&str| {
        !there.contains(section) || runs(was.get(section)) && !runs(now.get(section))
    };
    was.keys().copied().filter(is_lost).collect()
}

/// A file that is gone, one that no longer runs and one that is cut short are no reason
/// to record less; one that has nothing said of it any more is.
#[test]
fn a_recording_loses_no_model_unasked() {
    let was = "== gone\n9 rows, 2 values\n== broke\n9 rows, 2 values\nx 1\n== shut\n9 rows, 2 values\n== quiet\na warning\n== broken\ndoes not run: why\n== well\n9 rows, 2 values";
    let now = "== broke\ndoes not run: why\n== shut\ndoes not open: why\n== broken\ndoes not run: how\n== well\n9 rows, 1 values\n== new\ndoes not run: why";
    let there = BTreeSet::from(["broke", "shut", "quiet", "broken", "well", "new"]);
    let lost = lost(&sections_of(was), &sections_of(now), &there);
    assert_eq!(lost, ["broke", "gone", "shut"]);
}

/// Writes a recording, given its sections as they come out each way, and says what is
/// new in it.
fn record(name: &str, ways: &[Sections]) {
    let mut text = String::new();
    let mut turns = Vec::new();
    for (k, (section, lines)) in ways[0].iter().enumerate() {
        let of_way = |w: &Sections| -> Vec<String> {
            let lines = w[k].1.iter().flat_map(|l| l.lines());
            lines.map(String::from).collect()
        };
        let ways: Vec<Vec<String>> = ways.iter().map(of_way).collect();
        if !lines.is_empty() {
            let _ = writeln!(text, "== {section}");
        }
        let usual = &ways[0];
        if let Some(other) = ways.iter().find(|w| w.len() != usual.len()) {
            turns.push(format!(
                "{section}: {} lines or {}",
                usual.len(),
                other.len()
            ));
            continue;
        }
        for at in 0..usual.len() {
            let line: Vec<&str> = ways.iter().map(|w| &w[at][..]).collect();
            match write(&line) {
                Some(line) => _ = writeln!(text, "{line}"),
                None => {
                    let mut each: Vec<String> = line.iter().filter_map(|l| write(&[l])).collect();
                    each.sort();
                    each.dedup();
                    turns.push(format!("{section}:\n    {}", each.join("\n    ")));
                }
            }
        }
    }
    assert!(
        turns.is_empty(),
        "in {name} the last bit of a power or an exponential decides what is said, and it is another on another machine:\n{}",
        turns.join("\n")
    );

    let path = file(name);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let (was, now) = (sections_of(&old), sections_of(&text));
    let there: BTreeSet<&str> = ways[0].iter().map(|s| &s.0[..]).collect();
    let may_go = asked("DROP").unwrap_or_default();
    let is_named = |section: &&str| may_go.split(',').any(|name| name == *section);
    let lost = lost(&was, &now, &there);
    let lost: Vec<&str> = lost.into_iter().filter(|s| !is_named(s)).collect();
    assert!(
        lost.is_empty(),
        "{name} is as it was: these are recorded, and are gone or no longer run (if that is meant, DROP={}):\n{}",
        lost.join(","),
        lost.join("\n")
    );
    std::fs::write(&path, &text).expect("the recording is written");

    let mut told = String::new();
    let mut changed = 0;
    let all: BTreeSet<&str> = was.keys().chain(now.keys()).copied().collect();
    for section in all {
        let nothing = Vec::new();
        let [was, now] = [&was, &now].map(|of| of.get(section).unwrap_or(&nothing));
        let added = now.iter().filter(|l| !was.contains(l)).count();
        let dropped = was.iter().filter(|l| !now.contains(l)).count();
        if was != now {
            changed += 1;
            let what = match (was.is_empty(), now.is_empty()) {
                (true, _) => ", which is new",
                (_, true) => ", which is gone",
                _ => "",
            };
            let _ = writeln!(told, "  {section}{what}: -{dropped} +{added} lines");
        }
    }
    // Past the harness, which shows what a test prints only where it fails.
    let told = format!("{name}: {changed} of its sections changed\n{told}");
    std::io::stderr()
        .write_all(told.as_bytes())
        .expect("it is told");
}

fn main_of(project: &Project) -> &str {
    project.default_model().map_or("main", |m| &m.name)
}

/// A run's values by their names, in the order of their columns.
fn columns(results: &Results) -> Vec<(&str, usize)> {
    let mut all: Vec<(&str, usize)> = results
        .offsets
        .iter()
        .map(|(name, &at)| (name.as_str(), at))
        .collect();
    all.sort_by_key(|c| c.1);
    all
}

fn ended(run: &Run) -> Results {
    let mut run = run.clone();
    run.run_to_end().expect("it runs on");
    run.into_results()
}

/// Whether two runs have the same bits.
fn assert_same_run(a: &Results, b: &Results, what: &str) {
    let first = a.data.iter().zip(&b.data);
    let first = first
        .enumerate()
        .find(|(_, (a, b))| a.to_bits() != b.to_bits());
    let columns = columns(a);
    let name = |at: usize| columns.iter().find(|c| c.1 == at % a.step_size);
    assert!(
        a.data.len() == b.data.len() && first.is_none(),
        "{what}: {:?} at {:?}",
        first.map(|(at, v)| (at / a.step_size, v)),
        first.map(|(at, _)| name(at)),
    );
}

/// The numbers of a run: each value in short, with a `*` before it if it can be given
/// another. And what becomes of a run that is given a number at a third of the way.
fn runs(project: &Project) -> Vec<String> {
    let simulation = match Simulation::compile(project, main_of(project)) {
        Ok(simulation) => simulation,
        Err(e) => return vec![format!("does not run: {}", e.reason())],
    };
    let mut run = match simulation.run() {
        Ok(run) => run,
        Err(e) => return vec![format!("does not run: {}", e.reason())],
    };
    let fresh = run.clone();
    let results = ended(&run);
    let rows = results.step_count;
    let row = |k: usize| &results.data[k * results.step_size..][..results.step_size];
    let columns = columns(&results);
    let mut lines = vec![format!("{rows} rows, {} values", columns.len())];

    // Stopped on the way it is the same run, and so it is made again.
    let specs = run.specs().clone();
    let third = specs.start + (specs.final_step() / 3) as f64 * specs.dt;
    run.run_to(third).expect("it runs");
    assert_same_run(&ended(&run), &results, "stopped and gone on with");
    let settable: Vec<&(&str, usize)> = columns
        .iter()
        .filter(|c| simulation.is_settable(c.1))
        .collect();
    // One in the middle, so that it is not always one of the clock's.
    if let Some(&&(name, at)) = settable.get(settable.len() / 2) {
        let value = run.value(at) * 1.5 + 0.25;
        let ident = Ident::from_str_unchecked(name);
        run.set_value(&ident, value).expect("it can be set");
        let given = ended(&run);
        run.reset();
        let mut from_the_start = fresh.clone();
        from_the_start.set_value(&ident, value).expect("it can");
        assert_same_run(&ended(&run), &ended(&from_the_start), "reset");
        run.reset();
        run.clear_values();
        assert_same_run(&ended(&run), &results, "reset and cleared");
        let last = |of: &Results, at: usize| of.data[(rows - 1) * of.step_size + at];
        let moved = |at: usize| {
            let (a, b) = (last(&results, at), last(&given, at));
            (a - b).abs() / a.abs().max(b.abs()).max(1e-6)
        };
        let others = columns.iter().filter(|c| c.1 != at && moved(c.1) > 1e-6);
        let ends: Vec<String> = others
            .clone()
            .take(3)
            .map(|c| format!("{} at {}", c.0, number(last(&given, c.1))))
            .collect();
        lines.push(format!(
            "given {name} {} from {} on, {} end elsewhere: {}",
            number(value),
            number(third),
            others.count(),
            ends.join(", ")
        ));
    }

    for &(name, at) in &columns {
        let mark = if simulation.is_settable(at) { "* " } else { "" };
        let value = in_short((0..rows).map(|k| row(k)[at]));
        lines.push(format!("{mark}{name} {value}"));
    }
    lines
}

/// One thing that is said, in the words that a host has it in.
fn told(d: &Diagnostic) -> String {
    let severity = match d.severity {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warning",
    };
    let named = d.variable.as_deref().map(|v| format!(".{v}"));
    let element = d.element().map(|e| format!("[{e}]"));
    let place = d.location().filter(|l| (l.start, l.end) != (0, 0));
    let place = place.map(|l| format!(" at {}..{}", l.start, l.end));
    format!(
        "{severity} {} {}{}{}{}: {}",
        d.code(),
        d.model,
        named.unwrap_or_default(),
        element.unwrap_or_default(),
        place.unwrap_or_default(),
        d.reason().unwrap_or_default().replace('\n', "\\n")
    )
}

/// What there is to say of a project, its units and its loops among it.
fn said(project: &Project) -> Vec<String> {
    let compilation = Compilation::new(project, main_of(project));
    let mut lines: Vec<String> = compilation.diagnostics(project).iter().map(told).collect();
    lines.extend(loop_advice(project).iter().map(told));
    lines
}

/// A number for a text, the same on every machine (FNV-1a).
fn digest(texts: &[String]) -> u32 {
    let bytes = texts.iter().flat_map(|t| t.bytes().chain(*b"\n"));
    bytes.fold(0x811c_9dc5, |hash, b| {
        (hash ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// How many of the variables around a loop are recorded by name.
const LONG: usize = 12;

/// The loops of a run as they are listed, which of them led when, and what is said
/// of them.
fn loops(project: &Project) -> Vec<String> {
    let of = loops::analyze(&Compilation::new(project, main_of(project)), None);
    let list = of.list();
    if list.loops.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let total = list.total.map_or("many".to_string(), |n| n.to_string());
    let (acted, worth) = of.counts();
    lines.push(format!(
        "{} of {total}, {acted} acted, {worth} of them for something, every {} rows scored",
        list.loops.len(),
        of.every
    ));
    lines.extend(of.note());
    let last = |of: &[f64]| of.last().map_or("none".to_string(), |v| number(*v));
    let line = |l: &LoopSummary| {
        let mut line = format!("{} {:?}", l.id, l.polarity);
        if let Some(name) = &l.name {
            let _ = write!(line, " \"{name}\"");
        }
        let partition = l.partition.map(|p| format!(" in {}", p + 1));
        line += &partition.unwrap_or_default();
        match &l.not_scored {
            Some(why) => line += &format!(" not scored, {why}"),
            None => {
                let _ = write!(
                    line,
                    " sure {} mean {} last share {} score {}",
                    number(l.polarity_confidence),
                    number(l.mean),
                    last(&l.share),
                    last(&l.score)
                );
            }
        }
        line
    };
    for l in &list.loops {
        let steps = l.chain.iter();
        let steps = steps.map(|s| [vec![s.name.clone()], s.via.clone()].concat().join("/"));
        let mut way: Vec<String> = steps.collect();
        if way.len() > LONG {
            let rest = way.split_off(LONG);
            way.push(format!("{} more #{:08x}", rest.len(), digest(&rest)));
        }
        let mut text = line(l);
        if l.loops > 1 {
            let _ = write!(text, " of {} loops", l.loops);
        }
        lines.push(format!("{text}: {}", way.join(" > ")));
        // A few tell whether each element has its own.
        lines.extend(l.elements.iter().take(4).map(|e| format!("  {}", line(e))));
    }
    for (p, partition) in list.partitions.iter().enumerate() {
        let meets = if partition.meets { ", they meet" } else { "" };
        let stocks = partition.stocks.join(" ");
        lines.push(format!(
            "partition {}, {} loops{meets}: {stocks}",
            p + 1,
            partition.loop_count
        ));
    }
    for p in &list.periods {
        let differ = p.elements_differ.as_ref().map(|d| format!(" ({d})"));
        lines.push(format!(
            "from {} to {} in {}: {} with {}{}",
            number(p.start),
            number(p.end),
            p.partition.map_or(0, |p| p + 1),
            p.dominant_loops.join(" "),
            number(p.combined_score),
            differ.unwrap_or_default()
        ));
    }
    lines
}

/// The links of a run between variables: the sign of each, and the mean of its
/// share of what moved the one it goes to.
fn links(project: &Project) -> Vec<String> {
    let made = Simulation::compile(project, main_of(project)).and_then(|s| s.run());
    let Ok(mut run) = made else {
        return Vec::new();
    };
    run.run_to_end().expect("it runs");
    let history = run.history();
    let links = loops::links_of(&history).expect("it has links").links;
    let line = |l: &loops::ModelLink| {
        let sign = match l.polarity {
            loops::LinkPolarity::Positive => '+',
            loops::LinkPolarity::Negative => '-',
            loops::LinkPolarity::Unknown => '?',
        };
        let share = l.relative_score.as_ref().map(|all| {
            let sum: f64 = all.iter().filter(|s| s.is_finite()).map(|s| s.abs()).sum();
            number(sum / all.len().max(1) as f64)
        });
        let share = share.unwrap_or_else(|| "not scored".to_string());
        format!("{} {sign}> {} {share}", l.from, l.to)
    };
    links.iter().map(line).collect()
}

/// Holds every recording but those of what is broken, for some files, and says how many
/// are models. Of one that no reader reads, the reader's word is recorded.
fn hold_all(paths: &[String], all: bool) -> usize {
    let of = |path: &String| (path.clone(), read(path));
    let projects: Vec<(String, Result<Project, String>)> = paths.par_iter().map(of).collect();
    for (name, say) in RECORDINGS {
        let section = |(path, project): &(String, Result<Project, String>)| {
            let lines = match project {
                Ok(project) => say(project),
                Err(why) if name == "runs.txt" => vec![format!("does not open: {why}")],
                Err(_) => Vec::new(),
            };
            (path.clone(), lines)
        };
        hold(name, all, &|| projects.par_iter().map(section).collect());
    }
    projects.iter().filter(|p| p.1.is_ok()).count()
}

/// Models of stocks and tables, of modules, of arrays, of delays, macros and
/// conveyors, and one that has loops with elements in them.
#[test]
fn a_few_models_give_what_is_recorded() {
    let paths = [
        "test/arrayed_population_ltm/arrayed_population.stmx",
        "test/conveyors/leaky_conveyor.xmile",
        "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
        "test/queues/minimal_queue.xmile",
        "test/systems-format/hiring.txt",
        "test/test-models/samples/SIR/SIR.mdl",
        "test/test-models/samples/Workforce/workforce.mdl",
        "test/test-models/samples/teacup/teacup.xmile",
        "test/test-models/tests/delay_fixed/test_delay_fixed.mdl",
        "test/test-models/tests/lookups_inline/test_lookups_inline.mdl",
        "test/test-models/tests/macro_multi_expression/test_macro_multi_expression.mdl",
        "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
    ];
    assert_eq!(hold_all(&paths.map(String::from), false), paths.len());
}

#[test]
#[ignore = "every corpus model run and searched for its loops; run under the gates profile"]
fn every_corpus_model_gives_what_is_recorded() {
    let mut paths = corpus();
    let systems = std::fs::read_dir("../../test/systems-format").expect("the systems models");
    let systems = systems.flatten();
    let systems = systems.map(|e| e.file_name().to_string_lossy().into_owned());
    let mut systems: Vec<String> = systems.filter(|p| p.ends_with(".txt")).collect();
    systems.sort();
    paths.extend(systems.iter().map(|p| format!("test/systems-format/{p}")));
    let opened = hold_all(&paths, true);
    // Fewer means that the walk or a reader broke, and that this checks nothing.
    assert!(opened >= 490, "{opened} models opened");
}

/// In how many places each model is broken in each way.
const PLACES: u64 = 3;

/// Whether a thing that is said has a place in a text of its variable, if it has one
/// at all: what no host can underline tells nobody anything.
fn is_in_its_text(project: &Project, d: &Diagnostic) -> bool {
    // That of a text of units is in the units.
    let is_of_units = d.category() == DiagnosticCategory::UnitDefinition;
    let place = d
        .location()
        .map(|l| usize::from(l.start)..usize::from(l.end));
    let Some(place) = place.filter(|p| *p != (0..0) && !is_of_units) else {
        return true;
    };
    let of = project.get_model(&d.model).zip(d.variable.as_deref());
    let variable = of.and_then(|(model, name)| model.get_variable(name));
    let is_in = |text: &String| text.get(place.clone()).is_some();
    match variable.and_then(|v| v.get_equation()) {
        Some(Equation::Scalar(text) | Equation::ApplyToAll(_, text)) => is_in(text),
        Some(Equation::Arrayed(_, elements, rest, _)) => {
            // A file can have two equations for one element.
            let key = |at: &str| CanonicalElementName::from_subscript(at).to_string();
            let own = elements
                .iter()
                .filter(|e| d.element().is_some_and(|element| key(&e.0) == element));
            own.map(|e| &e.1).chain(rest).any(is_in)
        }
        None => false,
    }
}

/// Breaks a project in every way in some places and gives what is said of each. It
/// holds each to what must be so of it: one that is refused has an error that is
/// listed, one that runs has none of the model that runs but of a table that nothing
/// uses, and what is said is in the text that it is said of.
fn break_it(whole: &Project, path: &str) -> Vec<(&'static str, u64, Vec<String>)> {
    let ways = BREAKS.len() as u64;
    let of_break = |k: u64| {
        let (way, place) = (k % ways, k / ways);
        // A way that is added to the end breaks no other in another place.
        let seed = u64::from(digest(&[path.to_string()])) + way + place * 1_000;
        let way = &BREAKS[way as usize];
        let project = broken(whole, way, seed);
        if project == *whole {
            return None;
        }
        let what = format!("{path}, {}, place {place}", way.0);
        let main = main_of(&project);
        let compilation = Compilation::new(&project, main);
        let said = compilation.diagnostics(&project);
        let errors = said
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error);
        let is_told = match compilation.refusal() {
            // What is wrong with the clock is of the run, whose own error a host
            // lists.
            Some(e) => errors.count() > 0 || e.code == ErrorCode::BadSimSpecs,
            None => errors
                .filter(|d| !units::is_of_units(d.category()))
                .filter(|d| canonicalize(&d.model) == canonicalize(main))
                .all(|d| d.code() == ErrorCode::BadTable),
        };
        assert!(is_told, "{what}: {:?} and {said:?}", compilation.refusal());
        let astray = said.iter().find(|d| !is_in_its_text(&project, d));
        assert!(astray.is_none(), "{what}: {astray:?}");
        Some((way.0, place, said.iter().map(told).collect()))
    };
    let all = (0..PLACES * ways).into_par_iter().filter_map(of_break);
    let mut all: Vec<_> = all.collect();
    let nth_way = |name: &str| BREAKS.iter().position(|b| b.0 == name);
    all.sort_by_key(|(way, place, _)| (nth_way(way), *place));
    all
}

/// A few models, whose recording has every word: none of them, a module, arrays, an
/// element in a subscript, one of a part of a dimension, and a table.
const FEW: [&str; 6] = [
    "test/test-models/samples/teacup/teacup.xmile",
    "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
    "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
    "test/test-models/tests/repeated_subscript/test_repeated_subscript.mdl",
    "test/test-models/tests/subrange_merge/test_subrange_merge.mdl",
    "test/lookup_minimal/lookup_minimal.xmile",
];

#[test]
fn what_is_said_of_a_few_broken_models_is_what_is_recorded() {
    hold("said_of_a_few_broken.txt", true, &|| {
        let of = |path: &str| {
            let whole = open(path).expect("the model opens");
            let all = break_it(&whole, path).into_iter();
            let section = |(way, place, said)| (format!("{path}, {way}, place {place}"), said);
            all.map(section).collect::<Sections>()
        };
        FEW.into_iter().flat_map(of).collect()
    });
}

/// What is said of every other model that is broken is too much to read. A line has
/// how many things are said at each place and a number for all their words, and
/// where that is another the words are printed.
#[test]
#[ignore = "every corpus model broken in each way; run under the gates profile"]
fn what_is_said_of_every_broken_model_is_what_is_recorded() {
    let paths = corpus();
    let of = |path: &String| {
        let whole = open(path).filter(|p| !p.models.is_empty())?;
        let mut lines = Vec::new();
        let mut words: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let all = break_it(&whole, path);
        for of_way in all.chunk_by(|a, b| a.0 == b.0) {
            let counts: Vec<String> = of_way.iter().map(|(_, _, s)| s.len().to_string()).collect();
            let said: Vec<String> = of_way.iter().flat_map(|(_, _, s)| s.clone()).collect();
            let line = format!(
                "{}: {} #{:08x}",
                of_way[0].0,
                counts.join(" "),
                digest(&said)
            );
            words.insert(line.clone(), said);
            lines.push(line);
        }
        Some((path.clone(), lines, words))
    };
    let recorded = std::fs::read_to_string(file("said_of_every_broken.txt")).unwrap_or_default();
    let recorded: BTreeSet<&str> = recorded.lines().collect();
    hold("said_of_every_broken.txt", true, &|| {
        let all: Vec<_> = paths.par_iter().filter_map(of).collect();
        for (path, lines, words) in &all {
            for line in lines.iter().filter(|l| !recorded.contains(&l[..])) {
                println!("{path}, {line}:\n  {}", words[line].join("\n  "));
            }
        }
        all.into_iter().map(|(p, lines, _)| (p, lines)).collect()
    });
}
