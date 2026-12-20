// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What loops are called, and which are listed as one. That they are the loops of
//! the model with the scores they should have is held in simlin-compiler, and
//! against the bytecode compiler's over the corpus in simlin-tests
//! (`two_engines_loops`).

use super::*;
use crate::test_common::TestProject;

fn simulation(project: &datamodel::Project) -> Simulation {
    let compilation = Compilation::new(project, "main");
    compilation.simulation().expect("it compiles")
}

/// The loops of a run that was given some numbers from the start.
#[track_caller]
fn loops_given(of: &TestProject, given: &[(&str, f64)]) -> LoopAnalysis {
    let simulation = simulation(&of.build_datamodel());
    let mut run = simulation.run().unwrap();
    for (name, value) in given {
        let name = simlin_base::common::Ident::new(name);
        run.set_value(&name, *value).unwrap();
    }
    run.run_to_end().unwrap();
    run.loops(&simulation).unwrap()
}

#[track_caller]
fn loops_of(of: &TestProject) -> LoopAnalysis {
    loops_given(of, &[])
}

/// Each as its id and its variables.
fn told(loops: &[LoopSummary]) -> Vec<String> {
    let of = |l: &LoopSummary| format!("{}: {}", l.id, l.variables().join(" "));
    let mut all: Vec<String> = loops.iter().map(of).collect();
    all.sort();
    all
}

/// A population that grows to a limit.
fn crowded() -> TestProject {
    TestProject::new("crowded")
        .with_sim_time(0.0, 30.0, 0.25)
        .aux("rate", "0.4", None)
        .stock("people", "10", &["births"], &["deaths"], None)
        .flow("births", "people * rate", None)
        .flow("deaths", "people * people * 0.0004", None)
}

/// The same for each region, one of which begins at its limit and stays there.
fn regions() -> TestProject {
    TestProject::new("regions")
        .with_sim_time(0.0, 30.0, 0.25)
        .named_dimension("region", &["north", "south", "west"])
        .array_with_ranges(
            "first[region]",
            vec![("north", "10"), ("south", "100"), ("west", "1000")],
        )
        .array_stock("people[region]", "first", &["births"], &["deaths"], None)
        .array_flow("births[region]", "people * 0.4", None)
        .array_flow("deaths[region]", "people * people * 0.0004", None)
}

/// Regions that share one limit.
fn shared() -> TestProject {
    TestProject::new("shared")
        .with_sim_time(0.0, 30.0, 0.25)
        .named_dimension("region", &["north", "south"])
        .array_stock("people[region]", "10", &["births"], &["deaths"], None)
        .array_flow("births[region]", "people * 0.4", None)
        .array_flow("deaths[region]", "people * SUM(people[*]) * 0.0004", None)
}

/// `n` stocks that all feed each other or hold each other back.
fn all_to_all(n: usize) -> TestProject {
    let project = TestProject::new("dense").with_sim_time(0.0, 5.0, 1.0);
    (0..n).fold(project, |project, i| {
        let others = (0..n).filter(|&j| j != i);
        let sum: Vec<String> = others
            .map(|j| format!("s{j} * {}0.0{}", ["", "-"][j % 2], 2 + (i + 2 * j) % 3))
            .collect();
        let (stock, flow) = (format!("s{i}"), format!("f{i}"));
        project
            .stock(&stock, "10", &[&flow], &[], None)
            .flow(&flow, &sum.join(" + "), None)
    })
}

/// The loops of a model have their ids from its structure, and a run's are those,
/// whatever numbers it is given and whichever of them act in it.
#[test]
fn an_id_is_the_same_loop_in_every_run() {
    let structure = simulation(&crowded().build_datamodel()).loops().unwrap();
    assert!(!structure.has_scores() && structure.is_complete());
    let by_structure = structure.list();
    // The people are squared in what holds them back, and nothing in the equations
    // says that they are not below zero, so what that loop is waits for a run.
    let by_equations = ["r2: births people", "u1: deaths people"];
    assert_eq!(told(&by_structure.loops), by_equations);
    let known = |l: &LoopSummary| (l.polarity, l.polarity_confidence);
    let known: Vec<_> = by_structure.loops.iter().map(known).collect();
    let (none, up) = (LoopPolarity::Undetermined, LoopPolarity::Reinforcing);
    assert_eq!(known, [(none, 0.0), (up, 1.0)]);
    assert!(by_structure.periods.is_empty());
    assert!(by_structure.loops.iter().all(|l| l.share.is_empty()));

    let run = loops_of(&crowded());
    assert!(run.has_scores() && run.is_complete() && run.counts() == (2, 2));
    let all = ["b1: deaths people", "r2: births people"];
    let list = run.list();
    assert_eq!(told(&list.loops), all);
    let is_one = |l: &LoopSummary| l.has_acted() && l.loops == 1 && l.elements.is_empty();
    assert!(list.loops.iter().all(is_one));

    // With a rate below zero the loop of the births holds the people back. It has
    // the same number, by which it is found whatever it was elsewhere, and the
    // letter of what it is here.
    let other = loops_given(&crowded(), &[("rate", -0.4)]);
    let births = other.find("r2").unwrap();
    assert_eq!(births.variables(), ["births", "people"]);
    assert_eq!(births.polarity, LoopPolarity::Balancing);
    assert_eq!(births.id, "b2");
    assert_eq!(other.find("b2"), Ok(births));
    let both = ["b1: deaths people", "b2: births people"];
    let list = other.list();
    assert_eq!(told(&list.loops), both);
    let led = list.periods;
    assert!(led.iter().all(|p| p.dominant_loops == ["b2"]), "{led:?}");

    // Without births their loop does nothing. It is listed last, with nothing to
    // its share.
    let none = loops_given(&crowded(), &[("rate", 0.0)]);
    let list = none.list();
    let last = &list.loops[1];
    assert_eq!(
        (&last.id[..], last.mean, last.partition),
        ("r2", 0.0, Some(0))
    );
    assert_eq!((&last.share, last.has_acted()), (&vec![0.0; 121], false));
    assert_eq!(last.polarity, LoopPolarity::Reinforcing, "by its structure");
    assert_eq!((list.total, list.is_whole()), (Some(2), true));
    assert!(list.loops[0].id == "b1" && list.loops[0].has_acted());
}

