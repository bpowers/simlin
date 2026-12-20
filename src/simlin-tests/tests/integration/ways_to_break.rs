// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Ways to break a model, each as a person might: a name misspelt, an equation cut
//! short, a variable that is gone.

use simlin_base::canonicalize;
use simlin_base::datamodel::{self, Project};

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
