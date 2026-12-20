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

use crate::test_helpers::corpus;
use crate::two_engines::open;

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
/// to break in a project leaves it as it is. Add one at the end.
pub type Break = (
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

/// Changes one equation that says something.
fn one_text(
    project: &mut Project,
    pick: &mut dyn FnMut(usize) -> usize,
    change: impl FnOnce(&mut String, &mut dyn FnMut(usize) -> usize),
) {
    one_variable(project, pick, |all, at, pick| {
        let mut texts = texts(&mut all[at]);
        texts.retain(|t| !t.is_empty());
        if !texts.is_empty() {
            let at = pick(texts.len());
            change(texts[at], pick);
        }
    });
}

/// Where the words of an equation are, and whether each is in a subscript.
fn words(text: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let is_in_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut words = Vec::new();
    let (mut start, mut depth) = (0, 0);
    for part in text.split_inclusive(|c: char| !is_in_word(c)) {
        let word = part.trim_end_matches(|c: char| !is_in_word(c));
        if word.starts_with(char::is_alphabetic) {
            words.push((start..start + word.len(), depth > 0));
        }
        depth += i32::from(part.ends_with('[')) - i32::from(part.ends_with(']'));
        start += part.len();
    }
    words
}

/// Puts another word for one of the words of an equation: `instead` of it.
fn one_word(
    project: &mut Project,
    pick: &mut dyn FnMut(usize) -> usize,
    instead: impl FnOnce(&str) -> String,
) {
    one_text(project, pick, |text, pick| {
        let mut words = words(text);
        if !words.is_empty() {
            let word = words.swap_remove(pick(words.len())).0;
            text.replace_range(word.clone(), &instead(&text[word]));
        }
    });
}

/// A name as an equation can have any.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\n', "\\n"))
}

/// The names of a dimension's elements.
fn elements(d: &datamodel::Dimension) -> Vec<String> {
    match &d.elements {
        datamodel::DimensionElements::Named(names) => names.clone(),
        datamodel::DimensionElements::Indexed(_) => Vec::new(),
    }
}

/// One of the names of the project's elements, or of its variables.
fn one_name(p: &Project, pick: &mut dyn FnMut(usize) -> usize, of_elements: bool) -> String {
    let variables = |m: &datamodel::Model| -> Vec<String> {
        let names = m.variables.iter().map(|v| v.get_ident().to_string());
        names.collect()
    };
    let mut all: Vec<String> = if of_elements {
        p.dimensions.iter().flat_map(elements).collect()
    } else {
        p.models.iter().flat_map(variables).collect()
    };
    if all.is_empty() {
        return "nosuch".to_string();
    }
    quoted(&all.swap_remove(pick(all.len())))
}

fn set_equation(v: &mut datamodel::Variable, equation: datamodel::Equation) {
    match v {
        datamodel::Variable::Stock(s) => s.equation = equation,
        datamodel::Variable::Flow(f) => f.equation = equation,
        datamodel::Variable::Aux(a) => a.equation = equation,
        datamodel::Variable::Module(_) => {}
    }
}

fn cut_short(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    one_text(p, pick, |text, pick| {
        text.truncate(text.floor_char_boundary(pick(text.len())));
    });
}

fn misspelt(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    one_word(p, pick, |word| format!("{word}q"));
}

fn a_letter_less(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    one_text(p, pick, |text, pick| {
        text.remove(text.floor_char_boundary(pick(text.len())));
    });
}

fn an_elements_name(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    let name = one_name(p, pick, true);
    one_word(p, pick, |_| name);
}

fn anothers_name(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    let name = one_name(p, pick, false);
    one_word(p, pick, |_| name);
}

