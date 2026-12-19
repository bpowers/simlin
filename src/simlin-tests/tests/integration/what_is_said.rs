// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a host has to say of a project, held to what the bytecode compiler says
//! of it for as long as there is one: over the corpus, and over every model of
//! it broken in each of [`BREAKS`]' ways. Units are not looked at here.
//!
//! Each thing the bytecode compiler says has one that is as good
//! ([`is_as_good`]): of the same variable, as grave, of the same kind, and at
//! the same place in the same element's text. What does not is on a list with
//! the reason, by what the two say, and so is what is said besides. The lists
//! are ratchets both ways: a difference that is on none of them fails the sweep,
//! and so does an entry that nothing differs by.

use std::collections::{BTreeMap, BTreeSet};

use simlin_base::canonicalize;
use simlin_base::common::ErrorCode::{self, *};
use simlin_base::datamodel::{self, Project};
use simlin_engine::db::{
    Diagnostic, DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
};
use simlin_engine::simulation::{Compilation, units};

use crate::test_helpers::corpus;
use crate::two_engines::{is_special, open};

/// Every equation of a variable.
fn texts(v: &mut datamodel::Variable) -> Vec<&mut String> {
    let equation = match v {
        datamodel::Variable::Stock(s) => &mut s.equation,
        datamodel::Variable::Flow(f) => &mut f.equation,
        datamodel::Variable::Aux(a) => &mut a.equation,
        datamodel::Variable::Module(_) => return Vec::new(),
    };
    match equation {
        datamodel::Equation::Scalar(text) | datamodel::Equation::ApplyToAll(_, text) => vec![text],
        datamodel::Equation::Arrayed(_, elements, rest, _) => {
            elements.iter_mut().map(|e| &mut e.1).chain(rest).collect()
        }
    }
}

/// Ways to break a project, each with what it is called. One that has nothing
/// to break in a project leaves it as it is.
type Break = (
    &'static str,
    fn(&mut Project, &mut dyn FnMut(usize) -> usize),
);

/// Changes one variable of one model that has any.
fn one_variable(
    project: &mut Project,
    pick: &mut dyn FnMut(usize) -> usize,
    change: impl FnOnce(&mut Vec<datamodel::Variable>, usize, &mut dyn FnMut(usize) -> usize),
) {
    let with_some = |m: &&mut datamodel::Model| !m.variables.is_empty();
    let mut models: Vec<_> = project.models.iter_mut().filter(with_some).collect();
    if models.is_empty() {
        return;
    }
    let model = models.swap_remove(pick(models.len()));
    let at = pick(model.variables.len());
    model.variables.rewrite(|all| change(all, at, pick));
}

/// Adds to the end of one equation.
fn append(project: &mut Project, pick: &mut dyn FnMut(usize) -> usize, tail: &str) {
    one_variable(project, pick, |all, at, pick| {
        let mut texts = texts(&mut all[at]);
        if !texts.is_empty() {
            let at = pick(texts.len());
            texts[at].push_str(tail);
        }
    });
}

