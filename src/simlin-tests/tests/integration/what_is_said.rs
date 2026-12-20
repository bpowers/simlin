// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a host has to say of a project, held to what the bytecode compiler says
//! of it for as long as there is one: over the corpus, and over every model of
//! it broken in each of [`BREAKS`]' ways, in a few places each. Units are not
//! looked at here.
//!
//! Each thing the bytecode compiler says has one that is as good
//! ([`is_as_good`]): of the same variable, as grave, of the same kind, and at
//! the same place in the same element's text. What does not is on a list with
//! the reason, by what the two say, and so is what is said besides. The lists
//! are ratchets both ways: a difference that is on none of them fails the sweep,
//! and so does an entry that nothing differs by.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use simlin_base::canonicalize;
use simlin_base::common::ErrorCode::{self, *};
use simlin_base::datamodel::{self, Project};
use simlin_engine::db::{
    Diagnostic, DiagnosticSeverity, LtmOverlay, SimlinDb, collect_all_diagnostics,
};
use simlin_engine::simulation::{Compilation, units};

use crate::corpus::{corpus, open};
use crate::ways_to_break::{BREAKS, broken};

/// A project without the equations that no run has: a default that is for no
/// element, which no editor shows, and one for an element that there is none of,
/// which is told of as that. The bytecode compiler reads both and tells what is
/// wrong in them. A break of one is no break of the model.
fn as_it_is_read(whole: &Project) -> Project {
    let mut project = whole.clone();
    let dimensions = &project.dimensions;
    let is_of = |element: &str, d: &String| {
        let named = |of: &&datamodel::Dimension| canonicalize(&of.name) == canonicalize(d);
        match dimensions.iter().find(named).map(|d| &d.elements) {
            Some(datamodel::DimensionElements::Named(names)) => names
                .iter()
                .any(|n| canonicalize(n) == canonicalize(element)),
            Some(datamodel::DimensionElements::Indexed(n)) => element
                .trim()
                .parse()
                .is_ok_and(|at: u32| (1..=*n).contains(&at)),
            None => true,
        }
    };
    for model in &mut project.models {
        model.variables.rewrite(|all| {
            for v in all {
                let equation = match v {
                    datamodel::Variable::Stock(s) => &mut s.equation,
                    datamodel::Variable::Flow(f) => &mut f.equation,
                    datamodel::Variable::Aux(a) => &mut a.equation,
                    datamodel::Variable::Module(_) => continue,
                };
                let datamodel::Equation::Arrayed(dims, elements, rest, applies) = equation else {
                    continue;
                };
                *rest = rest.take().filter(|_| *applies);
                elements.retain(|(at, ..)| {
                    let at: Vec<&str> = at.split(',').collect();
                    at.len() == dims.len() && at.iter().zip(&*dims).all(|(e, d)| is_of(e, d))
                });
            }
        });
    }
    project
}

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
    // A circle is of every variable that it goes by.
    let is_on_way = || {
        let way = old.reason().unwrap_or_default();
        (old.code(), new.code()) == (CircularDependency, CircularDependency)
            && way.split([' ', '\'', ':']).any(|name| name == whose(new))
    };
    canonicalize(&old.model) == canonicalize(&new.model)
        && (whose(old) == whose(new) || is_named(old) || is_on_way())
}

/// Whether what is said of one element was said at a place that is now said of
/// all: the text is that of all of them, and each has the fault.
fn is_of_all(old: &Diagnostic, new: &Diagnostic) -> bool {
    new.element().is_none() && place(old).is_some() && place(old) == place(new)
}

fn is_as_grave(old: &Diagnostic, new: &Diagnostic) -> bool {
    new.severity == DiagnosticSeverity::Error || old.severity == DiagnosticSeverity::Warning
}

