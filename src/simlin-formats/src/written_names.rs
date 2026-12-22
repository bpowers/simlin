// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The names a file declares its variables by, and those of the elements that its
//! equations are for.

use std::collections::HashMap;

use simlin_base::ast::has_plain_letters;
use simlin_base::common::{CanonicalElementName, canonicalize, replace_whitespace_with_underscore};
use simlin_base::datamodel::{Dimension, DimensionElements, Equation, NameRole, Project, Variable};
use simlin_base::parse::{AsWritten, Token, Tokens};
use simlin_base::results::{Specs, written};

/// How the engine marks a period that is part of a name rather than between a
/// module and its variable (`simlin_base::common`'s `LITERAL_PERIOD_SENTINEL`).
/// A stored project's names can hold it (`serde::migrate_stored_ident`).
const PERIOD_IN_A_NAME: char = '\u{2024}';

/// `project` with its variables named as its equations name them. An equation
/// is kept as it was written, `"Target 1.5" * 2`, so a file that declared the
/// variable with the engine's mark in its name would hold an equation that,
/// to any other tool, reads a variable the file does not have.
pub(crate) fn named_as_in_equations(project: &Project) -> Project {
    let mut project = project.clone();
    for model in &mut project.models {
        model.map_variable_names(|role, name| match role {
            // Each names a variable through its module, and is spelled where
            // it is written (`path_in_a_file`).
            NameRole::ModuleSource | NameRole::ModuleDestination => None,
            _ => with_its_periods(name),
        });
    }
    project
}

/// `name` with each mark a period again, in the quotes a name with a period
/// needs; None for a name that holds none.
fn with_its_periods(name: &str) -> Option<String> {
    if !name.contains(PERIOD_IN_A_NAME) {
        return None;
    }
    let name = name.replace(PERIOD_IN_A_NAME, ".");
    Some(if name.starts_with('"') {
        name
    } else {
        format!("\"{name}\"")
    })
}

/// The variable an end of a module's connection names, `path`, as a file
/// writes it: `module.input`, a name that has a period of its own in quotes, as
/// the equations write it (`"rate_1.5"`, `module."input_1.5"`).
pub(crate) fn path_in_a_file(path: &str) -> String {
    let canonical = simlin_base::common::canonicalize(path);
    let names = canonical.split('\u{b7}');
    let written: Vec<String> = names
        .map(|name| with_its_periods(name).unwrap_or_else(|| name.to_string()))
        .collect();
    written.join(".")
}

/// A variable's name where an XMILE file refers to it (a stock's flow, an
/// arrow's end), which is as an equation spells it and in the letters it is
/// displayed in: "Any identifier MAY be enclosed in quotation marks", and one
/// that is not plain must be (XMILE 1.0 section 3.2.2.1). Stella writes them so,
/// `<from>becoming_contagious</from>` for a flow it displays on two lines.
pub(crate) fn reference(name: &str) -> String {
    let canonical = canonicalize(name);
    let name = replace_whitespace_with_underscore(name.trim());
    if name.is_empty() || name.contains('"') || has_plain_letters(&canonical) {
        name
    } else {
        format!("\"{name}\"")
    }
}

/// Writes what the save step is where an equation reads it as `SAVEPER`, which is Vensim's
/// name for it and the engine's: XMILE has none, and another tool would find no such
/// variable. One that is the time step is `DT`, as it is where a Vensim file says so. What
/// is lost is that it follows the project's save step.
pub(crate) fn write_out_save_step(project: &mut Project) {
    let is_it = |name: &str| canonicalize(name) == "saveper";
    // Then what an equation writes may be the dimension or its element.
    let is_a_dimensions = |d: &Dimension| match &d.elements {
        DimensionElements::Named(elements) => is_it(&d.name) || elements.iter().any(|e| is_it(e)),
        DimensionElements::Indexed(_) => is_it(&d.name),
    };
    if project.dimensions.iter().any(is_a_dimensions) {
        return;
    }
    let of_project = &project.sim_specs;
    for model in &mut project.models {
        if model.get_variable("saveper").is_some() {
            continue;
        }
        let specs = Specs::from(model.sim_specs.as_ref().unwrap_or(of_project));
        let step = if specs.save_step == specs.dt {
            "DT".to_string()
        } else {
            written(specs.save_step)
        };
        let written_out = |text: &str| {
            let mut names = AsWritten;
            let tokens = Tokens::new(text, &mut names);
            let tokens = tokens.collect::<Result<Vec<_>, _>>().ok()?;
            let mut out = text.to_string();
            for (token, at) in tokens.iter().rev() {
                if matches!(token, Token::Name { name, .. } if is_it(name)) {
                    out.replace_range(at.start as usize..at.end as usize, &step);
                }
            }
            (out != text).then_some(out)
        };
        let with = |v: &Variable| v.map_expression_texts(|_, text| written_out(text));
        for at in 0..model.variables.len() {
            if let Some(variable) = with(&model.variables[at]) {
                model.variables.replace(at, variable);
            }
        }
    }
}