/// The periods of a list are by the times of the rows, and each partition's.
#[test]
fn periods_begin_and_end_at_the_rows_times() {
    let mut project = crowded().build_datamodel();
    // The rows are not evenly spaced, so that a time counted in save steps from
    // the start would be at no row's.
    project.sim_specs.save_step = Some(datamodel::Dt::Dt(0.3));
    let specs = simlin_base::results::Specs::from(&project.sim_specs);
    let rows: Vec<f64> = (0..specs.n_chunks as u64)
        .map(|row| specs.time_at(specs.saved_row_step(row) as u64))
        .collect();
    let analysis = analyze(&Compilation::new(&project, "main"), None);
    assert_eq!(analysis.time, rows);
    let periods = analysis.list().periods;
    let led: Vec<&[String]> = periods.iter().map(|p| &p.dominant_loops[..]).collect();
    assert_eq!(led, [["r2".to_string()], ["b1".to_string()]]);
    assert_eq!(
        (periods[0].start, periods[1].end),
        (rows[1], rows[rows.len() - 1])
    );
    let at = |time: f64| rows.iter().position(|&t| t == time);
    let (end, start) = (at(periods[0].end), at(periods[1].start));
    assert!(end.is_some() && end.map(|e| e + 1) == start);
}

/// Elements that go their own way are one line, with the mean of what those that
/// act do, and in it each by itself, those that never acted last.
#[test]
fn separate_elements_are_one_line_with_each_in_it() {
    let run = loops_of(&regions());
    let list = run.list();
    let both = ["b1: deaths people", "r2: births people"];
    assert_eq!(told(&list.loops), both);
    let stocks = ["people[north]", "people[south]", "people[west]"];
    assert_eq!(list.partitions.len(), 1);
    assert!(list.partitions[0].stocks == stocks[..2] && !list.partitions[0].meets);
    assert_eq!(list.partitions[0].loop_count, 2);
    assert!(list.loops.iter().all(|l| l.loops == 3));

    let of = |id: &str| list.loops.iter().find(|l| l.id == id).unwrap();
    assert_eq!(
        told(&of("r2").elements),
        [
            "r2[north]: births[north] people[north]",
            "r2[south]: births[south] people[south]",
            "r2[west]: births[west] people[west]",
        ]
    );
    // The west stands still, so its loops never act, and are known all the same:
    // by what the equations say, which leaves open what its deaths would do.
    assert_eq!(
        told(&of("b1").elements),
        [
            "b1[north]: deaths[north] people[north]",
            "b1[south]: deaths[south] people[south]",
            "u1[west]: deaths[west] people[west]",
        ]
    );
    assert!(run.has_every_loop_of_the_model());
    // What one element does is measured against what else is of that element, and
    // when each led is to be had of those alone.
    assert!(list.loops.iter().all(|l| l.group.is_none()));
    for place in ["north", "south"] {
        let (births, deaths) = (format!("r2[{place}]"), format!("b1[{place}]"));
        let own = |family: &str, id: &str| {
            let mut all = of(family).elements.iter();
            all.find(|l| l.id == id).unwrap()
        };
        let both = [own("r2", &births), own("b1", &deaths)];
        assert!(both[0].group.is_some() && both[0].group == both[1].group);
        let led = run.periods(&both).into_iter().map(|p| p.dominant_loops);
        assert_eq!(led.collect::<Vec<_>>(), [[births], [deaths]]);
    }
    let of_births = |i: usize| of("r2").elements[i].group;
    assert_ne!(of_births(0), of_births(1));
    for l in &list.loops {
        let [strong, weak, idle] = &l.elements[..] else {
            panic!("{:?}", l.elements)
        };
        assert!(strong.mean >= weak.mean && strong.has_acted() && weak.has_acted());
        assert_eq!((&idle.share, idle.mean), (&vec![0.0; 121], 0.0));
        for one in &l.elements {
            assert_eq!((one.loops, one.partition), (1, l.partition));
            assert!(one.elements.is_empty());
            let found = run.find(&one.id).unwrap();
            assert_eq!((&found.score, &found.share), (&one.score, &one.share));
        }
        for t in 0..121 {
            let mean = |of: fn(&LoopSummary) -> &Vec<f64>| (of(strong)[t] + of(weak)[t]) / 2.0;
            assert!((l.share[t] - mean(|l| &l.share)).abs() < 1e-12);
            assert!((l.score[t] - mean(|l| &l.score)).abs() < 1e-12);
        }
    }
}

/// Of a run at rest it is said why no loop has a score, and of no other.
#[test]
fn a_run_at_rest_says_that_no_loop_was_active() {
    let seeks = |first: &str| {
        TestProject::new("seeks")
            .with_sim_time(0.0, 10.0, 1.0)
            .stock("level", first, &["inflow"], &[], None)
            .flow("inflow", "(100 - level) / 5", None)
    };
    let rests = loops_of(&seeks("100"));
    assert!(
        rests
            .note()
            .is_some_and(|n| n.contains("No loop was active"))
    );
    let listed = rests.list();
    assert_eq!(told(&listed.loops), ["b1: inflow level"]);
    assert!(listed.loops[0].share.iter().all(|s| *s == 0.0));
    assert_eq!(loops_of(&seeks("50")).note(), None);
    // Of what was not run there is nothing to say of a run, nor of a model that has
    // no loops.
    let project = seeks("100").build_datamodel();
    let model = Compilation::new(&project, "main").loops().unwrap();
    assert_eq!(model.note(), None);
    let none = TestProject::new("none").with_sim_time(0.0, 3.0, 1.0);
    assert_eq!(loops_of(&none.aux("a", "1", None)).note(), None);
}

/// Places that have nothing to do with each other, each with a rate at which its
/// people are born and one at which they die.
fn apart(places: &[(&str, f64, f64)]) -> TestProject {
    let names: Vec<&str> = places.iter().map(|p| p.0).collect();
    let numbers: Vec<_> = places
        .iter()
        .map(|p| (p.1.to_string(), p.2.to_string()))
        .collect();
    let rate = |of: fn(&(String, String)) -> &String| {
        let each = names.iter().zip(&numbers);
        each.map(|(name, n)| (*name, of(n).as_str()))
            .collect::<Vec<_>>()
    };
    TestProject::new("apart")
        .with_sim_time(0.0, 10.0, 1.0)
        .named_dimension("place", &names)
        .array_with_ranges("rate[place]", rate(|n| &n.0))
        .array_with_ranges("loss[place]", rate(|n| &n.1))
        .array_stock("people[place]", "100", &["births"], &["deaths"], None)
        .array_flow("births[place]", "people * rate", None)
        .array_flow("deaths[place]", "people * loss", None)
}