/// Puts an element of another dimension for one in a subscript, by itself or as a
/// part of what is worked out there.
fn another_dimensions_element(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    let dimensions = p.dimensions.clone();
    let has = |d: &datamodel::Dimension, name: &str| {
        let name = canonicalize(name);
        elements(d).iter().any(|e| canonicalize(e) == name)
    };
    // Few equations have any, so it is one of them all.
    let mut all = Vec::new();
    for (m, model) in p.models.iter().enumerate() {
        for (v, variable) in model.variables.iter().enumerate() {
            for (t, text) in texts(&mut variable.clone()).into_iter().enumerate() {
                let is_one = |name: &str| dimensions.iter().any(|d| has(d, name));
                let here = words(text)
                    .into_iter()
                    .filter(|(at, in_subscript)| *in_subscript && is_one(&text[at.clone()]))
                    .map(|(at, _)| (m, v, t, at));
                all.extend(here);
            }
        }
    }
    if all.is_empty() {
        return;
    }
    let (m, v, t, at) = all.swap_remove(pick(all.len()));
    let tail = ["", " + 1"][pick(2)];
    p.models[m].variables.rewrite(|all| {
        let text = texts(&mut all[v]).swap_remove(t);
        // The dimension there has the one that is right, so none of those that
        // have it may have the other.
        let right = &text[at.clone()];
        let with_right: Vec<_> = dimensions.iter().filter(|d| has(d, right)).collect();
        let mut others: Vec<String> = dimensions.iter().flat_map(elements).collect();
        others.retain(|e| !with_right.iter().any(|d| has(d, e)));
        if !others.is_empty() {
            let other = quoted(&others.swap_remove(pick(others.len())));
            text.replace_range(at.clone(), &format!("{other}{tail}"));
        }
    });
}

/// The dimension that the word at `at` is a subscript on, in the text of a
/// variable of `model`, if it is one of a variable whose name is a word.
fn subscripted<'a>(
    p: &'a Project,
    model: &datamodel::Model,
    text: &str,
    at: usize,
) -> Option<&'a datamodel::Dimension> {
    let (mut depth, mut nth) = (0, 0);
    let open = text[..at].char_indices().rev().find(|(_, c)| {
        depth += i32::from(*c == ']') - i32::from(*c == '[');
        nth += usize::from(*c == ',' && depth == 0);
        depth < 0
    });
    let before = text[..open?.0].trim_end();
    let name = &before[words(before).pop().filter(|w| w.0.end == before.len())?.0];
    let variable = model.get_variable(&canonicalize(name))?;
    let on = match variable.get_equation()? {
        datamodel::Equation::Scalar(_) => return None,
        datamodel::Equation::ApplyToAll(dims, _) => dims.get(nth)?,
        datamodel::Equation::Arrayed(dims, ..) => dims.get(nth)?,
    };
    p.dimensions
        .iter()
        .find(|d| canonicalize(&d.name) == canonicalize(on))
}

/// Works with the number of an element of a part of a dimension that has another
/// number on the whole.
fn an_element_of_two_numbers(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    let number = |d: &datamodel::Dimension, name: &str| {
        let name = canonicalize(name);
        elements(d).iter().position(|e| canonicalize(e) == name)
    };
    let has_two = |part: &datamodel::Dimension, name: &str| {
        p.dimensions.iter().any(|whole| {
            elements(whole).len() > elements(part).len()
                && elements(part).iter().all(|e| number(whole, e).is_some())
                && number(part, name).is_some_and(|n| number(whole, name) != Some(n))
        })
    };
    let mut all = Vec::new();
    for (m, model) in p.models.iter().enumerate() {
        for (v, variable) in model.variables.iter().enumerate() {
            for (t, text) in texts(&mut variable.clone()).into_iter().enumerate() {
                for (at, in_subscript) in words(text) {
                    let on = subscripted(p, model, text, at.start).filter(|_| in_subscript);
                    if on.is_some_and(|on| has_two(on, &text[at.clone()])) {
                        all.push((m, v, t, at.end));
                    }
                }
            }
        }
    }
    if !all.is_empty() {
        let (m, v, t, end) = all.swap_remove(pick(all.len()));
        p.models[m].variables.rewrite(|all| {
            texts(&mut all[v]).swap_remove(t).insert_str(end, " + 1");
        });
    }
}

