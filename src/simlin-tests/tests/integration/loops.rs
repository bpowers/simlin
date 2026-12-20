// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The feedback loops of whole models, as a host asks for them
//! (`simlin_engine::loops`): what Stella says of one, and what is known of
//! C-LEARN's and World3's.

use std::collections::HashMap;

use simlin_base::datamodel::{LoopMetadata, Project, Variable};
use simlin_engine::loops::{
    LinkPolarity, LoopAnalysis, LoopPolarity, LoopSummary, analyze, links_of,
};
use simlin_engine::simulation::{Compilation, Simulation};
use simlin_engine::test_common::TestProject;

use crate::corpus::{corpus, open};

fn loops_of(path: &str) -> LoopAnalysis {
    let project = open(path).expect("the model opens");
    let main = &project.default_model().expect("it has a model").name;
    let analysis = analyze(&Compilation::new(&project, main), None);
    assert_eq!(analysis.error, None);
    analysis
}

/// Stella's own table of a logistic growth model's loops, in percent.
///
/// It gives what happened from `t` to `t + dt` at `t`, where a run here has it at
/// `t + dt`, when it is known, so each column is read a row later. Its first
/// column is all zeros, which is no score.
#[test]
fn the_shares_are_stellas() {
    let table = std::fs::read_to_string("../../test/logistic_growth_ltm/ltm_results.tsv");
    let table = table.expect("Stella's table");
    let mut theirs: HashMap<&str, Vec<f64>> = HashMap::new();
    for line in table.lines().skip(1) {
        let mut cells = line.split('\t');
        let id = cells.next().expect("a name").trim();
        let shares = cells.map(|c| c.trim().parse::<f64>().expect("a number") / 100.0);
        theirs.insert(id, shares.collect());
    }
    assert_eq!(theirs.len(), 2);
    let analysis = loops_of("test/logistic_growth_ltm/logistic_growth.stmx");
    let list = analysis.list();
    assert_eq!(list.loops.len(), 2);
    for l in &list.loops {
        // Stella numbers the loops of each sign by themselves.
        let stella = &theirs[&format!("{}1", &l.id[..1])[..]];
        assert_eq!(l.share.len(), stella.len());
        // The table has a percentage to three digits or two places, and is off by
        // one in the last at some.
        for (t, (ours, theirs)) in l.share[2..].iter().zip(&stella[1..]).enumerate() {
            let apart = (ours - theirs).abs();
            let digits = 0.0101 * theirs.abs().max(0.01);
            assert!(
                apart <= digits,
                "{} at {}: {ours} and {theirs}",
                l.id,
                t + 2
            );
        }
    }
}

/// One of the loops that lead C-LEARN's run, and what loop analysis reports of
/// it at each element of the climate-sensitivity dimension it runs over.
struct LeadingLoop {
    /// What the loop does, for a failure to say.
    name: &'static str,
    polarity: LoopPolarity,
    /// The variables it runs through, in order.
    path: &'static [&'static str],
    /// For each element: the largest share of its partition's loop scores the
    /// loop reaches over the run, and its mean share.
    shares: &'static [(&'static str, f64, f64)],
}