/// Puts each element's name that has a comma in it in quotes, in the keys of the
/// arrays' equations.
///
/// A file of XMILE has such a key as an `<element>`'s `subscript`, which "lists
/// comma-separated indices in dimension order" (XMILE 1.0 section 4.1), and a name that
/// is not plain "MUST be enclosed within quotation marks" (section 3.2.2.1). A project
/// stores the key without them, which this reader tells apart by the dimensions
/// ([`CanonicalElementName::readings`]) and another tool would take for more indices.
/// A key that can be two elements is left as it is.
pub(crate) fn quote_elements_with_commas(project: &mut Project) {
    let canonical = |dimension: &Dimension| {
        let mut dimension = dimension.clone();
        if let DimensionElements::Named(elements) = &mut dimension.elements {
            let names = elements.iter_mut();
            names.for_each(|name| *name = canonicalize(name).into_owned());
        }
        (canonicalize(&dimension.name).into_owned(), dimension)
    };
    let dimensions: HashMap<String, Dimension> = project.dimensions.iter().map(canonical).collect();
    let has_more = |key: &str, dims: &[String]| key.split(',').count() > dims.len();
    for model in &mut project.models {
        let needs = |variable: &Variable| match variable.get_equation() {
            Some(Equation::Arrayed(dims, elements, _, _)) => {
                elements.iter().any(|(key, ..)| has_more(key, dims))
            }
            _ => false,
        };
        model.variables.edit_where(needs, |variable| {
            let equation = match variable {
                Variable::Stock(stock) => &mut stock.equation,
                Variable::Flow(flow) => &mut flow.equation,
                Variable::Aux(aux) => &mut aux.equation,
                Variable::Module(_) => return,
            };
            let Equation::Arrayed(dims, elements, _, _) = equation else {
                return;
            };
            let own = dims
                .iter()
                .map(|d| dimensions.get(canonicalize(d).as_ref()));
            let own: Vec<Option<&Dimension>> = own.collect();
            let is_element = |at: usize, name: &str| {
                own[at].is_some_and(|dimension| dimension.get_offset(name).is_some())
            };
            for (key, ..) in elements.iter_mut().filter(|(key, ..)| has_more(key, dims)) {
                let key_of = CanonicalElementName::from_subscript(key);
                if let [names] = &key_of.readings(dims.len(), is_element)[..] {
                    *key = names
                        .iter()
                        .map(in_quotes_with_a_comma)
                        .collect::<Vec<_>>()
                        .join(",");
                }
            }
        });
    }
}