/// The mean of places that go their own way can have a leader that is true of none
/// of them, and then it is said beside it what led in which.
#[test]
fn where_elements_have_other_leaders_it_is_said_what_led_in_which() {
    let said = |places: &[(&str, f64, f64)]| {
        let periods = loops_of(&apart(places)).list().periods;
        let of = |p: &DominantPeriod| (p.dominant_loops.join(" "), p.elements_differ.clone());
        periods.iter().map(of).collect::<Vec<_>>()
    };
    let says = |led: &str, differ: &str| vec![(led.to_string(), Some(differ.to_string()))];
    let (grows, shrinks) = ((0.3, 0.05), (0.05, 0.2));
    let place = |name: &'static str, (rate, loss): (f64, f64)| (name, rate, loss);
    let two = [place("north", grows), place("south", shrinks)];
    assert_eq!(said(&two), says("r2", "r2 in north; b1 in south"));
    // Where all of them agree there is nothing more to say, however much more one
    // does than the other.
    let same = [place("north", grows), place("south", (0.4, 0.3))];
    assert_eq!(said(&same), [("r2".to_string(), None)]);
    // One that stands still is led by nothing.
    let still = [place("north", grows), place("south", (0.0, 0.0))];
    assert_eq!(said(&still), [("r2".to_string(), None)]);
    let many: Vec<_> = ["a", "b", "c", "d", "e"].map(|p| place(p, shrinks)).into();
    let many = [&two[..], &many].concat();
    let differ = "b1 in south, a, b and 3 more; r2 in north";
    assert_eq!(said(&many), says("b1", differ));
}

/// What led in an element over some rows is what led there for half of the time or
/// more, and elements differ where no loop is that in all of them.
#[test]
fn an_element_is_led_by_what_led_there_for_long() {
    let one = |of, variables, group, share| ElementLoop {
        of,
        group: Some(group),
        variables,
        share,
    };
    let of = |loops: Vec<ElementLoop>| Elements::new(loops.into_iter());
    let led = |of: usize, elements: &[&str]| LedIn {
        of,
        elements: elements.iter().map(|e| e.to_string()).collect(),
    };
    let (up, down) = ([0.9; 4], [-0.1; 4]);
    let (early, late) = ([0.9, 0.9, 0.9, 0.4], [-0.1, -0.1, -0.1, -0.6]);
    let elements = of(vec![
        one(0, vec!["x[a,k]"], 0, &up),
        one(1, vec!["x[a,k]"], 0, &down),
        one(0, vec!["x[b,k]"], 1, &early),
        one(1, vec!["x[b,k]"], 1, &late),
    ]);
    assert_eq!(elements.leaders(0..4), []);
    let differ = [led(0, &["a,k"]), led(1, &["b,k"])];
    assert_eq!(elements.leaders(3..4), differ);
    assert_eq!(elements.leaders(4..9), []);

    // Two that lead together are each a leader, so that one that has the first
    // alone and one that has the second do not have the same, and one with both
    // has the same as either.
    let (half, less) = ([0.4; 4], [0.35; 4]);
    let both = || {
        vec![
            one(0, vec!["x[a]"], 0, &less),
            one(1, vec!["x[a]"], 0, &half),
        ]
    };
    let with = |of: usize| one(of, vec!["x[b]"], 1, &up);
    let third = one(1, vec!["x[c]"], 2, &up);
    assert_eq!(of([both(), vec![with(0)]].concat()).leaders(0..4), []);
    assert_eq!(of([both(), vec![with(1)]].concat()).leaders(0..4), []);
    let all = of([both(), vec![with(0), third]].concat());
    assert_eq!(all.leaders(0..4), [led(1, &["a", "c"]), led(0, &["b"])]);

    // An element is called by what all its variables have, and by each where they
    // have nothing in common; one loop at two places of it is one there.
    let part = [0.3; 4];
    let coupled = of(vec![
        one(0, vec!["old[a,x]", "all[a]"], 0, &part),
        one(0, vec!["old[a,y]", "all[a]"], 0, &part),
        one(1, vec!["old[c]", "old[d]", "rate"], 1, &up),
    ]);
    assert_eq!(coupled.leaders(0..4), [led(0, &["a"]), led(1, &["c > d"])]);

    // Only so many are told by name.
    let names = ["a", "b", "c", "d", "e"];
    let many: Vec<LedIn> = (0..5).map(|l| led(l, &names[l..=l])).collect();
    let told = led_in(&many, |l| format!("r{l}")).unwrap();
    assert_eq!(told, "r0 in a; r1 in b; r2 in c; others in 2 more");
}

/// Where elements meet in a total none of their loops is said to lead: each is a
/// small part of what limits them all.
#[test]
fn no_loop_leads_where_elements_meet_in_a_total() {
    let run = loops_of(&shared());
    let list = run.list();
    assert_eq!(
        list.loops.len(),
        3,
        "births, deaths by the people, and by the total"
    );
    let sizes = |l: &LoopSummary| (l.loops == 2 || l.loops == 4) && l.elements.len() == l.loops;
    assert!(list.loops.iter().all(sizes), "{:?}", told(&list.loops));
    assert_eq!((list.partitions.len(), list.periods.len()), (1, 0));
    assert!(list.partitions[0].meets);
    for t in 1..121 {
        // They are all measured against the same.
        for sum in [
            list.loops.iter().map(|l| l.share[t].abs()).sum::<f64>(),
            list.loops
                .iter()
                .flat_map(|l| &l.elements)
                .map(|l| l.share[t].abs())
                .sum(),
        ] {
            assert!((sum - 1.0).abs() < 1e-9);
        }
    }
    let north = run.find("r2[north]").unwrap();
    assert_eq!(north.variables(), ["births[north]", "people[north]"]);
}

#[test]
fn a_loop_is_found_by_its_id() {
    let run = loops_of(&regions());
    for id in ["r2[north]", " r2 [ North ] ", "r2[NORTH]"] {
        assert_eq!(run.find(id).unwrap().id, "r2[north]");
    }
    let refused = [
        ("r9", "there is no loop 'r9'"),
        (
            "r2[east]",
            "the loop 'r2' has no element 'east' among those that are listed: north; south; west",
        ),
        ("r2[]", "'r2[]' is not the id of a loop"),
        ("r2[north", "'r2[north' is not the id of a loop"),
        (
            "r2[north][south]",
            "'r2[north][south]' is not the id of a loop",
        ),
        ("", "there is no loop ''"),
        ("1", "there is no loop '1'"),
        ("x1", "there is no loop 'x1'"),
        ("s1", "there is no loop 's1'"),
    ];
    for (id, why) in refused {
        let error = run.find(id).unwrap_err();
        assert!(error.starts_with(why), "{id}: {error}");
    }
    let error = loops_of(&crowded()).find("r2[north]").unwrap_err();
    assert_eq!(error, "the loop 'r2' is one loop, and has no elements");
}

/// A loop that passes different elements is told from the others of its family by
/// all of them.
#[test]
fn a_loop_across_elements_is_named_by_them() {
    let project = TestProject::new("across")
        .with_sim_time(0.0, 10.0, 1.0)
        .indexed_dimension("place", 3)
        .array_stock("level[place]", "place * 10", &["in"], &["out"], None)
        .array_flow("in[place]", "level[(place MOD 3) + 1] * 0.05", None)
        .array_flow("out[place]", "level[((place + 1) MOD 3) + 1] * 0.03", None);
    let run = loops_of(&project);
    let list = run.list();
    let all: Vec<&LoopSummary> = list.loops.iter().flat_map(|l| &l.elements).collect();
    let ids: BTreeSet<&str> = all.iter().map(|l| &l.id[..]).collect();
    assert_eq!(ids.len(), all.len(), "{ids:?}");
    for l in all {
        assert_eq!(run.find(&l.id).as_ref().map(|f| &f.chain), Ok(&l.chain));
    }
    assert!(ids.iter().any(|id| id.contains(" > ")), "{ids:?}");
}

