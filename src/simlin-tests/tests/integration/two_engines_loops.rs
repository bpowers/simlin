// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The feedback loops of the two engines side by side, for as long as there are
//! two: every corpus model that both run, its loops with their shares and signs,
//! the periods over which each led, and the links between its variables.
//!
//! The one works each equation out again with one input moved
//! (`simlin_compiler::loops`), and the other compiles generated equations beside
//! the model, so that they agree says that both have what the method defines.
//!
//! [`EXPECTED`] lists every model for which they differ, in how many of what, and
//! why. It is a ratchet both ways: a model that starts to differ fails the sweep,
//! and so does one that is listed and stops.

use std::collections::{BTreeMap, BTreeSet};

use simlin_base::datamodel::{Project, Variable};
use simlin_base::results::Results;
use simlin_engine::analysis::{self, analyze_model};
use simlin_engine::db::{
    LtmMode, LtmOverlay, SimlinDb, SourceProject, model_detected_loops, model_ltm_mode,
    model_ltm_variables, set_project_ltm_discovery_mode, sync_from_datamodel_incremental,
};
use simlin_engine::loops::{self, LoopAnalysis, LoopPolarity, LoopSummary};
use simlin_engine::ltm::LinkPolarity;
use simlin_engine::simulation::{Compilation, Simulation};

use crate::test_helpers::corpus;
use crate::two_engines::open;

/// What the two are compared in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    /// Loops that one engine alone has.
    OnlyNew,
    OnlyOld,
    /// Loops whose shares are other numbers.
    Share,
    /// Loops whose shares differ by one factor for all of their partition at each
    /// row: they have the same scores, over another total.
    Total,
    /// Loops that are of another sign.
    Sign,
    /// Loops of the model's structure, where both can list them all, that one
    /// engine alone has, or that have the other sign.
    ModelOnlyNew,
    ModelOnlyOld,
    ModelSign,
    /// Periods that one engine alone has.
    Periods,
    /// Links that one engine alone has.
    LinkOnlyNew,
    LinkOnlyOld,
    /// Links that have another score or another sign.
    LinkScore,
    LinkSign,
}

/// A cycle's names from the first one, without repeats of one that stands beside
/// itself.
fn turned(mut names: Vec<String>) -> Vec<String> {
    names.dedup();
    while names.len() > 1 && names.first() == names.last() {
        names.pop();
    }
    let n = names.len();
    let from = |k: usize| (0..n).map(|i| &names[(i + k) % n]).collect::<Vec<_>>();
    let first = (0..n).min_by_key(|&k| from(k)).unwrap_or(0);
    names.rotate_left(first);
    names
}

/// A name as today's engine has it in a loop, a module as one variable.
fn in_module(name: &str) -> String {
    name.split('\u{b7}').next().unwrap_or(name).to_string()
}

fn no_element(names: &[String]) -> Vec<String> {
    let bare = |n: &String| n.split('[').next().unwrap_or(n).to_string();
    turned(names.iter().map(bare).collect())
}

/// The loops of one engine that go through the same variables, which are one but
/// where there are two ways between them, or where the elements of an array meet
/// in a total.
#[derive(Default)]
struct Told {
    loops: usize,
    signs: BTreeSet<String>,
    /// The sum of the sizes of their shares at each row.
    share: Vec<f64>,
    partition: Option<usize>,
}

impl Told {
    fn add(&mut self, loops: usize, polarity: &str, share: &[f64], partition: Option<usize>) {
        self.loops += loops;
        self.signs.insert(polarity.to_string());
        self.share.resize(share.len(), 0.0);
        for (sum, s) in self.share.iter_mut().zip(share) {
            *sum += s.abs();
        }
        self.partition = partition;
    }

    /// How far its shares are from another's.
    fn from(&self, other: &Told) -> f64 {
        let of = self.share.iter().zip(&other.share);
        of.map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
    }
}

/// By the names around them.
type Loops = BTreeMap<Vec<String>, Told>;
/// The first and last time of a period, and the loops that led.
type Periods = BTreeSet<(String, String, Vec<Vec<String>>)>;

struct Side {
    loops: Loops,
    periods: Periods,
}

fn word(polarity: LoopPolarity) -> &'static str {
    match polarity {
        LoopPolarity::Reinforcing => "reinforcing",
        LoopPolarity::Balancing => "balancing",
        LoopPolarity::MostlyReinforcing => "mostly_reinforcing",
        LoopPolarity::MostlyBalancing => "mostly_balancing",
        LoopPolarity::Undetermined => "undetermined",
    }
}