/// The three loops with the largest mean share of their partition, strongest
/// first. C-LEARN runs its carbon cycle once per climate sensitivity, so each
/// is one loop per element, in that element's partition.
const CLEARN_LEADING_LOOPS: &[LeadingLoop] = &[
    LeadingLoop {
        name: "the mixed layer takes up carbon",
        polarity: LoopPolarity::Balancing,
        path: &[
            "c_in_mixed_layer",
            "flux_atm_to_ocean",
            "c_in_mixed_layer_net_flow",
        ],
        shares: &[
            ("deterministic", 0.7648, 0.2043),
            ("high_2xco2_sensitivity", 0.7535, 0.2130),
            ("low_2xco2_sensitivity", 0.7530, 0.2009),
        ],
    },
    LeadingLoop {
        name: "warming slows the biomass's uptake of carbon",
        polarity: LoopPolarity::Balancing,
        path: &[
            "total_radiative_forcing",
            "heat_in_atmosphere_and_upper_ocean_net_flow",
            "heat_in_atmosphere_and_upper_ocean",
            "temperature_change_from_preindustrial",
            "effect_of_warming_on_c_flux_to_biomass",
            "flux_atm_to_biomass",
            "c_in_biomass",
            "flux_biomass_to_humus",
            "c_in_humus",
            "flux_humus_to_atmosphere",
            "c_in_atmosphere",
            "co2_radiative_forcing",
        ],
        shares: &[
            ("deterministic", 0.6706, 0.0866),
            ("high_2xco2_sensitivity", 0.7127, 0.0877),
            ("low_2xco2_sensitivity", 0.6288, 0.0799),
        ],
    },
    LeadingLoop {
        name: "carbon cycles through biomass and humus",
        polarity: LoopPolarity::Reinforcing,
        path: &[
            "flux_biomass_to_humus",
            "c_in_humus",
            "flux_humus_to_atmosphere",
            "c_in_atmosphere",
            "flux_atm_to_biomass",
            "c_in_biomass",
        ],
        shares: &[
            ("deterministic", 0.6148, 0.0696),
            ("high_2xco2_sensitivity", 0.5579, 0.0686),
            ("low_2xco2_sensitivity", 0.4969, 0.0711),
        ],
    },
];

/// How far a share may be from its row: a hundredth of it.
///
/// Loose on purpose. The test is for a change that breaks the search -- a link
/// score zeroed, a loop lost, a read of the wrong element -- and each moves a share
/// by far more. A tight pin would also be one platform's: the scores run through
/// `^` and `EXP`, and std documents the precision of `f64::powf` and its kin as
/// varying by platform.
const SHARE_TOLERANCE: f64 = 0.01;

/// Whether two node sequences are one cycle, wherever each starts.
fn same_cycle(a: &[String], b: &[String]) -> bool {
    a.len() == b.len()
        && (0..a.len().max(1)).any(|k| a.iter().cycle().skip(k).take(a.len()).eq(b.iter()))
}

/// The largest share of its partition that a loop reaches, and its mean share over
/// the run's saved steps.
fn peak_and_mean_share(of: &LoopSummary) -> (f64, f64) {
    let shares = || of.share.iter().map(|share| share.abs());
    let peak = shares().fold(0.0, f64::max);
    (peak, shares().sum::<f64>() / of.share.len() as f64)
}