/// A model with more loops than its structure can list has the shortest of them
/// there, by ids that no run uses, and a run numbers its own by what they did.
#[test]
fn a_model_with_too_many_loops_to_number_numbers_those_of_each_run() {
    let project = all_to_all(6);
    let structure = simulation(&project.build_datamodel()).loops().unwrap();
    assert!(!structure.is_complete() && !structure.has_every_loop_of_the_model());
    assert_eq!(structure.list().total, None, "nobody counted them");
    let shortest = structure.list().loops;
    assert!(shortest.iter().all(|l| l.id.starts_with('s')));
    assert_eq!(shortest[0].chain.len(), 4);

    let run = loops_of(&project);
    assert!(run.is_complete() && run.counts().0 == 409);
    let list = run.list();
    assert_eq!(list.loops.len(), run.counts().1, "those worth telling");
    for (i, l) in list.loops.iter().enumerate() {
        let (kind, number) = l.id.split_at(1);
        assert_eq!(number, (i + 1).to_string());
        assert_eq!(run.find(&l.id).map(|f| f.id), Ok(l.id.clone()));
        assert!("rbu".contains(kind), "{}", l.id);
    }
    assert!(run.find("s1").is_err() && structure.find("r1").is_err());
    assert_eq!(structure.find("s2").map(|l| l.id), Ok("s2".to_string()));
    assert!(list.loops.windows(2).all(|w| w[0].mean >= w[1].mean));
    assert!(
        list.loops.iter().all(|l| l.has_acted()),
        "no other is known"
    );
    assert_eq!(list.total, Some(run.counts().1));
    assert!(list.is_whole());

    // Where there are more than are listed it is said how many there are.
    let run = loops_of(&all_to_all(9));
    let list = run.list();
    assert!(run.is_complete() && !list.is_whole() && list.loops.len() == 200);
    assert_eq!(list.total, Some(run.counts().1));
}

/// A search that is stopped tells the loops it saw, and that they are not all.
#[test]
fn a_search_that_is_stopped_says_so() {
    let simulation = simulation(&all_to_all(10).build_datamodel());
    let mut run = simulation.run().unwrap();
    run.run_to_end().unwrap();
    let mut asked = 0;
    let mut go_on = || {
        asked += 1;
        false
    };
    let stopped = simulation.loops_of(&run.history().unwrap(), &mut go_on);
    let stopped = stopped.unwrap();
    assert_eq!(asked, 1);
    assert!(stopped.has_scores() && !stopped.is_complete());
    let list = stopped.list();
    assert!(!list.loops.is_empty() && !list.is_whole() && list.total.is_none());
}

/// A model at rest has the loops of its structure, with a share of nothing at
/// every row of the run.
#[test]
fn a_run_at_rest_has_the_loops_of_the_structure() {
    let still = loops_given(&crowded(), &[("rate", 0.004)]);
    assert!(!still.has_scores() && still.is_complete());
    assert_eq!(still.time.len(), 121);
    let list = still.list();
    let both = ["b1: deaths people", "r2: births people"];
    assert_eq!(told(&list.loops), both);
    assert!(list.loops.iter().all(|l| l.share == vec![0.0; 121]));
    assert!(list.periods.is_empty() && list.is_whole());

    // One whose stocks move and whose loops do not is the same.
    let apart = TestProject::new("apart")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("level", "100", &["change"], &[], None)
        .flow("change", "(100 - level) / 4", None)
        .stock("tally", "0", &["arrivals"], &[], None)
        .flow("arrivals", "1", None);
    let still = loops_of(&apart);
    assert!(!still.has_scores() && still.is_complete());
    assert_eq!(told(&still.list().loops), ["b1: change level"]);

    // So is one with a stock that moves and is on a loop, through which nothing
    // passes.
    let pushed = TestProject::new("pushed")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("level", "100", &["change"], &[], None)
        .flow("change", "1 + MAX(0, 50 - level)", None);
    let pushed = loops_of(&pushed);
    assert!(!pushed.has_scores() && pushed.is_complete());
    assert_eq!(pushed.time.len(), 11);
    assert_eq!(pushed.list().loops.len(), 1);
}

