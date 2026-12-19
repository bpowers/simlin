// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The feedback loops of whole models, as a host asks for them
//! (`simlin_engine::loops`): what Stella says of one, and what is known of
//! C-LEARN's and World3's.

use std::collections::HashMap;

use simlin_engine::loops::{LoopAnalysis, LoopPolarity, LoopSummary, analyze};
use simlin_engine::simulation::Compilation;

use crate::two_engines::open;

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
    let list = analysis.by_family();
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
    let list = analysis.by_element();
    assert_eq!((list.loops.len(), list.partitions.len()), (153, 15));

    let mut wrong = Vec::new();
    for (rank, row) in CLEARN_LEADING_LOOPS.iter().enumerate() {
        for &(element, want_peak, want_mean) in row.shares {
            let at = format!("{} at {element}", row.name);
            let nodes: Vec<String> = row.path.iter().map(|v| format!("{v}[{element}]")).collect();
            let is_it = |l: &&LoopSummary| same_cycle(&l.variables(), &nodes);
            let Some(found) = list.loops.iter().find(is_it) else {
                wrong.push(format!("{at}: not among the loops told"));
                continue;
            };
            let (peak, mean) = peak_and_mean_share(found);
            println!(
                "{at}: {:?} with peak share {peak:.4}, mean share {mean:.4}",
                found.polarity
            );
            // The loops of its partition before it are the rows above its own.
            let before = list.loops.iter().take_while(|l| l.id != found.id);
            let before = before.filter(|l| l.partition == found.partition).count();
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
    let list = analysis.by_family();
    assert_eq!(list.loops.len(), 200);
    let aging = |l: &&LoopSummary| l.variables().iter().any(|v| v == "maturation_14_to_15");
    let peaks = list.loops.iter().filter(aging);
    let peak = peaks.map(|l| peak_and_mean_share(l).0).fold(0.0, f64::max);
    assert!(peak > 0.2, "{peak}");
}