/// The loops that lead C-LEARN's run are the ones the table lists, in its order,
/// with the polarities and the shares it gives.
///
/// A leading loop's share is its score against the scores of the 47 loops of its
/// partition, so a row moves when a link score on any of them is lost or read from
/// the wrong place. A failure lists every row that moved. To make the table again,
/// run with `--nocapture` and read the shares the test prints:
///     scripts/gates.sh --nocapture clearn_leading_loops_keep_their_shares
#[test]
#[ignore = "C-LEARN compiled, run and searched for its loops; run under the gates profile"]
fn clearn_leading_loops_keep_their_shares() {
    let analysis = loops_of("test/xmutil_test_models/C-LEARN v77 for Vensim.mdl");
    assert!(analysis.is_complete());
    assert_eq!(analysis.counts(), (162, 153));
    let list = analysis.list();
    assert_eq!((list.loops.len(), list.is_whole()), (39, true));
    let mut each: Vec<&LoopSummary> = Vec::new();
    for l in &list.loops {
        each.extend(if l.loops == 1 {
            vec![l]
        } else {
            l.elements.iter().collect()
        });
    }
    each.sort_by(|a, b| b.mean.total_cmp(&a.mean));
    assert_eq!(each.len(), 153);

    let mut wrong = Vec::new();
    for (rank, row) in CLEARN_LEADING_LOOPS.iter().enumerate() {
        for &(element, want_peak, want_mean) in row.shares {
            let at = format!("{} at {element}", row.name);
            let nodes: Vec<String> = row.path.iter().map(|v| format!("{v}[{element}]")).collect();
            let is_it = |l: &&LoopSummary| same_cycle(&l.variables(), &nodes);
            let Some(found) = each.iter().copied().find(is_it) else {
                wrong.push(format!("{at}: not among the loops told"));
                continue;
            };
            let (peak, mean) = peak_and_mean_share(found);
            println!(
                "{at}: {:?} with peak share {peak:.4}, mean share {mean:.4}",
                found.polarity
            );
            // The loops that it competes with and that come before it are the rows
            // above its own.
            let before = each.iter().take_while(|l| l.id != found.id);
            let before = before.filter(|l| l.group == found.group).count();
            if before != rank {
                wrong.push(format!(
                    "{at}: number {} in its partition, not {}",
                    before + 1,
                    rank + 1
                ));
            }
            if found.polarity != row.polarity {
                wrong.push(format!(
                    "{at}: {:?}, not {:?}",
                    found.polarity, row.polarity
                ));
            }
            for (what, got, want) in [("peak", peak, want_peak), ("mean", mean, want_mean)] {
                if (got - want).abs() > SHARE_TOLERANCE * want {
                    wrong.push(format!("{at}: {what} share {got:.4}, not {want}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "C-LEARN's leading loops are not the table's:\n  {}",
        wrong.join("\n  ")
    );
}

/// Every one of World3's loops is looked at, and those told are the ones that say
/// most: a loop of births and aging, which holds a quarter of what goes on at its
/// largest and little on average, is among them.
#[test]
#[ignore = "World3 run and its 150,000 loops scored; run under the gates profile"]
fn every_loop_of_world3_is_looked_at() {
    let analysis = loops_of("test/metasd/WRLD3-03/wrld3-03.mdl");
    assert!(analysis.is_complete());
    assert_eq!(analysis.counts(), (150_827, 2_592));
    let list = analysis.list();
    assert_eq!(list.loops.len(), 200);
    let aging = |l: &&LoopSummary| l.variables().iter().any(|v| v == "maturation_14_to_15");
    let peaks = list.loops.iter().filter(aging);
    let peak = peaks.map(|l| peak_and_mean_share(l).0).fold(0.0, f64::max);
    assert!(peak > 0.2, "{peak}");
}

/// A run too long to score each of its rows for so many loops has scores at every
/// other one, and says so. Its shares are at the times they were all the same, so a
/// lead changes hands when it does.
#[test]
#[ignore = "seven million scores; run under the gates profile"]
fn a_long_run_is_scored_at_some_of_its_rows_and_at_the_right_times() {
    let elements: Vec<String> = (0..120).map(|i| format!("e{i}")).collect();
    let elements: Vec<&str> = elements.iter().map(|e| &e[..]).collect();
    let project = TestProject::new("long")
        .with_sim_time(0.0, 800.0, 0.04)
        .named_dimension("r", &elements)
        .array_stock("pop[r]", "10", &["births"], &["deaths"], None)
        .array_flow("births[r]", "pop * 0.02", None)
        .array_flow("deaths[r]", "pop * pop / 50000", None)
        .build_datamodel();
    let analysis = analyze(&Compilation::new(&project, "main"), None);
    assert_eq!((analysis.every, analysis.time.len()), (2, 20_001));
    let list = analysis.list();
    assert_eq!(list.loops.len(), 2);
    assert!(list.loops.iter().all(|l| l.share.len() == 20_001));
    // The people grow to a thousand, and the deaths that hold them there do more
    // than the births once there are half as many.
    let half = 99.0_f64.ln() / 0.02;
    let led: Vec<f64> = list.periods.iter().map(|p| p.end).collect();
    assert_eq!(led.len(), 2);
    assert!(
        (led[0] - half).abs() < 1.0 && led[1] == 800.0,
        "{led:?} {half}"
    );
    let simulation = Simulation::compile(&project, "main").expect("it compiles");
    let mut run = simulation.run().expect("it runs");
    run.run_to_end().expect("it runs");
    let links = links_of(&run.history().expect("it has one")).expect("links");
    assert!(links.every > 1);
    for link in &links.links {
        assert_eq!(link.score.as_ref().map(Vec::len), Some(20_001));
    }
}

/// A model of an epidemic whose tests are leaks of its conveyors has too many loops to
/// list those of its structure. The simplest that have no score are listed with the
/// run's all the same, and any that the model names, each under a number of its own.
#[test]
fn the_simplest_loops_without_a_score_are_listed_of_a_large_model() {
    let mut project = open("test/conveyors/covid19_severity.stmx").expect("the model opens");
    let main = project.default_model_name().to_string();
    let named = [
        "asymptomatic_testing",
        "effective_asymptomatic_test_rate",
        "testing_not_contagious",
        "testing_positive",
        "recent_testing_positive",
    ];
    let model = &mut project.models[0];
    let mut uids = Vec::new();
    model.variables.rewrite(|all| {
        for (v, n) in all.iter_mut().zip(1..) {
            if named.contains(&&*simlin_base::canonicalize(v.get_ident())) {
                uids.push(n);
            }
            match v {
                Variable::Stock(s) => s.uid = Some(n),
                Variable::Flow(f) => f.uid = Some(n),
                Variable::Aux(a) => a.uid = Some(n),
                Variable::Module(m) => m.uid = Some(n),
            }
        }
    });
    assert_eq!(uids.len(), named.len());
    model.loop_metadata = vec![LoopMetadata {
        uids,
        deleted: false,
        name: "Tracing".to_string(),
        description: String::new(),
    }];
    let run = analyze(&Compilation::new(&project, &main), None);
    assert!(run.has_scores() && run.leaves_out_unscored());
    let list = run.list();
    let (scored, others): (Vec<&LoopSummary>, _) = list.loops.iter().partition(|l| l.is_scored());
    assert_eq!((scored.len(), others.len(), list.total), (17, 20, None));
    let tracing = others.iter().find(|l| l.name.as_deref() == Some("Tracing"));
    let tracing = tracing.expect("it has a name");
    assert_eq!(
        tracing.not_scored.as_deref(),
        Some("passes a leak fraction")
    );
    let deaths = others
        .iter()
        .find(|l| l.variables()[0] == "contagious_deaths");
    let deaths = deaths.expect("those who die leave");
    assert_eq!(deaths.not_scored.as_deref(), Some("passes a leak"));
    assert_eq!(
        (deaths.polarity, deaths.loops),
        (LoopPolarity::Balancing, 4)
    );
    let numbers: std::collections::BTreeSet<&str> = list.loops.iter().map(|l| &l.id[1..]).collect();
    assert_eq!(numbers.len(), list.loops.len());
    for l in &list.loops {
        assert!(
            l.id.starts_with(['r', 'b', 'u']),
            "it is of the run: {}",
            l.id
        );
        assert_eq!(run.find(&l.id).as_ref().map(|l| &l.chain), Ok(&l.chain));
    }
}

/// A model whose file gives fourteen loops their names, by the numbers of their
/// variables: each is the name of a loop that did something, and a share that turns
/// round goes through nothing on the way. One that only changed its sign from one row
/// to the next would be a mistake in the sign.
#[test]
fn every_loop_that_a_file_names_is_there() {
    let file = std::fs::File::open("../../test/hero_culture_ltm/hero_culture.sd.json");
    let project = simlin_formats::json::Project::from_reader(file.expect("the model"));
    let project: Project = project.expect("it reads").into();
    let named = &project.default_model().expect("a model").loop_metadata;
    // Four of them have one name.
    let mut named: Vec<&String> = named.iter().map(|l| &l.name).collect();
    named.sort();
    assert_eq!(named.len(), 14);
    assert!(simlin_engine::simulation::loop_advice(&project).is_empty());
    let analysis = analyze(&Compilation::new(&project, "main"), None);
    let list = analysis.list();
    let mut told: Vec<&String> = list.loops.iter().filter_map(|l| l.name.as_ref()).collect();
    told.sort();
    assert_eq!(told, named);
    for l in &list.loops {
        assert!(l.name.is_none() || l.has_acted(), "{l:?}");
        for (t, pair) in l.share.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let is_flipped = a * b < 0.0 && (0.5..2.0).contains(&(a / b).abs());
            assert!(!is_flipped, "{} is {a} at {t} and then {b}", l.id);
        }
    }
}

/// How many links and loops of a model have a sign without a run, how many have
/// none, and each whose sign a run shows to be another, or to be both.
#[derive(Default)]
struct Signs {
    stated: usize,
    unknown: usize,
    wrong: Vec<String>,
}

impl Signs {
    fn add(&mut self, what: String, stated: Option<bool>, shown: Option<Option<bool>>) {
        let Some(sign) = stated else {
            self.unknown += 1;
            return;
        };
        self.stated += 1;
        if let Some(shown) = shown
            && shown != Some(sign)
        {
            self.wrong.push(format!("{what} {stated:?} and {shown:?}"));
        }
    }
}

fn signs_of(path: &str) -> Option<Signs> {
    let project = open(path)?;
    let main = &project.default_model()?.name;
    let simulation = Simulation::compile(&project, main).ok()?;
    let mut run = simulation.run().ok()?;
    run.run_to_end().ok()?;
    let mut signs = Signs::default();
    let plus = |p: LinkPolarity| match p {
        LinkPolarity::Positive => Some(true),
        LinkPolarity::Negative => Some(false),
        LinkPolarity::Unknown => None,
    };
    let shown = links_of(&run.history()?).ok()?.links;
    for (stated, shown) in simulation.links().ok()?.iter().zip(&shown) {
        assert_eq!((&stated.from, &stated.to), (&shown.from, &shown.to));
        let acts = shown.score.iter().flatten().any(|s| *s != 0.0);
        let what = format!("{} -> {}", stated.from, stated.to);
        signs.add(
            what,
            plus(stated.polarity),
            acts.then(|| plus(shown.polarity)),
        );
    }
    let plus = |p: LoopPolarity| match p {
        LoopPolarity::Reinforcing => Some(true),
        LoopPolarity::Balancing => Some(false),
        _ => None,
    };
    let shown = run.loops(&simulation).ok()?;
    for l in simulation.loops().ok()?.list().loops {
        let shown = shown
            .find(&l.id)
            .ok()
            .filter(|l| l.share.iter().any(|s| *s != 0.0));
        let what = l.variables().join(" > ");
        signs.add(what, plus(l.polarity), shown.map(|l| plus(l.polarity)));
    }
    Some(signs)
}

/// A sign that is stated of a model before it runs is the one that every run
/// shows: over the corpus no link and no loop has another in the model's own.
#[test]
#[ignore = "every corpus model run; run under the gates profile"]
fn a_sign_stated_without_a_run_holds_in_the_run() {
    use rayon::prelude::*;
    let paths = corpus();
    let of = paths.par_iter().filter_map(|p| Some((p, signs_of(p)?)));
    let of: Vec<(&String, Signs)> = of.collect();
    let (stated, unknown) = of
        .iter()
        .fold((0, 0), |sum, (_, s)| (sum.0 + s.stated, sum.1 + s.unknown));
    println!(
        "{} models, {stated} signs and {unknown} without one",
        of.len()
    );
    let wrong: Vec<String> = of
        .iter()
        .filter(|(_, s)| !s.wrong.is_empty())
        .map(|(path, s)| {
            format!(
                "{path}: {} of {}, such as {}",
                s.wrong.len(),
                s.stated,
                s.wrong[0]
            )
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} models:\n  {}",
        wrong.len(),
        wrong.join("\n  ")
    );
    assert!(
        of.len() >= 390 && stated >= 2_900,
        "{} models, {stated} signs",
        of.len()
    );
}