fn in_quotes_with_a_comma(name: &String) -> String {
    if name.contains(',') {
        format!("\"{name}\"")
    } else {
        name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serde::{deserialize, serialize};
    use crate::{open_vensim, open_xmile, to_mdl, to_xmile};
    use buffa::Message;
    use simlin_base::canonicalize;
    use simlin_base::datamodel::Variable;
    use simlin_engine::test_common::{collect_results, simulate};

    #[test]
    fn a_reference_is_spelled_as_an_equation_spells_it() {
        for (name, spelled) in [
            ("becoming\\ncontagious", "becoming_contagious"),
            ("Birth  Rate", "Birth_Rate"),
            ("ghost of module/output", "\"ghost_of_module/output\""),
            ("\"Rate 1.5\"", "\"Rate_1.5\""),
            // A word an equation reads otherwise is no less a name here.
            ("TIME", "TIME"),
            ("", ""),
        ] {
            assert_eq!(reference(name), spelled);
            assert_eq!(canonicalize(spelled), canonicalize(name));
        }
    }

    /// A model whose stock, its flow and what sets the flow have a period in
    /// their names, spelled by `spell` where a project holds a name and as
    /// typed in the equations.
    fn project(spell: fn(&str) -> String) -> Project {
        let source = "\"Level 0.5\" = INTEG(\"Rate 1.5\", 1) ~~|\n\"Rate 1.5\" = \"Target 1.5\" * 2 ~~|\n\
                      \"Target 1.5\" = 3 ~~|\nINITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\n\
                      TIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n";
        let mut project = open_vensim(source).expect("the source reads");
        project.models[0].map_variable_names(|_, name| Some(spell(name)));
        project
    }

    /// Every spelling a stored project can hold: a name in quotes, as every
    /// reader writes one now; the canonical name of 2022, whose period was a
    /// period; and either after it was rewritten when a project was read.
    const SPELLINGS: [fn(&str) -> String; 4] = [
        |name| name.to_string(),
        |name| name.replace('"', ""),
        |name| name.replace('.', "\u{2024}"),
        |name| name.replace('"', "").replace('.', "\u{2024}"),
    ];

    fn bytes(project: &Project) -> Vec<u8> {
        serialize(project).expect("it stores").encode_to_vec()
    }

    fn stored_and_read(project: &Project) -> Project {
        deserialize(serialize(project).expect("it stores")).expect("it reads")
    }

    /// Each variable's last value, by canonical name.
    fn run(project: &Project) -> Vec<(String, f64)> {
        let run = simulate(project, "main")
            .unwrap_or_else(|err| panic!("does not run: {err}\n{project:#?}"));
        let series = collect_results(&run);
        let mut ends: Vec<(String, f64)> = project.models[0]
            .variables
            .iter()
            .map(|var| canonicalize(var.get_ident()).into_owned())
            // A module has no series of its own.
            .filter_map(|ident| Some((ident.clone(), *series.get(&ident)?.last()?)))
            .collect();
        ends.sort_by(|a, b| a.0.cmp(&b.0));
        ends
    }

    fn expected() -> Vec<(String, f64)> {
        [
            ("level_0\u{2024}5", 7.0),
            ("rate_1\u{2024}5", 6.0),
            ("target_1\u{2024}5", 3.0),
        ]
        .map(|(name, end)| (name.to_string(), end))
        .to_vec()
    }

    #[test]
    fn a_stored_name_with_a_period_names_its_variable_however_it_was_stored() {
        for spell in SPELLINGS {
            let read = stored_and_read(&project(spell));
            assert_eq!(run(&read), expected());
            // What was read is stored as it is, however often.
            assert!(bytes(&stored_and_read(&read)) == bytes(&read));
        }
    }

    #[test]
    fn a_name_in_quotes_is_stored_and_read_as_it_is() {
        let project = project(SPELLINGS[0]);
        let read = stored_and_read(&project);
        assert!(bytes(&read) == bytes(&project));
        let names: Vec<&str> = read.models[0]
            .variables
            .iter()
            .map(Variable::get_ident)
            .collect();
        assert_eq!(names, ["\"level_0.5\"", "\"rate_1.5\"", "\"target_1.5\""]);
    }

    #[test]
    fn an_export_declares_a_variable_by_the_name_its_equations_use() {
        for spell in SPELLINGS {
            let read = stored_and_read(&project(spell));

            let xmile = to_xmile(&read).expect("it exports");
            assert!(!xmile.contains(PERIOD_IN_A_NAME), "{xmile}");
            for written in [
                "<stock name=\"&quot;level_0.5&quot;\">",
                "<inflow>&quot;rate_1.5&quot;</inflow>",
                "<flow name=\"&quot;rate_1.5&quot;\">",
                "<eqn>&quot;Target_1.5&quot; * 2</eqn>",
                "<aux name=\"&quot;target_1.5&quot;\">",
            ] {
                assert!(xmile.contains(written), "no {written} in\n{xmile}");
            }
            assert_eq!(run(&open_xmile(&mut xmile.as_bytes()).unwrap()), expected());

            let mdl = to_mdl(&read).expect("it saves");
            assert!(!mdl.contains(PERIOD_IN_A_NAME), "{mdl}");
            assert!(mdl.contains("\"target_1.5\" = 3"), "{mdl}");
            assert!(mdl.contains("\"rate_1.5\" = \"target_1.5\" * 2"), "{mdl}");
            assert_eq!(run(&open_vensim(&mdl).unwrap()), expected());
        }
    }

    /// A module set by a variable with a period in its name, through a plain
    /// input and one with a period: each end of the connection reads back as the
    /// name it is, and the model computes what it did. (No equation can read a
    /// module whose own name has a period.)
    #[test]
    fn a_connection_names_its_ends_as_the_equations_do() {
        let project = |input: &str| -> Project {
            let project: crate::json::Project = serde_json::from_value(serde_json::json!({
                "name": "m",
                "simSpecs": { "startTime": 0, "endTime": 1, "dt": "1" },
                "models": [
                    {
                        "name": "main",
                        "auxiliaries": [
                            { "name": "\"Rate 1.5\"", "equation": "7" },
                            { "name": "out", "equation": "sub.result * 2" }
                        ],
                        "modules": [{
                            "name": "sub",
                            "modelName": "child",
                            "references": [{
                                "src": "\"Rate 1.5\"",
                                "dst": format!("sub.{input}")
                            }]
                        }]
                    },
                    {
                        "name": "child",
                        "auxiliaries": [
                            {
                                "name": input,
                                "equation": "1",
                                "compat": { "canBeModuleInput": true }
                            },
                            { "name": "result", "equation": format!("{input} * 3") }
                        ]
                    }
                ]
            }))
            .expect("the project reads");
            project.into()
        };
        for (input, to) in [
            ("target", "sub.target"),
            ("\"Target 0.5\"", "sub.&quot;target_0.5&quot;"),
        ] {
            let project = project(input);
            let ends = |project: &Project| -> Vec<(String, f64)> {
                let mut ends = run(project);
                ends.retain(|(name, _)| name == "out");
                ends
            };
            assert_eq!(ends(&project), [("out".to_string(), 42.0)], "{input}");

            let xmile = to_xmile(&project).expect("it exports");
            let written = format!("<connect to=\"{to}\" from=\"&quot;rate_1.5&quot;\">");
            assert!(xmile.contains(&written), "no {written} in\n{xmile}");
            let back = open_xmile(&mut xmile.as_bytes()).expect("it opens");
            assert_eq!(ends(&back), ends(&project), "{xmile}");
        }
    }
}