/// The names that a model gives loops, by the numbers of their variables in no
/// order. One that is deleted, that has no name or that names a variable the model
/// does not have is none; and one round a module is by the module.
#[test]
fn a_loop_has_the_name_the_model_gives_it() {
    let mut project = crowded().build_datamodel();
    let model = &mut project.models[0];
    model.variables.rewrite(|all| {
        for (i, v) in all.iter_mut().enumerate() {
            match v {
                datamodel::Variable::Stock(s) => s.uid = Some(i as i32),
                datamodel::Variable::Flow(f) => f.uid = Some(i as i32),
                datamodel::Variable::Aux(a) => a.uid = Some(i as i32),
                datamodel::Variable::Module(m) => m.uid = Some(i as i32),
            }
        }
    });
    let uid = |model: &datamodel::Model, name: &str| {
        let mut all = model.variables.iter();
        all.position(|v| v.get_ident() == name).unwrap() as i32
    };
    let (people, births, deaths) = (
        uid(model, "people"),
        uid(model, "births"),
        uid(model, "deaths"),
    );
    let named = |uids: Vec<i32>, name: &str, deleted: bool| datamodel::LoopMetadata {
        uids,
        deleted,
        name: name.to_string(),
        description: String::new(),
    };
    model.loop_metadata = vec![
        named(vec![births, people], "gone", true),
        named(vec![births, people], "", false),
        named(vec![births, people, 99], "of nothing", false),
        named(vec![people], "a part of it", false),
        named(vec![people, births], "Growth", false),
        named(vec![deaths, births, people], "no loop", false),
    ];
    let run = analyze(&Compilation::new(&project, "main"), None);
    let name = |id: &str| run.find(id).unwrap().name;
    assert_eq!((name("r2"), name("b1")), (Some("Growth".into()), None));
    // Whoever asks for loops is told which names are of none.
    let said = |project: &datamodel::Project| -> Vec<String> {
        let all = super::super::loop_advice(project);
        assert!(
            all.iter()
                .all(|d| d.severity == DiagnosticSeverity::Warning)
        );
        all.iter()
            .filter_map(Diagnostic::reason)
            .map(str::to_string)
            .collect()
    };
    let of = |name: &str, variables: &str| {
        format!(
            "'{name}' is the name of no loop: none goes through {variables} and no other variable"
        )
    };
    assert_eq!(
        said(&project),
        [
            "the loop named 'of nothing' has a variable that is not in the model".to_string(),
            of("a part of it", "people"),
            of("no loop", "births, deaths, people"),
        ]
    );
    let mut still = TestProject::new("still")
        .aux("a", "TIME", None)
        .aux("b", "a * 2", None)
        .build_datamodel();
    still.models[0].loop_metadata = vec![named(vec![1, 2], "round", false)];
    still.models[0].variables.rewrite(|all| {
        for (v, uid) in all.iter_mut().zip(1..) {
            if let datamodel::Variable::Aux(a) = v {
                a.uid = Some(uid);
            }
        }
    });
    assert_eq!(said(&still), [of("round", "a, b")]);

    // Round a module, which has the only stock.
    let mut project = TestProject::new("around")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("goal", "10 - tank.level * 0.1", None)
        .build_datamodel();
    let inside = TestProject::new("tank")
        .aux("to", "0", None)
        .stock("level", "1", &["fill"], &[], None)
        .flow("fill", "(to - level) / 4", None)
        .build_datamodel();
    project.models.push(datamodel::Model {
        name: "tank".into(),
        ..inside.models[0].clone()
    });
    let model = &mut project.models[0];
    model
        .variables
        .push(datamodel::Variable::Module(datamodel::Module {
            ident: "tank".into(),
            model_name: "tank".into(),
            documentation: String::new(),
            units: None,
            references: vec![datamodel::ModuleReference {
                src: "goal".into(),
                dst: "tank.to".into(),
            }],
            ai_state: None,
            uid: Some(2),
            compat: datamodel::Compat::default(),
        }));
    model.variables.rewrite(|all| {
        if let datamodel::Variable::Aux(a) = &mut all[0] {
            a.uid = Some(1);
        }
    });
    model.loop_metadata = vec![named(vec![2, 1], "Round", false)];
    let run = analyze(&Compilation::new(&project, "main"), None);
    let round: Vec<(Vec<String>, Option<String>)> = run
        .list()
        .loops
        .into_iter()
        .map(|l| (l.variables(), l.name))
        .collect();
    let of = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(round.len(), 2, "{round:?}");
    assert!(round.contains(&(
        of(&["goal", "tank\u{b7}to", "tank\u{b7}fill", "tank\u{b7}level"]),
        Some("Round".into())
    )));
    assert!(round.contains(&(of(&["tank\u{b7}fill", "tank\u{b7}level"]), None)));
}

/// Two loops can go through the same variables, one each way round. A file has one
/// name for both, so each has it with the way it goes.
#[test]
fn loops_that_go_opposite_ways_round_have_names_that_tell_them_apart() {
    let mut project = TestProject::new("opposite")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("a", "10", &["fa"], &[], None)
        .stock("b", "20", &["fb"], &[], None)
        .stock("c", "30", &["fc"], &[], None)
        .flow("fa", "0.02 * b + 0.03 * c", None)
        .flow("fb", "0.04 * a + 0.05 * c", None)
        .flow("fc", "0.01 * a + 0.06 * b", None)
        .build_datamodel();
    let model = &mut project.models[0];
    let mut uids = Vec::new();
    model.variables.rewrite(|all| {
        for (uid, v) in (1..).zip(all) {
            match v {
                datamodel::Variable::Stock(s) => s.uid = Some(uid),
                datamodel::Variable::Flow(f) => f.uid = Some(uid),
                _ => panic!("{v:?}"),
            }
            uids.push(uid);
        }
    });
    model.loop_metadata = vec![datamodel::LoopMetadata {
        uids,
        deleted: false,
        name: "Round".to_string(),
        description: String::new(),
    }];
    let list = analyze(&Compilation::new(&project, "main"), None).list();
    let mut names: Vec<String> = list.loops.iter().filter_map(|l| l.name.clone()).collect();
    names.sort();
    let both = ["Round (a, fb, b, fc, c, fa)", "Round (a, fc, c, fb, b, fa)"];
    assert_eq!(
        (list.loops.len(), &names[..]),
        (5, &both.map(str::to_string)[..])
    );
}

/// A loop through a function is named by the variables that a person can point at,
/// though the function has stocks of its own on the way (#747).
#[test]
fn a_loop_through_a_function_has_its_name() {
    let mut project = TestProject::new("smoothed")
        .with_sim_time(0.0, 6.0, 1.0)
        .aux("smoothed", "SMTH1(driver, 3, 6)", None)
        .aux("driver", "10 - 0.5 * smoothed + STEP(1, 2)", None)
        .build_datamodel();
    let model = &mut project.models[0];
    model.variables.rewrite(|all| {
        for (v, uid) in all.iter_mut().zip(1..) {
            if let datamodel::Variable::Aux(a) = v {
                a.uid = Some(uid);
            }
        }
    });
    model.loop_metadata = vec![datamodel::LoopMetadata {
        uids: vec![1, 2],
        deleted: false,
        name: "Catching up".to_string(),
        description: String::new(),
    }];
    let run = analyze(&Compilation::new(&project, "main"), None);
    let loops = run.list().loops;
    assert_eq!(told(&loops), ["b1: driver smoothed"]);
    assert_eq!(loops[0].name.as_deref(), Some("Catching up"));
    assert!(super::super::loop_advice(&project).is_empty());
}

/// What is told is told in one order, whichever maps it went through (#1036): the
/// maps of names have keys of their own in a test.
#[test]
fn a_model_has_one_answer() {
    for project in [all_to_all(6), regions(), shared()] {
        let project = project.build_datamodel();
        let answer = || {
            let compilation = Compilation::new(&project, "main");
            let run = analyze(&compilation, None).list();
            let links = compilation.links(&project);
            (run, compilation.loops().unwrap().list(), links)
        };
        let first = answer();
        assert!(!first.0.loops.is_empty() && !first.2.is_empty());
        for _ in 0..4 {
            assert_eq!(answer(), first);
        }
    }
}

