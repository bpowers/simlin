// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The two unit checks side by side, for as long as there are two: what
//! simlin-compiler says of a project's units, which every host shows, held to
//! what the older engine's own pass says.
//!
//! Over the corpus the two have something to say of the same models. Each row of
//! the older pass that names a variable is there, at the same place and with the
//! same units, in the same words or in those that [`WORDS`] says. Where the two
//! name other variables the file is in [`NAMED`], and where they say other units
//! of one it is in [`UNITS`]. Each entry has its reason, and one that is no
//! longer needed fails the test. The older pass also has a row for a model as a
//! whole, which names some of the variables that are in the wrong; here each of
//! them has its own.
//!
//! Of a project that is broken nothing is lost but what [`excused`] says.

use std::collections::BTreeSet;

use proptest::prelude::*;
use simlin_base::canonicalize;
use simlin_base::common::ErrorCode;
use simlin_base::datamodel::Project;
use simlin_engine::db::{
    Diagnostic, DiagnosticError, DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
    sync_from_datamodel_incremental,
};
use simlin_engine::simulation::units::{UnitReader, check};
use simlin_engine::test_common::TestProject;
use simlin_engine::units::{Context, parse_units};

use crate::test_helpers::corpus;
use crate::two_engines::open;
use crate::units_of_large_models::with_other_units;
use crate::what_is_said::{BREAKS, broken};

/// The files where the two name other variables: those that only the older pass
/// names, those that only simlin-compiler does, and why. The equations behind
/// each were read: every one that only the older pass names is right.
const NAMED: &[(&str, &[&str], &[&str], &str)] = &[
    (
        "test/bobby/vdf/econ/mark2.mdl",
        &["desired_home_sales"],
        &[
            "defaults",
            "desired_inventory",
            "interest_earned_from_mortgages",
            "investments_lost_from_mortgage_defaults",
            "perceived_mortgage_balance",
        ],
        "the housing demand gives no units, and its equation says they are dmnl; the older pass \
         took them from a reader that is wrong itself. The five are wrong, and were a part of the \
         model's row: `defaults` is the delay of a risk, dmnl, and declared 1/month",
    ),
    (
        "test/conveyors/covid19_severity.stmx",
        &[
            "contagious_deaths",
            "non_contagious_deaths",
            "tested_contagious_deaths",
            "tested_non_contagious_deaths",
            "testing_assymptomatic",
            "testing_not_contagious",
            "testing_symptomatic",
            "testing_symptomatic_not_contagious",
        ],
        &[],
        "they are leaks of a conveyor, whose equation is the rate that leaks and not the flow \
         (XMILE 4.3), so they are right, and no more is wrong with the model",
    ),
    (
        "test/metasd/covid19-us-homer/homer v8/Covid19US v8.mdl",
        &[],
        &[
            "residuals_reported_fatalities_per_day_macro",
            "residuals_reported_new_cases_per_day_macro",
        ],
        "a mistake in a macro's body is told of the variables that call it, and was the model's \
         row, by names that the compiler made",
    ),
    (
        "test/test-models/samples/Lotka_Volterra/Lotka_Volterra.mdl",
        &["prey"],
        &[],
        "it starts at a number that gives no units, which the older pass took to be `hare` from \
         an equation that is wrong",
    ),
    (
        "test/test-models/samples/Workforce/workforce.mdl",
        &["maturation"],
        &["rookie-hours_worked_per_week", "task_completion"],
        "rookies are persons by their flows, so `maturation` is right and the hours they work, \
         declared `Person Hours`, are not; and the MIN of tasks and tasks/week was a part of the \
         model's row",
    ),
    (
        "test/test-models/samples/pendulum/Single_Pendulum.mdl",
        &[],
        &["change_in_angular_position", "torque"],
        "they give no units, and were a part of the model's row",
    ),
    (
        "test/test-models/tests/except/test_except.mdl",
        &["inventory"],
        &[],
        "it starts at a number that gives no units, which the older pass took from the net flow, \
         where the mistake is",
    ),
    (
        "test/test-models/tests/initial_function/test_initial.stmx",
        &[],
        &["inflowa"],
        "a flow that is its stock, which gives no units, and was the model's row",
    ),
    (
        "test/test-models/tests/ln/test_ln.stmx",
        &[],
        &["flowa"],
        "a flow that is its stock, which gives no units, and was the model's row",
    ),
    (
        "test/test-models/tests/smooth_and_stock/test_smooth_and_stock.mdl",
        &[],
        &["smoothed_input"],
        "a wrong smoothing time is told as the argument that it is, and was the model's row, as \
         units in 'smth1' that are inconsistent",
    ),
    (
        "test/test-models/tests/subscript_mapping_simple/test_subscript_mapping_simple.mdl",
        &[],
        &["link_level", "population_net_flow"],
        "a flow that is a stock, and one by the year where the clock is in months; they were a \
         part of the model's row",
    ),
    (
        "test/test-models/tests/subscript_mapping_vensim/test_subscript_mapping_vensim.mdl",
        &[],
        &["population_net_flow"],
        "a flow by the year where the clock is in months, which was the model's row",
    ),
];