fn swapped(p: &mut Project, pick: &mut dyn FnMut(usize) -> usize) {
    one_variable(p, pick, |all, at, pick| {
        let other = pick(all.len());
        let (one, two) = (all[at].get_equation(), all[other].get_equation());
        if let (Some(one), Some(two)) = (one.cloned(), two.cloned()) {
            set_equation(&mut all[at], two);
            set_equation(&mut all[other], one);
        }
    });
}

pub const BREAKS: &[Break] = &[
    ("a variable is gone", |p, pick| {
        one_variable(p, pick, |all, at, _| drop(all.remove(at)));
    }),
    ("two variables of one name", |p, pick| {
        one_variable(p, pick, |all, at, _| {
            let mut other = all[at].clone();
            // In a name `\n` is the end of a line, and `\N` is none.
            let name = other.get_ident().to_uppercase().replace("\\N", "\\n");
            other.set_ident(name);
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
            let name = format!(" + {}", quoted(all[at].get_ident()));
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
    ("a port of nothing", |p, _| {
        for model in &mut p.models {
            model.variables.rewrite(|all| {
                for v in all {
                    if let datamodel::Variable::Module(m) = v {
                        m.references.iter_mut().for_each(|r| r.dst += "zq");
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
    ("an equation cut short", cut_short),
    ("a name misspelt", misspelt),
    ("a letter less", a_letter_less),
    ("an element's name for another", an_elements_name),
    ("a variable's name for another", anothers_name),
    ("two equations swapped", swapped),
    ("one equation for a whole array", |p, pick| {
        one_variable(p, pick, |all, _, pick| {
            let is_array = |v: &&mut datamodel::Variable| {
                let equation = v.get_equation();
                !matches!(equation, None | Some(datamodel::Equation::Scalar(_)))
            };
            let mut arrays: Vec<_> = all.iter_mut().filter(is_array).collect();
            if !arrays.is_empty() {
                let v = arrays.swap_remove(pick(arrays.len()));
                let text = texts(v).first().map(|t| t.to_string());
                set_equation(v, datamodel::Equation::Scalar(text.unwrap_or_default()));
            }
        });
    }),
    ("no tables", |p, pick| {
        one_variable(p, pick, |all, _, _| {
            for v in all {
                match v {
                    datamodel::Variable::Aux(a) => a.gf = None,
                    datamodel::Variable::Flow(f) => f.gf = None,
                    datamodel::Variable::Stock(_) | datamodel::Variable::Module(_) => {}
                }
            }
        });
    }),
    // A place counts bytes from the start of the text.
    ("something wrong after what is not ASCII", |p, pick| {
        one_text(p, pick, |text, _| {
            *text = format!("{{\u{e9}\u{2192}\u{fc}}}\n {text} * nosuch");
        });
    }),
    ("a circle and a name of nothing", |p, pick| {
        one_variable(p, pick, |all, at, _| {
            let tail = format!(" + {} + nosuch", quoted(all[at].get_ident()));
            texts(&mut all[at])
                .into_iter()
                .for_each(|t| t.push_str(&tail));
        });
    }),
    ("four at once", |p, pick| {
        let some = [
            cut_short,
            misspelt,
            a_letter_less,
            an_elements_name,
            anothers_name,
            swapped,
        ];
        for _ in 0..4 {
            some[pick(some.len())](p, pick);
        }
    }),
    (
        "an element of another dimension",
        another_dimensions_element,
    ),
    ("an element of two numbers", an_element_of_two_numbers),
];

/// A project broken in one way. `seed` picks where, by a few numbers that differ
/// from one seed to the next and are the same every time.
pub fn broken(whole: &Project, (_, change): &Break, seed: u64) -> Project {
    let (mut project, mut state) = (whole.clone(), seed);
    change(&mut project, &mut |n| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) as usize % n
    });
    project
}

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