/// The loops that acted, as simlin-compiler has them: each element's by itself, as
/// the bytecode compiler has them, but where elements meet in a total, and what goes
/// round in those.
fn new_side(of: &LoopAnalysis) -> (Side, BTreeSet<Vec<String>>) {
    let list = of.list();
    let mut loops = Loops::new();
    let mut together = BTreeSet::new();
    // By what they are measured against.
    let mut groups: BTreeMap<Option<u32>, Vec<&LoopSummary>> = BTreeMap::new();
    let key = |l: &LoopSummary| turned(l.variables().iter().map(|n| in_module(n)).collect());
    for l in list.loops.iter().filter(|_| of.has_scores()) {
        let meets = l.partition.is_some_and(|p| list.partitions[p].meets);
        let mut each: Vec<&LoopSummary> = l.elements.iter().collect();
        if meets || each.is_empty() {
            each = vec![l];
        }
        for l in each.into_iter().filter(|l| l.has_acted()) {
            let key = key(l);
            if meets {
                together.insert(no_element(&key));
            } else {
                groups.entry(l.group).or_default().push(l);
            }
            let told = loops.entry(key).or_default();
            let group = l.group.map(|g| g as usize);
            told.add(l.loops, word(l.polarity), &l.share, group);
        }
    }
    let mut periods = Periods::new();
    for within in groups.values_mut() {
        within.sort_by(|a, b| b.mean.total_cmp(&a.mean));
        for p in of.periods(within) {
            let led = p.dominant_loops.iter();
            let led = led.filter_map(|id| within.iter().find(|l| l.id == *id));
            let mut leaders: Vec<_> = led.map(|l| key(l)).collect();
            leaders.sort();
            periods.insert((p.start.to_string(), p.end.to_string(), leaders));
        }
    }
    (Side { loops, periods }, together)
}

fn old_side(of: &analysis::ModelAnalysis, together: &BTreeSet<Vec<String>>) -> Side {
    let mut loops = Loops::new();
    let mut keys = BTreeMap::new();
    for l in &of.loop_dominance {
        let written = l.variables.iter().filter(|v| !v.contains('$'));
        let mut key = turned(written.map(|n| in_module(n)).collect());
        if together.contains(&no_element(&key)) {
            key = no_element(&key);
        }
        let told = loops.entry(key.clone()).or_default();
        told.add(1, &l.polarity, &l.importance, l.partition);
        keys.insert(l.loop_id.clone(), key);
    }
    let periods = of.dominant_loops_by_period.iter().filter_map(|p| {
        let mut leaders: Vec<_> = p.dominant_loops.iter().map(|id| keys[id].clone()).collect();
        // Where elements meet there are none now.
        if leaders.iter().any(|l| together.contains(l)) {
            return None;
        }
        leaders.sort();
        Some((p.start.to_string(), p.end.to_string(), leaders))
    });
    let periods = periods.collect();
    Side { loops, periods }
}

/// Everything the two differ in, how often, and what each is.
struct Compared {
    found: BTreeMap<What, usize>,
    lines: Vec<String>,
    /// How many loops and periods the bytecode compiler has.
    loops: usize,
    periods: usize,
    /// How many links into or from arrays were compared by their scores.
    arrayed: usize,
}