/// A run made elsewhere is made again from what it saved, whatever it was given at
/// the start or between two rows a step apart, as far as it had got. A number that
/// changed between rows further apart has no time to give it at.
#[test]
fn a_run_is_made_again_from_its_results() {
    let mut project = crowded().build_datamodel();
    project.sim_specs.dt = datamodel::Dt::Dt(0.25);
    let simulation = simulation(&project);
    let given = |until: f64| {
        let mut run = simulation.run().unwrap();
        let rate = simlin_base::common::Ident::new("rate");
        run.set_value(&rate, 0.5).unwrap();
        run.run_to(8.0).unwrap();
        run.set_value(&rate, 0.3).unwrap();
        run.run_to(until).unwrap();
        run
    };
    for until in [4.0, 20.0, 30.0] {
        let run = given(until);
        let loops = run.loops(&simulation).unwrap();
        let again = simulation.made_again(&run.into_results()).unwrap();
        let of_again = again.loops(&simulation).unwrap();
        assert_eq!(of_again.time, loops.time);
        assert_eq!(of_again.list(), loops.list());
    }

    project.sim_specs.save_step = Some(datamodel::Dt::Dt(1.0));
    let simulation = self::simulation(&project);
    let mut run = simulation.run().unwrap();
    let rate = simlin_base::common::Ident::new("rate");
    run.set_value(&rate, 0.5).unwrap();
    run.run_to_end().unwrap();
    let results = run.into_results();
    let again = simulation.made_again(&results).unwrap().into_results();
    assert_eq!(again.data, results.data);
    let mut run = simulation.run().unwrap();
    run.run_to(8.5).unwrap();
    run.set_value(&rate, 0.3).unwrap();
    run.run_to_end().unwrap();
    let refused = simulation.made_again(&run.into_results()).unwrap_err();
    assert!(
        refused.reason().contains("between the times 8 and 9"),
        "{refused}"
    );
}

/// A number that is given before the start is there when the stocks start, and one
/// that is given at the start is not; the results tell the two apart. Results of
/// another model give no run.
#[test]
fn a_run_made_again_starts_from_what_it_started_from() {
    let project = crowded()
        .aux("first", "10", None)
        .stock("tally", "first * 100", &["births"], &[], None)
        .flow("scaled", "tally * rate * first / 1000", None)
        .build_datamodel();
    let simulation = simulation(&project);
    let first = simlin_base::common::Ident::new("first");
    let start = |is_before: bool| {
        let mut run = simulation.run().unwrap();
        if !is_before {
            run.run_initials().unwrap();
        }
        run.set_value(&first, 20.0).unwrap();
        run.run_to_end().unwrap();
        run
    };
    for is_before in [true, false] {
        let run = start(is_before);
        let links = links_of(&run.history().unwrap()).unwrap();
        let results = run.into_results();
        let tally = results.offsets[&simlin_base::common::Ident::new("tally")];
        assert_eq!(results.data[tally], if is_before { 2000.0 } else { 1000.0 });
        let again = simulation.made_again(&results).unwrap();
        assert_eq!(links_of(&again.history().unwrap()).unwrap(), links);
        assert_eq!(again.into_results().data, results.data);
    }

    // A model that was edited since: nothing says what the loops of that run were.
    let other = crowded()
        .aux("first", "10", None)
        .stock("tally", "first * 100", &["births"], &[], None)
        .flow("scaled", "tally * rate * first / 1001", None)
        .build_datamodel();
    let results = start(true).into_results();
    let refused = self::simulation(&other).made_again(&results).unwrap_err();
    let why = "the results are not what a run of the model as it is saves";
    assert_eq!(refused.reason(), why);
}

/// The links of a model that was not run have signs alone, and those of a run what
/// each made. Whichever engine runs the model, what is linked is listed.
#[test]
fn links_have_signs_and_in_a_run_scores() {
    let project = crowded().build_datamodel();
    let simulation = simulation(&project);
    let of = |links: &[ModelLink]| -> Vec<String> {
        let told = links
            .iter()
            .map(|l| format!("{} {} {:?}", l.from, l.to, l.polarity));
        told.collect()
    };
    let links = simulation.links().unwrap();
    assert_eq!(
        of(&links),
        [
            "births people Positive",
            "deaths people Negative",
            "people births Positive",
            "people deaths Unknown",
            "rate births Unknown",
        ]
    );
    let unscored = |l: &ModelLink| l.score.is_none() && l.relative_score.is_none();
    assert!(links.iter().all(unscored));
    let mut run = simulation.run().unwrap();
    run.run_to_end().unwrap();
    let scored = links_of(&run.history().unwrap()).unwrap().links;
    // It shows that the people are never below zero, and with that what more of
    // the rate would do, though the rate never moved.
    let shown = of(&links).join("; ").replace("Unknown", "Positive");
    assert_eq!(of(&scored).join("; "), shown);
    // Two links into the stock, and a constant that never moves beside the one
    // that does.
    let inputs: Vec<usize> = scored.iter().map(|l| l.scored_input_count).collect();
    assert_eq!(inputs, [2, 2, 1, 1, 1]);
    let rate = scored[4].score.as_ref().unwrap();
    assert!(rate.len() == 121 && rate.iter().all(|&s| s == 0.0));

    // Where nobody ran the model it is run to see them.
    let shown = Compilation::new(&project, "main").links(&project);
    assert_eq!(of(&shown), of(&scored));
    assert!(shown.iter().all(unscored));
}

/// The loops of a model that nobody ran have the signs that a run with its own
/// values shows, where the equations settle none, each element's its own. A model
/// that would run for too long has those of its equations alone.
#[test]
fn a_model_is_run_for_the_signs_that_its_equations_leave_open() {
    let loops_of = |project: &datamodel::Project| {
        let loops = Compilation::new(project, "main").loops().unwrap();
        assert!(!loops.has_scores());
        loops.list().loops
    };
    let mut project = crowded().build_datamodel();
    let loops = loops_of(&project);
    assert_eq!(told(&loops), ["b1: deaths people", "r2: births people"]);
    let known = |l: &LoopSummary| (l.polarity, l.polarity_confidence, l.score.len());
    let (up, down) = (LoopPolarity::Reinforcing, LoopPolarity::Balancing);
    let of: Vec<_> = loops.iter().map(known).collect();
    assert_eq!(of, [(down, 1.0, 0), (up, 1.0, 0)]);

    // Of three regions one is empty and stays so.
    let regions = regions()
        .array_with_ranges(
            "turn[region]",
            vec![("north", "1"), ("south", "-1"), ("west", "0")],
        )
        .array_stock("other[region]", "1", &["change"], &[], None)
        .array_flow("change[region]", "other * other * turn * 0.001", None)
        .build_datamodel();
    let loops = loops_of(&regions);
    let change = loops.iter().find(|l| l.chain[0].name == "change").unwrap();
    assert_eq!(change.polarity, LoopPolarity::Undetermined);
    let each: Vec<_> = change
        .elements
        .iter()
        .map(|l| (&l.id[..], l.polarity))
        .collect();
    let id = &change.id[1..];
    let (north, south) = (format!("r{id}[north]"), format!("b{id}[south]"));
    assert_eq!(each[0], (&north[..], up));
    assert_eq!(each[1], (&south[..], down));

    project.sim_specs.stop = 9e7;
    project.sim_specs.dt = datamodel::Dt::Dt(1.0);
    project.sim_specs.save_step = Some(datamodel::Dt::Dt(1e7));
    let loops = loops_of(&project);
    assert_eq!(told(&loops), ["r2: births people", "u1: deaths people"]);
    let links = Compilation::new(&project, "main").links(&project);
    let of_deaths = links.iter().find(|l| l.to == "deaths").unwrap();
    assert_eq!(of_deaths.polarity, LinkPolarity::Unknown);
}