/// The variables that the two say other units of, and why.
const UNITS: &[(&str, &str, &str)] = &[(
    "test/test-models/samples/Workforce/workforce.mdl",
    "expert-hours_spent_on_rookie_supervision_per_week",
    "it is hours of supervision times rookies, who are persons by their flows",
)];

const EQUATION: &str = "the equation computes to units _, but the variable's specified units are _";
const SIDES: &str = "expected left and right argument units to match, but _ and _ don't";
const STOCK: &str = "expected units _ to match the units expected by the attached stock";
const FLOW: &str = "this flow has units _, but the stock _ it fills or drains needs _";

/// What the older pass says, what is said in its place, and why. What is in
/// quotes is `_`.
const WORDS: &[(&str, &str, &str)] = &[
    (
        SIDES,
        "the arguments of MIN should have the same units, but have _ and _",
        "which two they are is said",
    ),
    (
        SIDES,
        "the terms of a difference should have the same units, but have _ and _",
        "which two they are is said",
    ),
    (STOCK, FLOW, "whose units are whose is said"),
    (
        EQUATION,
        FLOW,
        "one mistake is told once: the equation has a factor that gives no units, and it is only \
         as the flow of the stock that it can have the units it was said to compute to",
    ),
];

/// What is said of units by one of the two.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    model: String,
    variable: Option<String>,
    element: Option<String>,
    /// Where in the equation or the units it is.
    span: (u16, u16),
    text: String,
}

fn row(d: &Diagnostic) -> Row {
    let canonical = |name: &str| canonicalize(name).into_owned();
    Row {
        model: canonical(&d.model),
        // Where a unit's declaration has a variable's place, it is the unit's
        // name, which is in the text too.
        variable: d
            .variable
            .as_deref()
            .filter(|_| !d.model.is_empty())
            .map(canonical),
        element: d.element().map(str::to_string),
        // Nor has a declaration a text that a host shows.
        span: d
            .location()
            .filter(|_| !d.model.is_empty())
            .map_or((0, 0), |l| (l.start, l.end)),
        text: d.reason().unwrap_or_default().to_string(),
    }
}

/// What the older pass and simlin-compiler say of a project, and the variables
/// whose equations the older engine finds something else wrong with.
fn sides(project: &Project) -> (Vec<Row>, Vec<Row>, BTreeSet<(String, String)>) {
    let mut db = SimlinDb::default();
    let source = sync_from_datamodel_incremental(&mut db, project, None).project;
    let told = collect_all_diagnostics(&db, source, LtmOverlay::Off);
    let (units, others): (Vec<_>, Vec<_>) = told
        .iter()
        .partition(|d| matches!(d.error, DiagnosticError::Unit(_)));
    let is_error = |d: &&&Diagnostic| d.severity == DiagnosticSeverity::Error;
    let wrong = others.iter().filter(is_error).filter_map(|d| {
        let variable = d.owner.as_deref().or(d.variable.as_deref())?;
        Some((
            canonicalize(&d.model).into_owned(),
            canonicalize(variable).into_owned(),
        ))
    });
    let new = check(project);
    (
        units.into_iter().map(row).collect(),
        new.iter().map(row).collect(),
        wrong.collect(),
    )
}

/// A text with `_` for each thing in quotes, and those things. The older pass has
/// the name of a stock and its units without them, at the end.
fn pattern(text: &str) -> (String, Vec<String>) {
    let stock = " attached stock";
    let end = text.find(stock).map_or(text.len(), |at| at + stock.len());
    // The one apostrophe there is in these words.
    let text = text[..end].replace("variable's", "variable");
    let parts: Vec<&str> = text.split('\'').collect();
    let quoted = parts.iter().skip(1).step_by(2);
    let words = parts.iter().step_by(2);
    (
        words.copied().collect::<Vec<_>>().join("_"),
        quoted.map(|q| q.to_string()).collect(),
    )
}