/// Whether what is said now of a variable is no worse than what was: as grave,
/// of one kind, and wherever the other had a place, an element, or a read to
/// name, with the same.
fn is_as_good(old: &Diagnostic, new: &Diagnostic) -> bool {
    // How many subscripts there are comes before what each of them is.
    let is_of_count = new
        .reason()
        .is_some_and(|r| r.ends_with("is given") || r.ends_with("are given"));
    is_same_variable(old, new)
        && is_as_grave(old, new)
        && kind(old.code()) == kind(new.code())
        && (place(old).is_none() || place(old) == place(new))
        && (old.element().is_none() || old.element() == new.element() || is_of_all(old, new))
        && (old.read_past().is_none() || old.read_past() == new.read_past())
        && (old.mismatched_read().is_none()
            || old.mismatched_read() == new.mismatched_read()
            || is_of_count)
        && new.reason().is_some_and(|r| !r.is_empty())
}

/// What is said now of a variable that something was said of.
#[derive(Clone, Copy, Debug)]
enum Now {
    /// Nothing that is as grave.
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
const BY_ELEMENTS: &str = "one array is read over another dimension that has its elements";

#[rustfmt::skip]
const DIFFERS: &[Differs] = &[
    (BadDimensionName, "is not a declared dimension", One(&[MismatchedDimensions]), FIRST),
    (BadModuleInputSrc, "does not name a variable in model", One(&[UnknownDependency]), SAME),
    (CircularDependency, "depends on itself", Nothing, "a variable it goes by has another fault, which is told first; or there is an order, that of the elements, or of an array and its size"),
    (CircularDependency, "depends on itself", One(&[MismatchedDimensions, SubscriptOutOfRange, UnknownDependency, UnrecognizedToken]), FIRST),
    (DimensionInScalarContext, "", One(&[MismatchedDimensions]), SAME),
    (DoesNotExist, "is not a variable this equation can read", One(&[UnknownDependency]), SAME),
    (DoesNotExist, "is not a variable this equation can read", One(&[SubscriptOutOfRange]), SAME),
    (DoesNotExist, "is not a variable this equation can read", One(&[MismatchedDimensions]), RELATED),
    (DoesNotExist, "is not a variable this equation can read", One(&[UnrecognizedToken]), "an element's text that is no equation is told before what those of the others name"),
    (EmptyEquation, "has no equation", Nothing, "an input that is given its value needs no equation"),
    (EmptyEquation, "has no equation", One(&[DuplicateVariable]), "an input that is given its value needs no equation, and another has its name"),
    (Generic, "Invalid active subscript", One(&[MismatchedDimensions]), RELATED),
    (Generic, "exists but could not translate subscript", One(&[MismatchedDimensions]), RELATED),
    (Generic, "array-valued subscript expression", One(&[MismatchedDimensions]), SAME),
    (Generic, "array-valued subscript expression", Nothing, BY_ELEMENTS),
    (LookupReferencedWithoutArgument, "is a lookup table", One(&[BadTable]), SAME),
    (LookupReferencedWithoutArgument, "is a lookup table", Nothing, "a module can be given a table, which the bytecode compiler lacks"),
    (MismatchedDimensions, "which the variable reading it is not", Nothing, BY_ELEMENTS),
    (MismatchedDimensions, "which the variable reading it is not", One(&[BadTable, CircularDependency]), FIRST),
    (MismatchedDimensions, "'new_infections_by_severity' is arrayed over", One(&[MismatchedDimensions]), "a flow of an array of conveyors joins a stock that is not one, and another fault is found"),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", Nothing, COMES_OF_IT),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", One(&[BadTable, CircularDependency, MismatchedDimensions]), FIRST),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", One(&[BadDimensionName]), FIRST_OF_ALL),
    (MismatchedDimensions, "is subscripted on more dimensions than it has", One(&[NotSimulatable]), "a conveyor has one subscript more, for what is on it"),
    (MismatchedDimensions, "is not an element of the variable's dimensions", One(&[UnknownElementSubscript]), LEFT_OUT),
    (MissingElementEquation, "", One(&[BadDimensionName, MismatchedDimensions]), FIRST_OF_ALL),
    (NotSimulatable, "DELAY (Vensim's DELAY FIXED)", Whatever, LACKS),
    (NotSimulatable, "implicit variable", One(&[UnknownDependency]), SAME),
    (NotSimulatable, "ALLOCATE AVAILABLE reads four numbers", One(&[BadBuiltinArgs]), SAME),
    (NotSimulatable, "an array operand here must be a variable", Nothing, LACKS),
    (NotSimulatable, "and here it would need one for each element of an array inside it", Nothing, LACKS),
    (NotSimulatable, "and here it would need one for each element of an array inside it", One(&[MismatchedDimensions, UnknownDependency]), FIRST),
    (NotSimulatable, "is read over several elements, which ones the model works out as it runs", Nothing, LACKS),
    (NotSimulatable, "it reads are worked out as the model runs", One(&[BadBuiltinArgs]), LACKS),
    (NotSimulatable, "no graphical function found for", Nothing, COMES_OF_IT),
    (NotSimulatable, "no graphical function found for", One(&[BadTable]), SAME),
    (TodoStarRange, "is not supported where the element varies", One(&[MismatchedDimensions]), RELATED),
    (UnknownBuiltin, "'cosh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'forcst' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'game' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'lookupmean' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'power' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'prod' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'sinh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "'tanh' is not a known function", Whatever, LACKS),
    (UnknownBuiltin, "of order", Whatever, LACKS),
    (UnknownBuiltin, "order argument must be the literal", Whatever, LACKS),
    (UnknownBuiltin, "\"' is not a known function", Nothing, "a function or a table is called by its name in quotes too"),
    (UnknownBuiltin, "is not a known function", One(&[BadBuiltinArgs, MismatchedDimensions, UnknownBuiltin, UnknownDependency]), FIRST),
    (UnknownDependency, "is not a variable of model", One(&[BadTable, MismatchedDimensions, UnknownDependency]), FIRST),
    (UnknownDependency, "is not a variable of model", One(&[BadModelName]), FIRST_OF_ALL),
    (UnknownDependency, "is not a variable of model", One(&[SubscriptOutOfRange]), SAME),
    (UnknownDependency, "is not a variable of model", One(&[UnknownElementSubscript]), LEFT_OUT),
    (UnrecognizedToken, "", One(&[BadDimensionName]), FIRST_OF_ALL),
    (UnrecognizedToken, "", One(&[UnknownElementSubscript]), LEFT_OUT),
    (UnrecognizedToken, "", One(&[UnrecognizedToken]), "the place is that of the first word that does not belong, and not the one after"),
    (UnrecognizedToken, "", One(&[UnknownBuiltin, UnknownDependency]), "a name may have a space in it, as VECTOR SELECT has"),
];

/// What is said that was not, by its code and a part of what it says, and why.
#[rustfmt::skip]
const BESIDES: &[(ErrorCode, &str, &str)] = &[
    (BadDimensionName, "is a part of", "what is wrong with a dimension is told of whatever is over it"),
    (MismatchedDimensions, "is a part of", "what is wrong with a dimension is told of whatever is over it"),
    (MismatchedDimensions, "has no element for", "an array over another dimension was read by position, one element for another"),
    (MismatchedDimensions, "has no elements", "a dimension without elements, which was not told"),
    (BadModelName, "there is no model named", "a project without the model that is to run"),
    (CircularDependency, "depends on itself", "every circle there is, and not the first alone: some ran, with a wrong number"),
    (BadTable, "is a lookup table: give it a value", "a table read as a value inside a module, which was not told"),
    (DuplicateVariable, "two dimensions", "which was not told"),
    (EmptyEquation, "the leak has no leak fraction yet", "which counted as none that leaks"),
    (MismatchedDimensions, "is not over the same dimensions as it is", "a flow of a conveyor that is over other dimensions, which was told only as it ran"),
    (NotSimulated, "opened and saved, but not simulated", "a queue, which the bytecode compiler runs"),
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

/// What the two have to say of a project, units aside.
#[derive(Default)]
struct Both {
    /// The bytecode compiler.
    told: Vec<Diagnostic>,
    /// A host.
    said: Vec<Diagnostic>,
}

impl Both {
    fn of(project: &Project, compilation: &Compilation) -> Both {
        let mut db = SimlinDb::default();
        let source = db.sync(project);
        let of_equations = |d: &Diagnostic| !units::is_of_units(d.category());
        let mut told = collect_all_diagnostics(&db, source, LtmOverlay::Off);
        told.retain(of_equations);
        let mut said = compilation.diagnostics(project).to_vec();
        said.retain(of_equations);
        Both { told, said }
    }
}

/// Whether something is about what flows out of a conveyor or a queue. That is to
/// have no equation (XMILE 1.0 section 4.3), and nothing reads one that it has.
fn is_of_an_outflow(project: &Project, d: &Diagnostic) -> bool {
    let Some(model) = project.get_model(&d.model) else {
        return false;
    };
    model.variables.iter().any(|v| {
        let datamodel::Variable::Stock(s) = v else {
            return false;
        };
        let is_leak = |flow: &str| {
            let flow = model.get_variable(flow);
            matches!(flow, Some(datamodel::Variable::Flow(f)) if f.compat.leakage.is_some())
        };
        let is_it = |flow: &String| canonicalize(flow) == whose(d) && !is_leak(flow);
        (s.compat.conveyor.is_some() || s.compat.queue.is_some()) && s.outflows.iter().any(is_it)
    })
}

/// Holds what is said of a project to what the bytecode compiler says. `before`
/// is what was said of it before it was broken: that is no answer to what is
/// told of the break. But where a variable was in error already it still is, by
/// the fault that comes first, and the break of it is no more to tell.
fn compare(project: &Project, both: &Both, before: &Both, needed: &mut Needed) -> Vec<String> {
    let shown = |all: &[Diagnostic]| all.iter().map(show).collect::<BTreeSet<_>>();
    let (told_before, said_before) = (shown(&before.told), shown(&before.said));
    let mut wrong = Vec::new();
    for old in &both.told {
        let is_new = !told_before.contains(&show(old));
        let is_told_still = |n: &&Diagnostic| {
            n.severity == DiagnosticSeverity::Error
                && is_same_variable(old, n)
                && said_before.contains(&show(n))
        };
        if is_new && both.said.iter().any(|n| is_told_still(&n)) {
            continue;
        }
        let of_it: Vec<&Diagnostic> = both
            .said
            .iter()
            .filter(|n| is_same_variable(old, n))
            .filter(|n| !(is_new && said_before.contains(&show(n))))
            .collect();
        let is_good = of_it.iter().any(|new| is_as_good(old, new));
        if is_good || is_of_an_outflow(project, old) {
            continue;
        }
        let reason = old.reason().unwrap_or_default();
        let is_now = |now: Now| match now {
            Nothing => (!of_it.iter().any(|n| is_as_grave(old, n))).then_some(0),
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
    for new in &both.said {
        if both.told.iter().any(|old| is_same_variable(old, new)) {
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

/// What a sweep came to.
#[derive(Default)]
struct Swept {
    /// How many projects each kind of break has that do not run.
    refused: BTreeMap<&'static str, usize>,
    needed: Needed,
    /// Every difference that no list has, and where.
    wrong: BTreeMap<String, Vec<String>>,
}

impl Swept {
    fn and(mut self, other: Swept) -> Swept {
        for (what, n) in other.refused {
            *self.refused.entry(what).or_default() += n;
        }
        self.needed.differs.extend(other.needed.differs);
        self.needed.besides.extend(other.needed.besides);
        for (what, of) in other.wrong {
            self.wrong.entry(what).or_default().extend(of);
        }
        self
    }
}

/// Holds a host to what it has to say of one project: what the bytecode
/// compiler says too; and that one that is refused has an error that is listed,
/// and that one that runs has none of the model that runs but of a table that
/// nothing uses.
fn look(project: &Project, before: &Both, what: &'static str, place: &str) -> (Both, Swept) {
    let main = project.default_model().map_or("main", |m| &m.name);
    let compilation = Compilation::new(project, main);
    let both = Both::of(project, &compilation);
    let mut swept = Swept::default();
    let mut wrong = compare(project, &both, before, &mut swept.needed);
    let said = compilation.diagnostics(project);
    let is_error = |d: &&Diagnostic| d.severity == DiagnosticSeverity::Error;
    let errors: Vec<&Diagnostic> = said.iter().filter(is_error).collect();
    let refusal = compilation.refusal();
    let good = match &refusal {
        // What is wrong with the clock is of the run, whose own error a host
        // lists.
        Some(e) => !errors.is_empty() || e.code == ErrorCode::BadSimSpecs,
        None => errors
            .iter()
            .filter(|d| !units::is_of_units(d.category()) && d.model == main)
            .all(|d| d.code() == ErrorCode::BadTable),
    };
    if !good {
        wrong.push(format!("refused for {refusal:?}, and told {errors:?}"));
    }
    swept.refused.insert(what, usize::from(refusal.is_some()));
    for w in wrong {
        swept.wrong.insert(w, vec![format!("{place}, {what}")]);
    }
    (both, swept)
}

/// Looks at projects as they are, and broken in each way in `places` places.
fn sweep(paths: &[String], places: u64) -> Swept {
    let of_one = |(nth, path): (usize, &String)| {
        let whole = open(path).filter(|p| !p.models.is_empty());
        let Some(whole) = whole else {
            return Swept::default();
        };
        let (_, as_it_is) = look(&whole, &Both::default(), "as it is", path);
        let whole = as_it_is_read(&whole);
        let (before, _) = look(&whole, &Both::default(), "as it is", path);
        let ways = BREAKS.len() as u64;
        let of_break = |k: u64| {
            let (way, place) = (k % ways, k / ways);
            // A way that is added to the end breaks no other in another place.
            let seed = nth as u64 * 31 + way + place * 1_000;
            let way = &BREAKS[way as usize];
            let project = broken(&whole, way, seed);
            let place = format!("{path}, place {place}");
            look(&project, &before, way.0, &place).1
        };
        let broken = (0..places * ways).into_par_iter().map(of_break);
        as_it_is.and(broken.reduce(Swept::default, Swept::and))
    };
    let swept = paths.par_iter().enumerate().map(of_one);
    let mut swept = swept.reduce(Swept::default, Swept::and);
    let rows: Vec<String> = std::mem::take(&mut swept.wrong)
        .iter()
        .map(|(w, of)| format!("{w}\n    in {} such as {}", of.len(), of[0]))
        .collect();
    assert!(
        rows.is_empty(),
        "{} differ:\n{}",
        rows.len(),
        rows.join("\n")
    );
    swept.refused.remove("as it is");
    swept
}

/// In how many places each model is broken in each way.
const PLACES: u64 = 3;

/// None of them, a module, arrays, an element in a subscript, one of a part of a
/// dimension, and a table.
const FEW: [&str; 6] = [
    "test/test-models/samples/teacup/teacup.xmile",
    "test/modules_hares_and_foxes/modules_hares_and_foxes.stmx",
    "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
    "test/test-models/tests/repeated_subscript/test_repeated_subscript.mdl",
    "test/test-models/tests/subrange_merge/test_subrange_merge.mdl",
    "test/lookup_minimal/lookup_minimal.xmile",
];

#[test]
fn a_broken_model_is_told_of_as_well_as_it_was() {
    let refused = sweep(&FEW.map(String::from), PLACES).refused;
    // Of an array with an element less, the rest runs.
    let runs = "an element is gone";
    assert!(
        refused.iter().all(|r| *r.1 > 0 || *r.0 == runs),
        "{refused:?}"
    );
}

#[test]
#[ignore = "every corpus model as it is and broken in each way, on both compilers; run under the gates profile"]
fn every_corpus_model_is_told_of_as_well_as_it_was() {
    // What is broken in a model goes by its place in the list, so the few by
    // themselves are broken in other places.
    let few = sweep(&FEW.map(String::from), PLACES);
    let Swept {
        refused, needed, ..
    } = sweep(&corpus(), PLACES).and(few);
    println!("{refused:?}");
    assert!(refused.values().all(|n| *n > 5), "{refused:?}");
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