/// A link that was nearly all the time of one sign has that sign, and one whose
/// elements go different ways has none.
#[test]
fn a_link_that_is_mostly_of_a_sign_has_it() {
    let project = TestProject::new("signs")
        .with_sim_time(0.0, 20.0, 1.0)
        .aux("x", "TIME", None)
        .aux("g", "IF TIME < 10 THEN 1 ELSE -0.004", None)
        .aux("y", "IF TIME < 10 THEN 0 ELSE 50 * TIME", None)
        .aux("up", "x * g + y", None)
        .aux("down", "0 - x * g - y", None)
        .named_dimension("region", &["north", "south"])
        .array_with_ranges("rate[region]", vec![("north", "1"), ("south", "-1")])
        .array_aux("each[region]", "x * rate")
        .build_datamodel();
    let links = Compilation::new(&project, "main").links(&project);
    let of = |to: &str| {
        let link = links.iter().find(|l| l.from == "x" && l.to == to);
        link.unwrap().polarity
    };
    assert_eq!(of("up"), LinkPolarity::Positive);
    assert_eq!(of("down"), LinkPolarity::Negative);
    assert_eq!(of("each"), LinkPolarity::Unknown);
}

/// Students who graduate, later where there are more, or leave before, and graduates
/// who bring in others; and some debts of nothing that would grow.
fn pipeline() -> datamodel::Project {
    let project = TestProject::new("pipeline")
        .with_sim_time(0.0, 12.0, 0.25)
        .stock(
            "students",
            "100",
            &["entering"],
            &["graduating", "leaving"],
            None,
        )
        .flow("entering", "graduates * 0.1", None)
        .flow("graduating", "", None)
        .flow("leaving", "0.05", None)
        .stock("graduates", "10", &["graduating"], &[], None);
    let debts = ["a", "b"].iter();
    let mut project = debts
        .fold(project, |project, k| {
            let [debt, interest, fines] = ["debt", "interest", "fines"].map(|n| format!("{n}_{k}"));
            project
                .stock(&debt, "0", &[&interest, &fines], &[], None)
                .flow(&interest, &format!("{debt} * 0.1"), None)
                .flow(&fines, &format!("{debt} * 0.2"), None)
        })
        .build_datamodel();
    project.models[0].variables.rewrite(|all| {
        for v in all {
            match v {
                datamodel::Variable::Stock(s) if s.ident == "students" => {
                    s.compat.conveyor = Some(datamodel::Conveyor {
                        transit_time: "4 + students / 1000".to_string(),
                        capacity: None,
                        inflow_limit: None,
                        sample: None,
                        arrest: None,
                        discrete: false,
                        batch_integrity: false,
                        one_at_a_time: true,
                        exponential_leak: false,
                        ignore_earlier_zone_losses: false,
                        other_options: Vec::new(),
                    });
                }
                datamodel::Variable::Flow(f) if f.ident == "leaving" => {
                    f.compat.leakage = Some(datamodel::Leakage {
                        fraction: None,
                        integers: false,
                        zone_start: None,
                        zone_end: None,
                    });
                }
                _ => {}
            }
        }
    });
    project
}

/// A loop that the method has no rule for, as one by what leaks from a conveyor, is
/// listed and said to have no score, in a run between those that did something and
/// those that did nothing, and no share counts it.
#[test]
fn a_loop_without_a_score_is_listed_and_said_to_have_none() {
    let project = pipeline();
    let compilation = Compilation::new(&project, "main");
    let run = analyze(&compilation, None);
    assert_eq!((&run.error, run.time.len()), (&None, 49));
    assert!(run.has_scores() && run.is_complete() && !run.leaves_out_unscored());
    let list = run.list();
    let around = |l: &LoopSummary| l.variables().join(" ");
    let mut chains: Vec<String> = list.loops.iter().map(around).collect();
    for same in [0..2, 2..5, 5..9] {
        chains[same].sort();
    }
    assert_eq!(
        chains,
        [
            "entering students graduating graduates",
            "graduating students",
            "entering students graduating graduates",
            "graduating students",
            "leaving students",
            "debt_a fines_a",
            "debt_a interest_a",
            "debt_b fines_b",
            "debt_b interest_b",
        ]
    );
    let of = |l: &LoopSummary| {
        let scores = (l.score.len(), l.share.len(), l.mean > 0.0);
        (l.not_scored.clone(), l.has_acted(), scores)
    };
    let of: Vec<_> = list.loops.iter().map(of).collect();
    let (acts, idle) = ((None, true, (49, 49, true)), (None, false, (49, 49, false)));
    for (l, of) in of.iter().enumerate().filter(|(l, _)| !(2..5).contains(l)) {
        assert_eq!(of, if l < 2 { &acts } else { &idle });
    }
    for (l, of) in list.loops.iter().zip(&of).skip(2).take(3) {
        let leaves = around(l) == "leaving students";
        let why = ["passes a transit time", "passes a leak"][usize::from(leaves)];
        assert_eq!(*of, (Some(why.to_string()), false, (0, 0, false)));
    }
    let leaving = list.loops.iter().find(|l| around(l) == "leaving students");
    assert_eq!(leaving.unwrap().polarity, LoopPolarity::Balancing);
    assert_eq!((list.total, list.is_whole()), (Some(9), true));
    // It is in the partition of the others, and what leads there is told all the
    // same.
    assert_eq!(list.partitions[0].stocks, ["graduates", "students"]);
    assert_eq!(list.partitions[0].loop_count, 5);
    assert!(!list.periods.is_empty() && list.periods.iter().all(|p| p.partition == Some(0)));
    for t in 1..49 {
        let shares = list.loops[..2].iter().map(|l| l.share[t].abs());
        let sum: f64 = shares.sum();
        assert!((sum - 1.0).abs() < 1e-9 || sum == 0.0, "{t}: {sum}");
    }
    let found = run.find(&list.loops[2].id).unwrap();
    assert!(!found.is_scored() && found.score.is_empty());

    // From the structure alone it is the same loops, and none has scores.
    let structure = compilation.loops().unwrap();
    assert!(!structure.has_scores() && structure.is_complete());
    let unscored = |of: &LoopAnalysis| {
        let all = of.list().loops.into_iter().filter(|l| !l.is_scored());
        all.map(|l| l.id).collect::<Vec<_>>()
    };
    assert_eq!(unscored(&structure), unscored(&run));
    assert_eq!(structure.list().loops.len(), 9);

    // One can have a name, and a name of nothing is told of as in any model.
    let mut project = project;
    let model = &mut project.models[0];
    let mut uids = HashMap::new();
    model.variables.rewrite(|all| {
        for (v, n) in all.iter_mut().zip(1..) {
            uids.insert(v.get_ident().to_string(), n);
            match v {
                datamodel::Variable::Stock(s) => s.uid = Some(n),
                datamodel::Variable::Flow(f) => f.uid = Some(n),
                _ => {}
            }
        }
    });
    let named = |of: &[&str], name: &str| datamodel::LoopMetadata {
        uids: of.iter().map(|v| uids[*v]).collect(),
        deleted: false,
        name: name.to_string(),
        description: String::new(),
    };
    model.loop_metadata = vec![
        named(&["students", "leaving"], "Dropping out"),
        named(&["graduates", "leaving"], "Nothing"),
    ];
    let list = analyze(&Compilation::new(&project, "main"), None).list();
    let one = list.loops.iter().find(|l| around(l) == "leaving students");
    assert_eq!(one.unwrap().name.as_deref(), Some("Dropping out"));
    let said = super::super::loop_advice(&project);
    assert_eq!(said.len(), 1);
    assert!(
        said[0]
            .reason()
            .unwrap()
            .starts_with("'Nothing' is the name of no loop")
    );

    // Its links are told with their signs, and those there is no rule for with
    // no scores.
    let simulation = compilation.simulation().unwrap();
    let mut run = simulation.run().unwrap();
    run.run_to_end().unwrap();
    let links = links_of(&run.history().unwrap()).unwrap().links;
    let of = |from: &str, to: &str| {
        let link = links.iter().find(|l| l.from == from && l.to == to);
        let link = link.unwrap();
        assert_eq!(link.score.is_some(), link.relative_score.is_some());
        (link.polarity, link.score.is_some())
    };
    let (up, down) = (LinkPolarity::Positive, LinkPolarity::Negative);
    assert_eq!(of("students", "leaving"), (up, false));
    assert_eq!(of("leaving", "students"), (down, true));
    assert_eq!(of("students", "graduating"), (up, true));
}