const BREAKS: &[Break] = &[
    ("a variable is gone", |p, pick| {
        one_variable(p, pick, |all, at, _| drop(all.remove(at)));
    }),
    ("two variables of one name", |p, pick| {
        one_variable(p, pick, |all, at, _| {
            let mut other = all[at].clone();
            other.set_ident(other.get_ident().to_uppercase());
            all.push(other);
        });
    }),
    ("no equation", |p, pick| {
        one_variable(p, pick, |all, at, _| {
            texts(&mut all[at]).into_iter().for_each(String::clear);
        });
    }),
    ("a name of nothing", |p, pick| append(p, pick, " + nosuch")),
    ("a subscript of nothing", |p, pick| {
        append(p, pick, " * nosuch[1]")
    }),
    ("no end", |p, pick| append(p, pick, " + (")),
    ("no equation's letter", |p, pick| append(p, pick, " }")),
    ("no such function", |p, pick| {
        append(p, pick, " + nofunc(3)")
    }),
    ("too few arguments", |p, pick| {
        append(p, pick, " + LOOKUP(1)")
    }),
    ("too many arguments", |p, pick| {
        append(p, pick, " + ABS(1, 2, 3)")
    }),
    ("a circle", |p, pick| {
        one_variable(p, pick, |all, at, _| {
            let name = format!(" + \"{}\"", all[at].get_ident().replace('\n', "\\n"));
            texts(&mut all[at])
                .into_iter()
                .for_each(|t| t.push_str(&name));
        });
    }),
    ("a flow of nothing", |p, pick| {
        one_variable(p, pick, |all, _, _| {
            for v in all {
                if let datamodel::Variable::Stock(s) = v {
                    s.inflows.push("nosuch".to_string());
                }
            }
        });
    }),
    ("a table that falls", |p, pick| {
        one_variable(p, pick, |all, _, _| {
            for v in all {
                if let datamodel::Variable::Aux(datamodel::Aux { gf: Some(gf), .. }) = v {
                    gf.x_points = Some((0..gf.y_points.len()).map(|i| -(i as f64)).collect());
                }
            }
        });
    }),
    ("no dimension", |p, pick| {
        if !p.dimensions.is_empty() {
            p.dimensions.remove(pick(p.dimensions.len()));
        }
    }),
    ("two dimensions of one name", |p, pick| {
        if !p.dimensions.is_empty() {
            let mut other = p.dimensions[pick(p.dimensions.len())].clone();
            other.name = other.name.to_uppercase();
            p.dimensions.push(other);
        }
    }),
    ("an element is gone", |p, pick| {
        if !p.dimensions.is_empty() {
            let at = pick(p.dimensions.len());
            match &mut p.dimensions[at].elements {
                datamodel::DimensionElements::Named(names) => drop(names.pop()),
                datamodel::DimensionElements::Indexed(n) => *n = n.saturating_sub(1),
            }
        }
    }),
    ("a module's model is gone", |p, _| drop(p.models.pop())),
    ("a module of nothing", |p, _| {
        for model in &mut p.models {
            model.variables.rewrite(|all| {
                for v in all {
                    if let datamodel::Variable::Module(m) = v {
                        m.references.iter_mut().for_each(|r| r.src += "zq");
                    }
                }
            });
        }
    }),
    ("two models of one name", |p, _| {
        let mut other = p.models[0].clone();
        other.name = other.name.to_uppercase();
        p.models.push(other);
    }),
    ("a clock that stands still", |p, _| {
        p.sim_specs.dt = datamodel::Dt::Dt(0.0);
    }),
    ("a clock that goes back", |p, _| {
        p.sim_specs.stop = p.sim_specs.start - 5.0
    }),
];

/// The variable a row is about, by the one that a person wrote.
fn whose(d: &Diagnostic) -> String {
    let named = d.owner.as_deref().or(d.variable.as_deref());
    let named = canonicalize(named.unwrap_or_default());
    // One of the two has it as it is written, and a name can have a canonical
    // form that has another: `\\N` is `\\n`, and that a space.
    canonicalize(&named).into_owned()
}

fn show(d: &Diagnostic) -> String {
    let element = d.element().map(|e| format!("[{e}]")).unwrap_or_default();
    let place = d
        .location()
        .map(|l| format!(" at {}..{}", l.start, l.end))
        .unwrap_or_default();
    format!(
        "{:?} {} {}.{}{element}{place}: {}",
        d.severity,
        d.code(),
        d.model,
        whose(d),
        d.reason().unwrap_or("(no reason)")
    )
}

/// What a code is called here: a text that is no equation is told in a sentence
/// that says what is wrong with it, and one code stands for it.
fn kind(code: ErrorCode) -> ErrorCode {
    match code {
        InvalidToken | UnrecognizedEof | ExtraToken | UnclosedComment | UnclosedQuotedIdent
        | ExpectedNumber | ExpectedInteger | ExpectedIdent => UnrecognizedToken,
        code => code,
    }
}

/// Where a row points in an equation, if it does.
fn place(d: &Diagnostic) -> Option<(u16, u16)> {
    let place = d.location().map(|l| (l.start, l.end));
    place.filter(|p| *p != (0, 0))
}

fn is_same_variable(old: &Diagnostic, new: &Diagnostic) -> bool {
    // What is wrong with how a module is connected was said of no variable, and
    // is said of the module.
    let is_named = |d: &Diagnostic| {
        let named = format!("module '{}'", whose(new));
        d.variable.is_none() && d.reason().is_some_and(|r| r.starts_with(&named))
    };
    canonicalize(&old.model) == canonicalize(&new.model)
        && (whose(old) == whose(new) || is_named(old))
}

/// Whether what is said of one element was said at a place that is now said of
/// all: the text is that of all of them, and each has the fault.
fn is_of_all(old: &Diagnostic, new: &Diagnostic) -> bool {
    new.element().is_none() && place(old).is_some() && place(old) == place(new)
}