fn models(rows: &[Row]) -> BTreeSet<&str> {
    rows.iter().map(|r| &r.model[..]).collect()
}

fn variables(rows: &[Row]) -> BTreeSet<&str> {
    rows.iter().filter_map(|r| r.variable.as_deref()).collect()
}

/// Whether `new` is what is now said of what `old` is about; `used` is told of
/// the entry of [`WORDS`] that says so.
fn is_said(old: &Row, new: &Row, used: &mut BTreeSet<usize>) -> bool {
    if (&old.model, &old.variable) != (&new.model, &new.variable) {
        return false;
    }
    if old.text == new.text {
        return (old.span, &old.element) == (new.span, &new.element);
    }
    let ((before, _), (after, mut quoted)) = (pattern(&old.text), pattern(&new.text));
    if after == FLOW {
        // The name of the stock.
        quoted.remove(1);
    }
    let words = WORDS
        .iter()
        .position(|w| (pattern(w.0).0, w.1) == (before.clone(), &after[..]));
    let Some(words) = words.filter(|_| quoted.iter().all(|q| old.text.contains(q))) else {
        return false;
    };
    used.insert(words);
    // The two operands are in the operation that has them. A flow is at no place
    // in its equation, which may be right.
    let holds = new.span.0 <= old.span.0 && old.span.1 <= new.span.1;
    holds && old.element == new.element || after == FLOW && new.span == (0, 0)
}