/// Shares are of the loops that have a score, and where they are shown it is said that
/// others have none: of which partition, if not of all that there are.
#[test]
fn what_shares_leave_out_is_said() {
    let note = |project: &datamodel::Project| {
        let run = analyze(&Compilation::new(project, "main"), None);
        let list = run.list();
        let leaves_out = list.partitions.iter().filter(|p| p.leaves_out);
        let leaves_out: Vec<String> = leaves_out.map(|p| p.stocks.join(" ")).collect();
        (run.note(), leaves_out)
    };
    let says = "A loop that passes a leak or a transit time has no score, since there is no \
                rule for it: what it did is not known, and the shares";
    let mut project = pipeline();
    let students = vec!["graduates students".to_string()];
    let all = format!("{says} are of what the others did.");
    assert_eq!(note(&project), (Some(all), students.clone()));

    // Beside a population that has nothing to do with it.
    let people = crowded().build_datamodel();
    project.models[0].variables.rewrite(|all| {
        all.extend(people.models[0].variables.iter().cloned());
    });
    let some = format!("{says} in the partition with graduates are of what the others did.");
    assert_eq!(note(&project), (Some(some), students));
    let alone = analyze(&Compilation::new(&people, "main"), None);
    assert!(alone.note().is_none() && !alone.list().partitions[0].leaves_out);

    // With nobody there no loop is active, and there are no shares to speak of.
    project = pipeline();
    project.models[0].variables.rewrite(|all| {
        for v in all {
            if let datamodel::Variable::Stock(s) = v {
                s.equation = datamodel::Equation::Scalar("0".into());
            }
        }
    });
    let (said, _) = note(&project);
    let said = said.unwrap();
    assert!(
        said.starts_with("No loop that has a score was active in the run")
            && said.ends_with("what it did is not known."),
        "{said}"
    );
}

/// Where a model has too many loops to list those of its structure, those of a run
/// are not all where some have no score, and are not said to be.
#[test]
fn a_run_does_not_say_that_it_has_every_loop_where_some_have_no_score() {
    let whole = analyze(&Compilation::new(&pipeline(), "main"), None);
    let without = LoopAnalysis {
        model: None,
        time: whole.time.clone(),
        acted: whole.acted,
        ..LoopAnalysis::default()
    };
    let list = without.list();
    assert_eq!((list.loops.len(), list.total), (2, None));
    assert!(!list.is_whole() && without.leaves_out_unscored());
    let note = without.note().unwrap();
    assert!(
        note.ends_with("The model has too many loops to list every such one."),
        "{note}"
    );
}

/// A model that does not compile has no loops, and says why.
#[test]
fn a_model_that_does_not_compile_says_why_it_has_no_loops() {
    let project = crowded()
        .aux("broken", "nothing + 1", None)
        .build_datamodel();
    let compilation = Compilation::new(&project, "main");
    let analysis = analyze(&compilation, None);
    let why = analysis.error.as_deref().unwrap_or_default();
    assert!(why.contains("broken") && why.contains("nothing"), "{why}");
    assert!(!analysis.is_complete() && analysis.list().loops.is_empty());
    assert!(compilation.loops().is_err());
    // Its links are those of what can be read, and their signs are not known.
    let links = compilation.links(&project);
    let whole = Compilation::new(&crowded().build_datamodel(), "main");
    let ends = |links: &[ModelLink]| -> Vec<(String, String)> {
        let of = links.iter().map(|l| (l.from.clone(), l.to.clone()));
        of.collect()
    };
    assert_eq!(
        ends(&links),
        ends(&whole.links(&crowded().build_datamodel()))
    );
    assert!(links.iter().all(|l| l.polarity == LinkPolarity::Unknown));
    assert_eq!(compilation.links(&project), links);
}

/// "main" is the model that a project is of, whatever its name is and whatever
/// else the project has, and its loops are found by any name of it.
#[test]
fn main_is_the_default_model_where_none_has_that_name() {
    let named = |project: &datamodel::Project, name: &str| {
        let model = analyzed_model(project, name);
        model.map(|m| m.name.clone()).ok()
    };
    let mut project = crowded().build_datamodel();
    assert_eq!(named(&project, "main"), Some("main".into()));
    assert_eq!(named(&project, "other"), None);
    project.models[0].name = "Growth".into();
    let mut half = TestProject::new("half")
        .aux("half", "x / 2", None)
        .aux("x", "0", None)
        .build_datamodel()
        .models
        .remove(0);
    half.name = "half".into();
    half.macro_spec = Some(datamodel::MacroSpec {
        parameters: vec!["x".into()],
        primary_output: "half".into(),
        additional_outputs: vec![],
    });
    project.models.insert(0, half);
    for name in ["main", "Growth"] {
        assert_eq!(named(&project, name), Some("Growth".into()), "{name}");
    }
    let loops = analyze(&Compilation::new(&project, "growth"), None);
    assert!(loops.error.is_none() && loops.has_scores());
    let both = ["b1: deaths people", "r2: births people"];
    assert_eq!(told(&loops.list().loops), both);
}