/// Compares a model's loops, or gives nothing for one that either does not run.
fn compare(project: &Project) -> Option<Compared> {
    let main = project
        .default_model()
        .map_or("main", |m| &m.name)
        .to_string();
    let compilation = Compilation::new(project, &main);
    let simulation = compilation.simulation().ok()?;
    let new = loops::analyze(&compilation, None);
    let mut db = SimlinDb::default();
    let source = sync_from_datamodel_incremental(&mut db, project, None).project;
    let old = analyze_model(project, &mut db, source, &main, None).ok()?;
    if new.error.is_some() || old.analysis_error.is_some() {
        return None;
    }
    let mut found: BTreeMap<What, usize> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut say = |what: What, n: usize, line: String| {
        if n > 0 {
            *found.entry(what).or_default() += n;
            lines.push(format!("{what:?} {n}: {line}"));
        }
    };

    let (ours, together) = new_side(&new);
    let theirs = old_side(&old, &together);
    // What the shares of a partition at a row are multiplied by, if by one number.
    let mut factors: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    let mut is_factor = |a: &Told, b: &Told| {
        let (Some(p), Some(_)) = (a.partition, b.partition) else {
            return false;
        };
        let mut rows = a.share.iter().zip(&b.share).enumerate();
        rows.all(|(t, (&a, &b))| {
            if a < 1e-6 && b < 1e-6 {
                return true;
            }
            let factor = factors.entry((p, t)).or_insert(b / a);
            (*factor - b / a).abs() < 1e-6 * *factor
        })
    };
    let names: BTreeSet<_> = ours.loops.keys().chain(theirs.loops.keys()).collect();
    for name in names {
        let nothing = Told::default();
        let a = ours.loops.get(name).unwrap_or(&nothing);
        let b = theirs.loops.get(name).unwrap_or(&nothing);
        let mean = |t: &Told| t.share.iter().sum::<f64>() / t.share.len().max(1) as f64;
        let line = |what: &str| {
            format!(
                "{} {what}; mean shares {:.4} and {:.4}, partitions {:?} and {:?}",
                name.join(" "),
                mean(a),
                mean(b),
                a.partition,
                b.partition
            )
        };
        say(What::OnlyNew, a.loops.saturating_sub(b.loops), line(""));
        say(What::OnlyOld, b.loops.saturating_sub(a.loops), line(""));
        if a.loops == 0 || b.loops == 0 {
            continue;
        }
        let apart = a.from(b);
        if apart > 1e-6 {
            let what = if is_factor(a, b) {
                What::Total
            } else {
                What::Share
            };
            say(
                what,
                a.loops.min(b.loops),
                line(&format!("apart by {apart:.2e}")),
            );
        }
        if a.signs != b.signs && !together.contains(name) {
            say(
                What::Sign,
                1,
                line(&format!("{:?} and {:?}", a.signs, b.signs)),
            );
        }
    }
    let periods = ours.periods.symmetric_difference(&theirs.periods);
    for period in periods {
        let whose = if ours.periods.contains(period) {
            "new"
        } else {
            "old"
        };
        say(What::Periods, 1, format!("{whose} {period:?}"));
    }

    structure(&simulation, &main, &db, source, &mut say);
    let arrayed = links(project, &main, &simulation, &mut db, source, &mut say);
    Some(Compared {
        found,
        lines,
        loops: old.loop_dominance.len(),
        periods: old.dominant_loops_by_period.len(),
        arrayed,
    })
}