/// Whether what is said now of a variable is no worse than what was: as grave,
/// of one kind, and wherever the other had a place, an element, or a read to
/// name, with the same.
fn is_as_good(old: &Diagnostic, new: &Diagnostic) -> bool {
    let is_as_grave =
        new.severity == DiagnosticSeverity::Error || old.severity == DiagnosticSeverity::Warning;
    is_same_variable(old, new)
        && is_as_grave
        && kind(old.code()) == kind(new.code())
        && (place(old).is_none() || place(old) == place(new))
        && (old.element().is_none() || old.element() == new.element() || is_of_all(old, new))
        && (old.read_past().is_none() || old.read_past() == new.read_past())
        && (old.mismatched_read().is_none() || old.mismatched_read() == new.mismatched_read())
        && new.reason().is_some_and(|r| !r.is_empty())
}

/// What is said now of a variable that something was said of.
#[derive(Clone, Copy, Debug)]
enum Now {
    /// Nothing.
    Nothing,
    /// Something of one of these codes.
    One(&'static [ErrorCode]),
    /// What is wrong with it, if anything is.
    Whatever,
}
use Now::{Nothing, One, Whatever};

/// What has nothing as good, by its code and a part of what it says, what is
/// said now, and why.
type Differs = (ErrorCode, &'static str, Now, &'static str);

const LACKS: &str = "the bytecode compiler lacks it";
const COMES_OF_IT: &str =
    "it comes of what is wrong with another variable, which is told of that one";
const FIRST: &str = "an equation is told one fault at a time, and another of its is found first";
const FIRST_OF_ALL: &str =
    "what the variable itself is, as its dimensions, comes before its equations";
const SAME: &str = "the same in other words";
const RELATED: &str =
    "that the dimensions are not related, in place of what the search for it came to";
const LEFT_OUT: &str = "an equation for an element that there is none of is left out, and not read";

#[rustfmt::skip]
const DIFFERS: &[Differs] = &[
    (BadBuiltinArgs, "", One(&[BadTable, MismatchedDimensions, UnknownDependency]), FIRST),
    (BadBuiltinArgs, "", One(&[MissingElementEquation]), LEFT_OUT),
    (BadModuleInputSrc, "does not name a variable in model", One(&[UnknownDependency]), SAME),
    (CircularDependency, "depends on itself", Nothing, "elements that wait for each other have an order, which one that is wrong hid"),
    (CircularDependency, "depends on itself", One(&[MismatchedDimensions, UnknownDependency, UnrecognizedToken]), FIRST),
    (DimensionInScalarContext, "", One(&[MismatchedDimensions]), SAME),
    (DoesNotExist, "is not a variable this equation can read", One(&[UnknownDependency]), SAME),
    (DoesNotExist, "is not a variable this equation can read", One(&[MismatchedDimensions]), RELATED),
    (DoesNotExist, "is not a variable this equation can read", One(&[SubscriptOutOfRange]), "an element of another dimension is a number, and here it is past the end"),
    (DoesNotExist, "is not a variable this equation can read", One(&[UnknownElementSubscript]), LEFT_OUT),
    (DoesNotExist, "is not a variable this equation can read", One(&[EmptyEquation]), "what is wrong with the variable itself, in place of what comes of it"),
    (EmptyEquation, "has no equation", Nothing, "an input that is given its value needs no equation"),
    (Generic, "Invalid active subscript", One(&[MismatchedDimensions]), RELATED),
    (Generic, "exists but could not translate subscript", One(&[MismatchedDimensions]), RELATED),
    (LookupReferencedWithoutArgument, "is a lookup table", One(&[BadTable]), SAME),
    (MismatchedDimensions, "which the variable reading it is not", Nothing, "one array is read over another dimension that has its elements"),
    (MismatchedDimensions, "which the variable reading it is not", One(&[BadModuleInputDst]), "a port takes the dimensions that its own equation has"),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", Nothing, COMES_OF_IT),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", One(&[BadTable, MismatchedDimensions]), FIRST),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", One(&[BadDimensionName]), FIRST_OF_ALL),
    (MismatchedDimensions, "is not an element of the variable's dimensions", One(&[UnknownElementSubscript]), LEFT_OUT),
    (MissingElementEquation, "", One(&[BadDimensionName]), FIRST_OF_ALL),
    (NotSimulatable, "DELAY (Vensim's DELAY FIXED)", Whatever, LACKS),
    (NotSimulatable, "implicit variable", One(&[UnknownDependency]), SAME),
    (NotSimulatable, "ALLOCATE AVAILABLE reads four numbers", One(&[BadBuiltinArgs]), SAME),
    (NotSimulatable, "no graphical function found for", Nothing, COMES_OF_IT),
    (NotSimulatable, "no graphical function found for", One(&[BadTable]), SAME),
    (TodoStarRange, "is not supported where the element varies", One(&[MismatchedDimensions]), RELATED),
    (UnknownBuiltin, "'cosh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'forcst' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'game' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'power' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'prod' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'sinh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'tanh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "of order", Whatever, LACKS),
    (UnknownBuiltin, "order argument must be the literal", Whatever, LACKS),
    (UnknownBuiltin, "is not a known function", One(&[BadBuiltinArgs, BadTable, MismatchedDimensions, UnknownBuiltin, UnknownDependency]), FIRST),
    (UnknownDependency, "is not a variable of model", One(&[BadTable, MismatchedDimensions, UnknownDependency]), FIRST),
    (UnknownDependency, "is not a variable of model", One(&[BadDimensionName, BadModelName]), FIRST_OF_ALL),
    (UnknownDependency, "is not a variable of model", One(&[UnknownElementSubscript]), LEFT_OUT),
    (UnknownElementSubscript, "does not name an element", One(&[MismatchedDimensions]), FIRST_OF_ALL),
    (UnrecognizedToken, "", One(&[BadDimensionName, MismatchedDimensions]), FIRST_OF_ALL),
    (UnrecognizedToken, "", One(&[UnknownElementSubscript]), LEFT_OUT),
    (UnrecognizedToken, "", One(&[UnrecognizedToken]), "the place is that of the first word that does not belong, and not the one after"),
];

/// What is said that was not, by its code and a part of what it says, and why.
#[rustfmt::skip]
const BESIDES: &[(ErrorCode, &str, &str)] = &[
    (BadDimensionName, "is a part of", "what is wrong with a dimension is told of whatever is over it"),
    (MismatchedDimensions, "is a part of", "what is wrong with a dimension is told of whatever is over it"),
    (BadModelName, "there is no model named", "a project without the model that is to run"),
    (CircularDependency, "depends on itself", "every circle there is, and not the first alone"),
    (DuplicateVariable, "two dimensions", "which was not told"),
    (UnknownDependency, "is a module: name one of its variables", "a module's name read as a value, which was not told"),
    (UnknownDependency, "there is no variable named", "a macro's output that is gone, and was read as nothing"),
];

/// Everything the lists were needed for, by their entries' numbers.
#[derive(Default)]
struct Needed {
    /// An entry, and which of the codes it has.
    differs: BTreeSet<(usize, usize)>,
    besides: BTreeSet<usize>,
}

/// Holds what is said of a project to what the bytecode compiler says.
fn compare(project: &Project, said: &[Diagnostic], needed: &mut Needed) -> Vec<String> {
    let mut db = SimlinDb::default();
    let source = db.sync(project);
    let told = collect_all_diagnostics(&db, source, LtmOverlay::Off);
    let of_equations = |d: &&Diagnostic| !units::is_of_units(d.category());
    let told: Vec<&Diagnostic> = told.iter().filter(of_equations).collect();
    let said: Vec<&Diagnostic> = said.iter().filter(of_equations).collect();
    let mut wrong = Vec::new();
    for old in &told {
        if said.iter().any(|new| is_as_good(old, new)) {
            continue;
        }
        let of_it: Vec<&&Diagnostic> = said.iter().filter(|n| is_same_variable(old, n)).collect();
        let reason = old.reason().unwrap_or_default();
        let is_now = |now: Now| match now {
            Nothing => of_it.is_empty().then_some(0),
            Whatever => Some(0),
            One(codes) => {
                let is_said = |code: &ErrorCode| of_it.iter().any(|n| kind(n.code()) == *code);
                codes.iter().position(is_said)
            }
        };
        let entry = DIFFERS.iter().enumerate().find_map(|(k, row)| {
            let is_it = row.0 == kind(old.code()) && reason.contains(row.1);
            is_it.then(|| is_now(row.2)).flatten().map(|code| (k, code))
        });
        match entry {
            Some(entry) => drop(needed.differs.insert(entry)),
            None => {
                let of_it: Vec<String> = of_it.iter().map(|n| show(n)).collect();
                let now = of_it.join("\n    and ");
                wrong.push(format!("was {}\n    now {now}", show(old)));
            }
        }
    }
    for new in &said {
        if told.iter().any(|old| is_same_variable(old, new)) {
            continue;
        }
        let reason = new.reason().unwrap_or_default();
        let entry = BESIDES
            .iter()
            .position(|(code, says, _)| *code == new.code() && reason.contains(says));
        match entry {
            Some(k) => drop(needed.besides.insert(k)),
            None => wrong.push(format!("besides {}", show(new))),
        }
    }
    wrong
}

/// Holds a host to what it has to say of projects as they are and broken: what
/// the bytecode compiler says too; and that one that is refused has an error
/// that is listed, and that one that runs has none of the model that runs but of
/// a table that nothing uses. How many were refused of each kind of break.
fn sweep(paths: &[String]) -> (Vec<(&'static str, usize)>, Needed) {
    let mut refused: Vec<(&str, usize)> = BREAKS.iter().map(|b| (b.0, 0)).collect();
    let mut needed = Needed::default();
    let mut wrong: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (nth, path) in paths.iter().enumerate() {
        let Some(whole) = open(path) else { continue };
        if is_special(&whole) || whole.models.is_empty() {
            continue;
        }
        let main = whole
            .default_model()
            .map_or("main", |m| &m.name)
            .to_string();
        let as_it_is: Break = ("as it is", |_, _| {});
        for (k, (what, change)) in std::iter::once(&as_it_is).chain(BREAKS).enumerate() {
            let mut project = whole.clone();
            // A few numbers that differ from one to the next, and are the same
            // every time.
            let mut state = (nth * 31 + k) as u64;
            change(&mut project, &mut |n| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                (state >> 33) as usize % n
            });
            let compilation = Compilation::new(&project, &main);
            let said = compilation.diagnostics(&project);
            for w in compare(&project, said, &mut needed) {
                wrong.entry(w).or_default().push(format!("{path}, {what}"));
            }
            let is_error = |d: &&Diagnostic| d.severity == DiagnosticSeverity::Error;
            let errors: Vec<&Diagnostic> = said.iter().filter(is_error).collect();
            let refusal = compilation.refusal();
            if let Some((_, n)) = k.checked_sub(1).map(|k| &mut refused[k]) {
                *n += usize::from(refusal.is_some());
            }
            let good = match &refusal {
                // What is wrong with the clock is of the run, whose own error
                // a host lists.
                Some(e) => !errors.is_empty() || e.code == ErrorCode::BadSimSpecs,
                None => errors
                    .iter()
                    .filter(|d| !units::is_of_units(d.category()) && d.model == main)
                    .all(|d| d.code() == ErrorCode::BadTable),
            };
            if !good {
                let w = format!("refused for {refusal:?}, and told {errors:?}");
                wrong.entry(w).or_default().push(format!("{path}, {what}"));
            }
        }
    }
    let rows: Vec<String> = wrong
        .iter()
        .map(|(w, of)| format!("{w}\n    in {} such as {}", of.len(), of[0]))
        .collect();
    assert!(
        rows.is_empty(),
        "{} differ:\n{}",
        rows.len(),
        rows.join("\n")
    );
    (refused, needed)
}

/// A module, arrays, a table, and none of them.
const FEW: [&str; 4] = [
    "test/test-models/samples/teacup/teacup.xmile",
    "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
    "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
    "test/lookup_minimal/lookup_minimal.xmile",
];

#[test]
fn a_broken_model_is_told_of_as_well_as_it_was() {
    let (refused, _) = sweep(&FEW.map(String::from));
    // Of an array with an element less, the rest runs.
    let runs = "an element is gone";
    assert!(
        refused.iter().all(|r| r.1 > 0 || r.0 == runs),
        "{refused:?}"
    );
}

#[test]
#[ignore = "every corpus model as it is and broken in each way, on both compilers; run under the gates profile"]
fn every_corpus_model_is_told_of_as_well_as_it_was() {
    let (refused, mut needed) = sweep(&corpus());
    println!("{refused:?}");
    assert!(refused.iter().all(|r| r.1 > 5), "{refused:?}");
    // What is broken in a model goes by its place in the list, so the few by
    // themselves are broken in other places.
    let (_, few) = sweep(&FEW.map(String::from));
    needed.differs.extend(few.differs);
    needed.besides.extend(few.besides);
    let mut idle = Vec::new();
    for (k, row) in DIFFERS.iter().enumerate() {
        let codes = match row.2 {
            One(codes) => codes.len(),
            Nothing | Whatever => 1,
        };
        let is_idle = |code: &usize| !needed.differs.contains(&(k, *code));
        let idle_codes = (0..codes).filter(is_idle);
        idle.extend(idle_codes.map(|code| (row.0, row.1, row.2, code)));
    }
    assert!(idle.is_empty(), "nothing differs by these: {idle:#?}");
    let idle: Vec<_> = BESIDES
        .iter()
        .enumerate()
        .filter(|(k, _)| !needed.besides.contains(k))
        .map(|(_, row)| row)
        .collect();
    assert!(idle.is_empty(), "nothing is said by these: {idle:#?}");
}