/// Holds files to the lists. `all` is whether these are all there are, so that
/// each entry has to be needed.
fn sweep(paths: &[String], all: bool) -> usize {
    let (mut opened, mut wrong) = (0, Vec::new());
    let mut used = BTreeSet::new();
    let (mut needed, mut other_units) = (BTreeSet::new(), BTreeSet::new());
    for path in paths {
        let Some(project) = open(path) else { continue };
        opened += 1;
        let (old, new, _) = sides(&project);
        // A model that nothing is said of any more had rows that name variables,
        // all of which are listed.
        let has_named = |m: &&str| old.iter().any(|r| r.model == **m && r.variable.is_some());
        let is_same = models(&new).is_subset(&models(&old))
            && models(&old).difference(&models(&new)).all(has_named);
        if !is_same {
            wrong.push(format!("{path}: of other models: {old:#?} and {new:#?}"));
        }
        let (named, by_new) = (variables(&old), variables(&new));
        let only_old: Vec<&str> = named.difference(&by_new).copied().collect();
        let only_new: Vec<&str> = by_new.difference(&named).copied().collect();
        let listed = NAMED.iter().find(|n| n.0 == path);
        if (&only_old[..], &only_new[..]) != listed.map_or((&[][..], &[][..]), |n| (n.1, n.2)) {
            wrong.push(format!("{path}: only the older pass names {only_old:?}, and only simlin-compiler {only_new:?}: {new:#?}"));
        }
        needed.extend(listed.map(|n| n.0));
        let units: BTreeSet<&str> = UNITS.iter().filter(|u| u.0 == path).map(|u| u.1).collect();
        let of_model = |r: &&Row| r.variable.is_none() && !r.model.is_empty();
        let is_in = |row: &Row, names: &[&str]| {
            let variable = row.variable.as_deref();
            variable.is_some_and(|v| names.contains(&v) || units.contains(v))
        };
        for row in old.iter().filter(|r| !of_model(r)) {
            if new.iter().any(|n| is_said(row, n, &mut used)) {
                continue;
            }
            other_units.extend(row.variable.clone().filter(|v| units.contains(&v[..])));
            if !is_in(row, &only_old) {
                wrong.push(format!("{path}: gone: {row:?} in {new:#?}"));
            }
        }
        for row in &new {
            if !is_in(row, &only_new) && !old.iter().any(|o| is_said(o, row, &mut used)) {
                wrong.push(format!("{path}: more than was said: {row:?} by {old:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    if all {
        let named: BTreeSet<&str> = NAMED.iter().map(|n| n.0).collect();
        assert_eq!(needed, named, "a file that is listed is gone");
        assert_eq!(
            used.len(),
            WORDS.len(),
            "words that are listed are not said: {used:?}"
        );
        assert_eq!(
            other_units.len(),
            UNITS.len(),
            "units that are listed are the same"
        );
    }
    opened
}

/// A file with each kind of difference, and one that has a conveyor, which another engine runs.
const A_FEW: &[&str] = &[
    "test/ai-information/GeneratedByAIThenEdited.stmx",
    "test/conveyors/covid19_severity.stmx",
    "test/test-models/samples/Lotka_Volterra/Lotka_Volterra.mdl",
    "test/test-models/samples/Workforce/workforce.mdl",
    "test/test-models/samples/teacup/teacup_legacy.stmx",
    "test/test-models/tests/except/test_except.mdl",
    "test/test-models/tests/smooth_and_stock/test_smooth_and_stock.mdl",
    "test/test-models/tests/subscript_copy/test_subscript_copy.mdl",
];

#[test]
fn a_few_models_have_the_same_said_of_their_units() {
    let paths: Vec<String> = A_FEW.iter().map(|p| p.to_string()).collect();
    assert_eq!(sweep(&paths, false), paths.len());
}

#[test]
#[ignore = "every corpus model checked by both; run under the gates profile"]
fn every_corpus_model_has_the_same_said_of_its_units() {
    let opened = sweep(&corpus(), true);
    assert!(opened >= 480, "{opened} models opened");
}

/// What the older pass names of Workforce when every stock has a flow that there
/// is none of: it takes its units from one stock, which counts tasks, and holds
/// the others to them.
const OF_A_FLOW_OF_NOTHING: [&str; 2] = ["expert-hours_worked_per_week", "hiring"];

/// Variables by their model and their name.
type Variables = BTreeSet<(String, String)>;

/// Why a row of the older pass is not there for a project that is broken in some
/// way, if there is a reason. `wrong` are the variables whose equations have
/// something else wrong with them, and `changed` those that the break gave
/// another equation; `was` is what the older pass says of the whole model.
fn excused(
    (path, what): (&str, &str),
    row: &Row,
    wrong: &Variables,
    changed: &Variables,
    (was, new): (&[Row], &[Row]),
) -> Option<&'static str> {
    let variable = row.variable.as_deref()?;
    let of = |r: &Row| (r.model.clone(), r.variable.clone().unwrap_or_default());
    let named = NAMED.iter().find(|n| n.0 == path);
    if wrong.contains(&of(row)) {
        return Some("its equation is wrong, and that is told");
    }
    if named.is_some_and(|n| n.1.contains(&variable)) {
        return Some("it is listed");
    }
    // It reads something that gives no units, which the older pass took from the
    // equation that was changed. That one is told of, and there was nothing
    // wrong with this one.
    let is_as_it_was = !changed.contains(&of(row)) && was.iter().all(|r| of(r) != of(row));
    if is_as_it_was && new.iter().any(|r| changed.contains(&of(r))) {
        return Some("it is right, and what is wrong is told");
    }
    let is_of_nothing = what == "a flow of nothing"
        && path.ends_with("/workforce.mdl")
        && OF_A_FLOW_OF_NOTHING.contains(&variable);
    is_of_nothing.then_some("the units of a flow that there is none of")
}

/// The variables of a project that have another equation in another version of it.
fn changed(whole: &Project, broken: &Project) -> Variables {
    let mut all = Variables::new();
    for model in &whole.models {
        let other = broken.get_model(&model.name);
        for variable in &model.variables {
            let ident = variable.get_ident();
            let now = other.and_then(|m| m.get_variable(ident));
            if now.is_some_and(|v| v.get_equation() != variable.get_equation()) {
                let names = [&model.name, ident].map(|name| canonicalize(name).into_owned());
                let [model, variable] = names;
                all.insert((model, variable));
            }
        }
    }
    all
}

/// Whether any of some variables is a parameter of a macro, whose own equation no
/// call of it reads: the reader made it up.
fn has_parameter(project: &Project, variables: &Variables) -> bool {
    project.models.iter().any(|model| {
        let parameters = model.macro_spec.iter().flat_map(|m| &m.parameters);
        let name = canonicalize(&model.name).into_owned();
        let mut of = parameters.map(|p| (name.clone(), canonicalize(p).into_owned()));
        of.any(|parameter| variables.contains(&parameter))
    })
}

/// Holds every way to break some files to [`excused`], and says how many of the
/// broken projects have something said of their units.
fn break_all(paths: &[String]) -> usize {
    let (mut told, mut wrong) = (0, Vec::new());
    for (nth, path) in paths.iter().enumerate() {
        let Some(whole) = open(path) else { continue };
        let (was, _, _) = sides(&whole);
        for (k, way) in BREAKS.iter().enumerate() {
            let what = way.0;
            let project = broken(&whole, way, (nth * 31 + k) as u64);
            let changed = changed(&whole, &project);
            let (old, new, faults) = sides(&project);
            told += usize::from(!new.is_empty());
            let of = |r: &Row| (r.model.clone(), r.variable.clone().unwrap_or_default());
            let mut gone = Vec::new();
            for row in old.iter().filter(|r| r.variable.is_some()) {
                if new.iter().any(|n| of(n) == of(row)) {
                    continue;
                }
                match excused((path, what), row, &faults, &changed, (&was, &new)) {
                    Some(_) => gone.push(&row.model[..]),
                    None => wrong.push(format!("{path}, {what}: gone: {row:?} in {new:#?}")),
                }
            }
            // The row of a model as a whole goes with those of its variables.
            // Where it has no other it is about those that give no units, or a
            // macro by its parameters' own equations.
            for model in models(&old).difference(&models(&new)) {
                let is_alone = old
                    .iter()
                    .all(|r| r.model != *model || r.variable.is_none());
                let is_excused = gone.contains(model)
                    || what == "a flow of nothing"
                    || is_alone && faults.iter().any(|f| f.0 == *model)
                    || is_alone && has_parameter(&project, &changed);
                if !is_excused {
                    wrong.push(format!(
                        "{path}, {what}: nothing is said of {model}: {old:#?}"
                    ));
                }
            }
            // What is said now and was not is a mistake in what a table is read
            // at.
            for model in models(&new).difference(&models(&old)) {
                if what != "a circle" {
                    wrong.push(format!("{path}, {what}: said of {model} alone: {new:#?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    told
}

#[test]
fn a_model_that_is_broken_has_the_same_said_of_the_rest() {
    let paths = [
        "test/test-models/samples/Workforce/workforce.mdl",
        "test/test-models/samples/teacup/teacup.stmx",
        "test/test-models/tests/subscript_copy/test_subscript_copy.mdl",
    ];
    assert!(break_all(&paths.map(String::from)) > 50);
}

#[test]
#[ignore = "every corpus model broken in each way; run under the gates profile"]
fn every_corpus_model_that_is_broken_has_the_same_said_of_the_rest() {
    assert!(break_all(&corpus()) > 600);
}

/// What no corpus model has wrong, and the older pass says well: the two say the
/// same, by the same code, of the same place.
#[test]
fn what_is_said_of_a_function_is_the_same() {
    let base = || {
        TestProject::new("words")
            .with_time_units("day")
            .aux_with_units("a", "1", Some("widget"))
            .aux_with_units("b", "2", Some("gadget"))
            .aux_with_units("t", "3", Some("day"))
    };
    let of = |project: &Project| {
        let mut db = SimlinDb::default();
        let source = sync_from_datamodel_incremental(&mut db, project, None).project;
        let all = collect_all_diagnostics(&db, source, LtmOverlay::Off);
        let is_shown = |d: &&Diagnostic| {
            // The model's own row is left out, as everywhere here.
            matches!(d.error, DiagnosticError::Unit(_))
                && (d.variable.is_some() || d.model.is_empty())
        };
        let rows = |all: &[Diagnostic]| -> Vec<(ErrorCode, String)> {
            let one = |d: &Diagnostic| (d.code(), d.reason().unwrap_or_default().to_string());
            all.iter().filter(is_shown).map(one).collect()
        };
        (rows(&all), rows(&check(project)))
    };
    for equation in [
        "IF t > 1 THEN a ELSE b",
        "SSHAPE(0.5, b, a)",
        "SAFEDIV(a, t, b)",
        "PREVIOUS(a, b)",
        "SQRT(a)",
        "a ^ 1.5",
    ] {
        let project = base().aux_with_units("x", equation, Some("widget"));
        let (old, new) = of(&project.build_datamodel());
        assert_eq!((old.len(), &old), (1, &new), "{equation}");
    }
    // What is no units, by what it says and not by its code: the older pass has
    // many of those.
    for (units, says) in [
        ("each(widget)", "units cannot contain a function call"),
        ("widget[1]", "units cannot contain a subscript"),
        (
            "widget + gadget",
            "units can only be multiplied and divided",
        ),
    ] {
        let project = base().aux_with_units("x", "1", Some(units));
        let (old, new) = of(&project.build_datamodel());
        assert!(old[0].1.contains(says), "{old:?}");
        assert_eq!(
            (new[0].0, &new[0].1),
            (ErrorCode::UnitDefinitionErrors, &old[0].1)
        );
    }
    // A unit that is declared twice has a code of its own.
    let twice = base().unit("km", Some("widget")).unit("km", Some("gadget"));
    let shared = base()
        .unit_with_aliases("km", &["k"])
        .unit_with_aliases("kg", &["k"]);
    for project in [twice, shared] {
        let (old, new) = of(&project.build_datamodel());
        let codes = |rows: &[(ErrorCode, String)]| rows.iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(codes(&old), [ErrorCode::DuplicateUnit]);
        assert_eq!(codes(&new), codes(&old), "{new:?}");
    }
}

/// Each unit of World3 made wrong in turn: what the older pass notices is
/// noticed.
#[test]
#[ignore = "hundreds of checks by both; run under the gates profile"]
fn a_wrong_unit_that_the_older_pass_notices_is_noticed() {
    let whole = open("test/metasd/WRLD3-03/wrld3-03.mdl").expect("the model opens");
    let mut noticed = 0;
    for nth in 0.. {
        let Some((project, name)) = with_other_units(&whole, nth) else {
            break;
        };
        let (old, new, _) = sides(&project);
        assert!(old.is_empty() || !new.is_empty(), "{name}: {old:#?}");
        noticed += usize::from(!old.is_empty());
    }
    assert!(noticed > 280, "{noticed}");
}

/// The units of every variable of the corpus, and its units of time.
#[test]
#[ignore = "every corpus model; run under the gates profile"]
fn every_text_of_units_in_the_corpus_is_read_alike() {
    let mut texts = 0;
    for path in corpus() {
        let Some(project) = open(&path) else { continue };
        let context = Context::new_with_builtins(&project.units, &project.sim_specs).0;
        let reader = UnitReader::new(&project);
        let time = simlin_engine::units_check::model_time_units(&context);
        assert_eq!(reader.time(), time, "{path}");
        let variables = project.models.iter().flat_map(|m| m.variables.iter());
        for text in variables.filter_map(|v| v.get_units()) {
            let old = parse_units(&context, Some(text));
            assert_eq!(reader.read(text), old.ok().flatten(), "{path}: {text:?}");
            texts += 1;
        }
    }
    assert!(texts > 4_000, "{texts} texts");
}

/// What texts of units are made of, and what is not a part of any.
const PIECES: &[&str] = &[
    "widget", "Year", "yr", "yrs", "$", "Dollars", "per_week", "Weeks", "dmnl", "Fraction", "mm",
    "\u{b5}g", "\"a b\"", "1", "1", "2", "1.5", "0", " ", " ", "\t", "*", "*", "/", "/", "/", "^2",
    "^-1", "^(+3)", "^", "(", ")", "(", ")", "-", "+", "%", "[", "{a note}", ",", "a.b",
];

/// Whether a text has a number that is worked out from others, which the older
/// pass reads and simlin-compiler does not: `m^(1+1)`, `m^2^2`, `2/2/m`, `+1/m`.
/// No model has one.
fn has_worked_out_number(text: &str) -> bool {
    let text = text.replace("{a note}", "").replace("(+3)", "3");
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let is_in_number = |c: char| c.is_ascii_digit() || "+-.".contains(c);
    let mut parts = text.split('^');
    let base = parts.next().unwrap_or_default().to_string();
    // What is raised in `(m^2)^2` is all that is in the brackets.
    let exponents: Vec<&str> = parts.collect();
    let is_chain = exponents
        .iter()
        .rev()
        .skip(1)
        .any(|s| s.chars().all(is_in_number));
    let after = exponents.iter().map(|s| s.trim_start_matches(is_in_number));
    let rest: String = after.fold(base, |all, s| all + s);
    is_chain
        || exponents.iter().any(|s| s.starts_with('('))
        || rest.contains(['0', '2', '5', '+', '-'])
}

proptest! {
    #[test]
    fn a_text_of_units_is_read_alike(
        pieces in proptest::collection::vec(proptest::sample::select(PIECES), 1..9)
    ) {
        let text = pieces.concat();
        let project = TestProject::new("units").build_datamodel();
        let new = UnitReader::new(&project).read(&text);
        if new.is_none() && has_worked_out_number(&text) {
            return Ok(());
        }
        let context = Context::new_with_builtins(&project.units, &project.sim_specs).0;
        let old = parse_units(&context, Some(&text)).ok().flatten();
        prop_assert_eq!(new, old, "{:?}", text);
    }
}