/// Compares the loops that a model's equations make, each with those of the same
/// variables whatever the elements: how many there are, and their signs where both
/// know one.
fn structure(
    simulation: &Simulation,
    main: &str,
    db: &SimlinDb,
    source: SourceProject,
    say: &mut dyn FnMut(What, usize, String),
) {
    let ours = simulation.loops().expect("it ran before");
    let model = source.models(db)[simlin_base::canonicalize(main).as_ref()];
    let is_whole = model_ltm_mode(db, model, source) == LtmMode::Exhaustive;
    if !is_whole || !ours.has_every_loop_of_the_model() {
        return;
    }
    type Known = BTreeMap<Vec<String>, (usize, BTreeSet<&'static str>)>;
    let add = |to: &mut Known, names: &[String], loops: usize, polarity: LoopPolarity| {
        let names: Vec<String> = names.iter().map(|n| in_module(n)).collect();
        let entry = to.entry(no_element(&names)).or_default();
        entry.0 += loops;
        entry.1.insert(word(polarity));
    };
    let (mut new, mut old) = (Known::new(), Known::new());
    for l in ours.list().loops {
        add(&mut new, &l.variables(), l.loops, l.polarity);
    }
    let elements = &model_ltm_variables(db, model, source).loop_partitions;
    for l in &model_detected_loops(db, model, source).loops {
        let loops = elements.get(&l.id).map_or(1, |of| of.len());
        let written = l.variables.iter().filter(|v| !v.contains('$')).cloned();
        add(&mut old, &written.collect::<Vec<_>>(), loops, l.polarity);
    }
    let names: BTreeSet<_> = new.keys().chain(old.keys()).collect();
    for name in names {
        let nothing = Default::default();
        let (a, b) = (
            new.get(name).unwrap_or(&nothing),
            old.get(name).unwrap_or(&nothing),
        );
        let line = || format!("{} {:?} and {:?}", name.join(" "), a, b);
        say(What::ModelOnlyNew, a.0.saturating_sub(b.0), line());
        say(What::ModelOnlyOld, b.0.saturating_sub(a.0), line());
        let known = |s: &BTreeSet<&str>| !s.is_empty() && !s.contains("undetermined");
        if a.1 != b.1 && known(&a.1) && known(&b.1) {
            say(What::ModelSign, 1, line());
        }
    }
}

/// The links into arrays, as [`loops::links_of`] has them: what all the elements of
/// the source make of an element of the target, on average over those that anything
/// makes something of, and the sign that all of them agree on. The bytecode compiler
/// has a score for each element, by names like `x→z` and `x[a]→z[b]`, and lists the
/// first of them alone. A target that is worked out by a helper of its own is left
/// out.
fn arrayed(results: &Results) -> BTreeMap<(String, String), (Vec<f64>, LinkPolarity)> {
    let bare = |name: &str| name.split('[').next().unwrap_or(name).to_string();
    let mut elements: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for (name, &at) in &results.offsets {
        if !name.as_str().contains('$') {
            let all = elements.entry(bare(name.as_str())).or_default();
            all.push((at, name.as_str().to_string()));
        }
    }
    elements.values_mut().for_each(|all| all.sort());
    // By the target, its element and the source: the sum of their scores.
    type Made = BTreeMap<String, Vec<f64>>;
    let mut made: BTreeMap<String, Vec<Made>> = BTreeMap::new();
    let mut by_helper: BTreeSet<String> = BTreeSet::new();
    for (name, &at) in &results.offsets {
        let score = name
            .as_str()
            .split_once("$\u{205A}ltm\u{205A}link_score\u{205A}");
        let Some((from, to)) = score.and_then(|s| s.1.split_once('\u{2192}')) else {
            continue;
        };
        let target = bare(to);
        if from.contains('$') || to.contains('$') || !score.unwrap().0.is_empty() {
            by_helper.insert(target);
            continue;
        }
        // One inside a module goes by another name here.
        let Some(all) = elements.get(&target) else {
            continue;
        };
        let of = made.entry(target);
        let of = of.or_insert_with(|| vec![Made::new(); all.len()]);
        let one = all
            .iter()
            .position(|(_, name)| to.contains('[') && name == to);
        for (e, of) in of.iter_mut().enumerate() {
            if one.is_some_and(|one| one != e) {
                continue;
            }
            let at = if one.is_some() { at } else { at + e };
            let sum = of.entry(bare(from));
            let sum = sum.or_insert_with(|| vec![0.0; results.step_count]);
            let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
            sum.iter_mut()
                .zip(results.iter())
                .for_each(|(sum, row)| *sum += finite(row[at]));
        }
    }
    let mut out = BTreeMap::new();
    for (to, of) in made.into_iter().filter(|(to, _)| !by_helper.contains(to)) {
        let rows = 0..results.step_count;
        let total = |of: &Made, t: usize| of.values().map(|s| s[t].abs()).sum::<f64>();
        let acting = |t: usize| of.iter().filter(|of| total(of, t) > 0.0).count().max(1);
        let sources: BTreeSet<&String> = of.iter().flat_map(|of| of.keys()).collect();
        for from in sources {
            let own = of.iter().filter_map(|of| Some((of, of.get(from)?)));
            let mean = |t: usize| own.clone().map(|(_, s)| s[t]).sum::<f64>() / acting(t) as f64;
            let signs = own.clone().filter_map(|(of, s)| {
                let share = rows
                    .clone()
                    .map(|t| s[t] / total(of, t).max(f64::MIN_POSITIVE));
                let (up, down) = share.fold((0.0, 0.0), |(up, down), s| {
                    (up + s.max(0.0), down + (-s).max(0.0))
                });
                let sure = |a: f64, b: f64| a > 0.0 && (a - b) / (a + b) >= 0.99;
                match (sure(up, down), sure(down, up)) {
                    _ if up + down == 0.0 => None,
                    (true, _) => Some(LinkPolarity::Positive),
                    (_, true) => Some(LinkPolarity::Negative),
                    _ => Some(LinkPolarity::Unknown),
                }
            });
            let signs: Vec<LinkPolarity> = signs.collect();
            let one = signs.first().filter(|one| signs.iter().all(|s| s == *one));
            if signs.is_empty() {
                continue;
            }
            let sign = one.copied().unwrap_or(LinkPolarity::Unknown);
            let score = rows.clone().map(mean).collect();
            out.insert((from.clone(), to.clone()), (score, sign));
        }
    }
    out
}

/// Compares the links between variables that are neither modules nor in one, and
/// says how many of those of arrays had scores to compare.
fn links(
    project: &Project,
    main: &str,
    simulation: &Simulation,
    db: &mut SimlinDb,
    source: SourceProject,
    say: &mut dyn FnMut(What, usize, String),
) -> usize {
    let mut run = simulation.run().expect("it ran before");
    run.run_to_end().expect("it ran before");
    let history = run.history().expect("simlin-compiler runs it");
    let ours = loops::links_of(&history).expect("links").links;

    let model = source.models(db)[simlin_base::canonicalize(main).as_ref()];
    let results = {
        set_project_ltm_discovery_mode(db, source, true);
        let simulation = Simulation::on_bytecode(db, source, project, main, LtmOverlay::On);
        let mut run = simulation.and_then(|s| s.run()).expect("it ran before");
        run.run_to_end().expect("it ran before");
        run.into_results()
    };
    let theirs = analysis::model_links(db, model, source, Some(&results), false);
    let arrays: BTreeSet<&str> = results
        .offsets
        .keys()
        .filter_map(|name| name.as_str().split_once('[').map(|n| n.0))
        .collect();
    let modules: BTreeSet<String> = {
        let of = project.get_model(main).expect("the model").variables.iter();
        let of = of.filter(|v| matches!(v, simlin_base::datamodel::Variable::Module(_)));
        of.map(|v| simlin_base::canonicalize(v.get_ident()).into_owned())
            .collect()
    };
    let by_element = arrayed(&results);
    let own = |name: &str| !name.contains('\u{b7}') && !modules.contains(name);
    let ours: BTreeMap<_, _> = ours
        .iter()
        .filter(|l| own(&l.from) && own(&l.to))
        .map(|l| ((l.from.as_str(), l.to.as_str()), l))
        .collect();
    let theirs: BTreeMap<_, _> = theirs
        .iter()
        .filter(|l| own(&l.from) && own(&l.to))
        .map(|l| ((l.from.as_str(), l.to.as_str()), l))
        .collect();
    let mut compared = 0;
    for (name, link) in &ours {
        let Some(other) = theirs.get(name) else {
            say(What::LinkOnlyNew, 1, format!("{name:?}"));
            continue;
        };
        let mut other = (*other).clone();
        if arrays.contains(name.0) || arrays.contains(name.1) {
            let Some((score, sign)) = by_element.get(&(name.0.into(), name.1.into())) else {
                continue;
            };
            (other.score, other.runtime_polarity) = (Some(score.clone()), Some(*sign));
            compared += 1;
        }
        let (Some(a), Some(b)) = (&link.score, &other.score) else {
            continue;
        };
        let apart = a
            .iter()
            .zip(b)
            .filter(|(a, b)| a.is_finite() && b.is_finite());
        let apart = apart
            .map(|(a, b)| (a - b).abs() / a.abs().max(1.0))
            .fold(0.0, f64::max);
        if apart > 1e-6 {
            say(What::LinkScore, 1, format!("{name:?} apart by {apart:.2e}"));
        }
        // What a run shows is there to compare, no sign of either kind among it. What
        // it does not is of the text, and there the bytecode compiler guesses.
        let known = |sign: LinkPolarity| sign != LinkPolarity::Unknown;
        let sign = other.runtime_polarity.unwrap_or(other.polarity);
        let is_shown = other.runtime_polarity.is_some();
        if sign != link.polarity && (is_shown || known(sign) && known(link.polarity)) {
            let what = format!("{name:?} {:?} and {sign:?}", link.polarity);
            say(What::LinkSign, 1, what);
        }
    }
    for name in theirs.keys().filter(|name| !ours.contains_key(*name)) {
        say(What::LinkOnlyOld, 1, format!("{name:?}"));
    }
    compared
}

/// Why models differ. What a reader of the list wants to know, and the sweep does
/// not check.
///
/// First what was decided of the method.
const SUM_ONCE: &str = "a loop passes a total once";
const IN_MODULES: &str = "the loops inside a person's modules are there, and count with the others";
const STOCK_INSIDE: &str = "a loop whose only stock is inside a function counts with the others";
const TIES: &str = "of two loops as strong as each other the one that ranks higher leads, \
                    where the bytecode compiler goes by the last bit of their scores";
/// Then links that nothing passes as the model runs.
const AT_THE_START: &str = "what is read only as the model starts is no link";
const ITSELF: &str = "a value that is kept from the step before is no link of a variable to itself";
const NEVER_READ: &str = "a branch that is never taken, and the length of an array";
/// Then what a sign or a score is.
const BELOW_ZERO: &str = "the bytecode compiler takes a number that changes for one above zero, \
                          where it is below in the run";
const TWO_WAYS: &str = "a link is all the ways between two variables, and not the strongest";
const FIRST_STEP: &str = "a `PREVIOUS` has nothing to read of the step before the first";
/// And what the bytecode compiler has wrong.
const NOT_SCORED: &str = "the bytecode compiler does not score a flow over another dimension";
const CLOCK: &str = "the bytecode compiler lets the clock go on where a source is moved alone";
const ELM_MAP: &str = "the bytecode compiler takes the element that a `VECTOR ELM MAP` names for \
                       the one that it reads";
const NO_NUMBER: &str = "the starting values of a loop through a smooth, which are no number in \
                         the bytecode VM";

type Row = (
    &'static str,
    &'static [(What, usize)],
    &'static [&'static str],
);

use What::*;

/// Every model for which the two differ, one row a line.
#[rustfmt::skip]
const EXPECTED: &[Row] = &[
    ("test/ai-information/GeneratedByAIThenEdited.stmx", &[(OnlyOld, 1), (Share, 1), (Total, 8), (Periods, 2), (LinkSign, 1)], &[STOCK_INSIDE, BELOW_ZERO]),
    ("test/array_sum_simple/array_sum_simple.xmile", &[(LinkOnlyOld, 1)], &[NEVER_READ]),
    ("test/builtin_init/builtin_init.stmx", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/cross_agg_ltm/cross_agg.stmx", &[(OnlyOld, 4), (Total, 3), (ModelOnlyOld, 4)], &[SUM_ONCE]),
    ("test/land_model/land_model.stmx", &[(Periods, 77), (LinkOnlyOld, 3), (LinkSign, 2)], &[TIES, AT_THE_START, BELOW_ZERO]),
    ("test/metasd/FREE/FREE6/FREE6-original/free 6.mdl", &[(OnlyNew, 216), (LinkOnlyOld, 2)], &[NO_NUMBER, AT_THE_START]),
    ("test/metasd/WRLD3-03/wrld3-03.mdl", &[(Total, 109), (Periods, 2)], &[STOCK_INSIDE]),
    ("test/modules_hares_and_foxes/modules_hares_and_foxes.stmx", &[(OnlyNew, 4), (Share, 1), (ModelOnlyNew, 4), (Periods, 14)], &[IN_MODULES]),
    ("test/previous/model.stmx", &[(LinkOnlyOld, 1), (LinkScore, 1)], &[ITSELF, FIRST_STEP]),
    ("test/sdeverywhere/models/initial/initial.mdl", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/sdeverywhere/models/initial/initial.xmile", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/sdeverywhere/models/prune/prune.mdl", &[(LinkOnlyOld, 4)], &[AT_THE_START, NEVER_READ]),
    ("test/sdeverywhere/models/prune/prune.xmile", &[(LinkOnlyOld, 4)], &[AT_THE_START, NEVER_READ]),
    ("test/sdeverywhere/models/sample/sample.mdl", &[(LinkOnlyOld, 3)], &[ITSELF, AT_THE_START]),
    ("test/sdeverywhere/models/sample/sample.xmile", &[(LinkOnlyOld, 3)], &[ITSELF, AT_THE_START]),
    ("test/test-models/samples/bpowers-hares_and_lynxes_modules/model.stmx", &[(OnlyNew, 4), (Share, 1), (ModelOnlyNew, 4), (Periods, 14)], &[IN_MODULES]),
    ("test/test-models/samples/bpowers-hares_and_lynxes_modules/model.xmile", &[(OnlyNew, 4), (Share, 1), (ModelOnlyNew, 4), (Periods, 14)], &[IN_MODULES]),
    ("test/test-models/samples/bpowers-hares_and_lynxes_modules/model_legacy.stmx", &[(OnlyNew, 4), (Share, 1), (ModelOnlyNew, 4), (Periods, 14)], &[IN_MODULES]),
    ("test/test-models/tests/initial_function/test_initial.mdl", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/test-models/tests/initial_function/test_initial.stmx", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/test-models/tests/initial_function/test_initial.xmile", &[(LinkOnlyOld, 1)], &[AT_THE_START]),
    ("test/test-models/tests/sample_if_true/test_sample_if_true.mdl", &[(LinkOnlyOld, 11)], &[ITSELF, AT_THE_START]),
    ("test/test-models/tests/subscript_switching/subscript_switching.mdl", &[(OnlyNew, 84), (Total, 5)], &[NOT_SCORED]),
    ("test/vector_snapshot_operand/vector_snapshot_operand.xmile", &[(LinkOnlyOld, 1), (LinkScore, 5), (LinkSign, 3)], &[AT_THE_START, FIRST_STEP, ELM_MAP]),
    ("test/xmutil_test_models/C-LEARN v77 for Vensim.mdl", &[(LinkOnlyOld, 162), (LinkScore, 4), (LinkSign, 1)], &[AT_THE_START, ITSELF, TWO_WAYS, CLOCK]),
];

/// What the sweep saw: how many models it compared, and in them the loops and
/// periods of the bytecode compiler.
#[derive(Debug, Default)]
struct Swept {
    models: usize,
    loops: usize,
    periods: usize,
    arrayed: usize,
}

/// Whether a model has a conveyor, whose loops the bytecode compiler does not score.
fn has_conveyor(project: &Project) -> bool {
    let mut all = project.models.iter().flat_map(|m| m.variables.iter());
    all.any(|v| match v {
        Variable::Stock(s) => s.compat.conveyor.is_some(),
        _ => false,
    })
}

/// Holds models to the list.
fn sweep(paths: &[String]) -> Swept {
    use rayon::prelude::*;
    let compared = paths.par_iter().filter_map(|path| {
        let project = open(path).filter(|p| !has_conveyor(p))?;
        Some((path, compare(&project)?))
    });
    let compared: Vec<_> = compared.collect();
    let mut wrong = Vec::new();
    let mut swept = Swept::default();
    for (path, of) in &compared {
        swept.models += 1;
        swept.loops += of.loops;
        swept.periods += of.periods;
        swept.arrayed += of.arrayed;
        let listed = EXPECTED.iter().find(|row| row.0 == *path);
        let listed: BTreeMap<What, usize> =
            listed.map_or_else(BTreeMap::new, |row| row.1.iter().copied().collect());
        if of.found != listed {
            let first: Vec<&str> = of.lines.iter().take(6).map(|l| l.as_str()).collect();
            wrong.push(format!(
                "{path}: listed {listed:?}, and differs in {:?}:\n    {}",
                of.found,
                first.join("\n    ")
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} models:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    swept
}

/// Loops of each kind: of stocks, through a lookup, through a function, of arrays
/// each element by itself and through a total, and between modules.
#[test]
fn a_few_models_loops_are_the_same_or_are_listed() {
    let paths = [
        "test/arms_race_3party/arms_race.stmx",
        "test/arrayed_population_ltm/arrayed_population.stmx",
        "test/cross_agg_ltm/cross_agg.stmx",
        "test/cross_element_ltm/cross_element.stmx",
        "test/logistic_growth_ltm/logistic_growth.stmx",
        "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
        "test/test-models/samples/SIR/SIR.mdl",
        "test/test-models/samples/Workforce/workforce.mdl",
        "test/test-models/tests/active_initial_circular/test_active_initial_circular.mdl",
    ];
    let swept = sweep(&paths.map(String::from));
    assert_eq!((swept.models, swept.loops), (paths.len(), 36));
}

#[test]
#[ignore = "every corpus model's loops by both engines; run under the gates profile"]
fn every_corpus_models_loops_are_the_same_or_are_listed() {
    let paths = corpus();
    for (path, ..) in EXPECTED {
        assert!(
            paths.iter().any(|p| p == path),
            "{path} is listed and not there"
        );
    }
    let swept = sweep(&paths);
    // Fewer means that the walk or a reader broke, and that this checks nothing.
    println!("{swept:?}");
    assert!(swept.models >= 390, "{} models", swept.models);
    assert!(swept.loops >= 620, "{} loops", swept.loops);
    assert!(swept.periods >= 1_300, "{} periods", swept.periods);
    assert!(swept.arrayed >= 300, "{} links of arrays", swept.arrayed);
}
