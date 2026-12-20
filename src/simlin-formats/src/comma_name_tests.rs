// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! An element whose name has a comma in it, which a file has in quotes: a file with one
//! opens, runs, and is the same model when it is saved and opened again, as MDL, as
//! XMILE, as JSON and as it is stored.

use crate::mdl::{parse_mdl, project_to_mdl};
use simlin_base::datamodel::Project;
use simlin_engine::simulation::Simulation;
use simlin_engine::test_common::{collect_results, run_as_a_host_does};

const CONTROL: &str =
    "INITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = 1 ~~|\nSAVEPER = TIME STEP ~~|\n";
const DIMENSIONS: &str =
    "Board: \"Pine, short\", oak ~~|\nEdge: sawn, \"planed, twice\", \"a,b,c\" ~~|\n";

/// Each value of a run at its end, by name, the clock's aside.
fn values(project: &Project, what: &str) -> Vec<(String, f64)> {
    let run = run_as_a_host_does(project, "main").unwrap_or_else(|e| panic!("{what}: {e}"));
    let mut all: Vec<(String, f64)> = collect_results(&run)
        .into_iter()
        .filter(|(name, _)| name.contains('[') || ["one", "all"].contains(&&name[..]))
        .map(|(name, series)| (name, *series.last().expect("a value")))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// Holds a model to some of its values, and every save of it to all of them.
fn hold(source: &str, project: &Project, some: &[(&str, f64)]) {
    let own = values(project, source);
    for (name, value) in some {
        let got = own.iter().find(|v| v.0 == *name).map(|v| v.1);
        assert_eq!(got, Some(*value), "{source}: {name} in {own:?}");
    }

    let save = project_to_mdl(project).expect("it saves");
    let again = parse_mdl(&save).unwrap_or_else(|e| panic!("{save}: {e:?}"));
    assert_eq!(values(&again, &save), own, "{save}");

    let xmile = crate::to_xmile(project).expect("it saves as XMILE");
    let again = crate::open_xmile(&mut xmile.as_bytes()).unwrap_or_else(|e| panic!("{xmile}: {e}"));
    assert_eq!(values(&again, &xmile), own, "{xmile}");

    let stored = crate::serde::serialize(project).expect("it is stored");
    let again = crate::serde::deserialize(stored).expect("it is read");
    assert_eq!(values(&again, "stored"), own, "{source}");

    let json = serde_json::to_string(&crate::json::Project::from(project.clone())).unwrap();
    let again: crate::json::Project = serde_json::from_str(&json).expect("it is read");
    assert_eq!(values(&again.into(), &json), own, "{json}");
}

fn hold_mdl(equations: &str, some: &[(&str, f64)]) {
    let source = format!("{{UTF-8}}\n{DIMENSIONS}{equations}{CONTROL}");
    let project = parse_mdl(&source).unwrap_or_else(|e| panic!("{equations}: {e:?}"));
    hold(&source, &project, some);
}

/// The same names in a file of XMILE, each element's equation under the name in
/// quotes.
#[test]
fn in_xmile() {
    let of = |dims: &[&str], elements: &[(&str, f64)]| {
        let dims: String = dims
            .iter()
            .map(|d| format!("<dim name=\"{d}\"/>"))
            .collect();
        let elements: String = elements
            .iter()
            .map(|(name, value)| {
                let name = name.replace('"', "&quot;");
                format!("<element subscript=\"{name}\"><eqn>{value}</eqn></element>")
            })
            .collect();
        format!(
            "<?xml version=\"1.0\"?><xmile version=\"1.0\" \
             xmlns=\"http://docs.oasis-open.org/xmile/ns/XMILE/v1.0\">\
             <header><vendor>v</vendor><product version=\"1\">p</product></header>\
             <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs><dimensions>\
             <dim name=\"Board\"><elem name=\"Pine, short\"/><elem name=\"oak\"/></dim>\
             <dim name=\"Edge\"><elem name=\"sawn\"/><elem name=\"planed,twice\"/></dim>\
             </dimensions><model><variables>\
             <aux name=\"x\"><dimensions>{dims}</dimensions>{elements}</aux>\
             <aux name=\"all\"><eqn>SUM(x)</eqn></aux></variables></model></xmile>"
        )
    };
    for name in ["\"Pine, short\"", "\"pine,_SHORT\"", "pine,_short"] {
        let source = of(&["Board"], &[(name, 7.0), ("oak", 2.0)]);
        let project = crate::open_xmile(&mut source.as_bytes()).expect("it opens");
        hold(
            &source,
            &project,
            &[("x[pine,_short]", 7.0), ("x[oak]", 2.0), ("all", 9.0)],
        );
    }
    let source = of(
        &["Board", "Edge"],
        &[
            ("\"Pine, short\", sawn", 1.0),
            ("\"Pine, Short\",\"Planed,Twice\"", 2.0),
            ("oak, sawn", 3.0),
            ("Oak, \"planed,twice\"", 4.0),
        ],
    );
    let project = crate::open_xmile(&mut source.as_bytes()).expect("it opens");
    hold(
        &source,
        &project,
        &[
            ("x[pine,_short,sawn]", 1.0),
            ("x[pine,_short,planed,twice]", 2.0),
            ("x[oak,planed,twice]", 4.0),
            ("all", 10.0),
        ],
    );
}

#[test]
fn over_one_dimension() {
    hold_mdl(
        "x[\"Pine, short\"] = 7 ~~|\nx[oak] = 2 ~~|\n\
         one = x[\"pine, SHORT\"] * 10 ~~|\nall = SUM(x[Board!]) ~~|\n",
        &[
            ("x[pine,_short]", 7.0),
            ("x[oak]", 2.0),
            ("one", 70.0),
            ("all", 9.0),
        ],
    );
    hold_mdl(
        "x[Board] = 1 ~~|\ny[Board] = x[Board] * 3 ~~|\none = y[\"Pine, short\"] ~~|\n",
        &[("y[pine,_short]", 3.0), ("one", 3.0)],
    );
}

#[test]
fn over_two_dimensions() {
    hold_mdl(
        "x[\"Pine, short\", sawn] = 1 ~~|\nx[\"Pine, short\", \"planed, twice\"] = 2 ~~|\n\
         x[\"Pine, short\", \"a,b,c\"] = 3 ~~|\nx[oak, Edge] = 4, 5, 6 ~~|\n\
         one = x[\"Pine, short\", \"a,b,c\"] ~~|\nall = SUM(x[oak, Edge!]) ~~|\n",
        &[
            ("x[pine,_short,planed,_twice]", 2.0),
            ("x[pine,_short,a,b,c]", 3.0),
            ("x[oak,planed,_twice]", 5.0),
            ("one", 3.0),
            ("all", 15.0),
        ],
    );
}

/// The element that an equation is for is put into its text by its name.
#[test]
fn an_equation_for_all_others_and_a_stock() {
    hold_mdl(
        "w[Board] = 1 ~~|\nx[Board] :EXCEPT: [\"Pine, short\"] = w[Board] * 2 ~~|\n\
         x[\"Pine, short\"] = 9 ~~|\n",
        &[("x[pine,_short]", 9.0), ("x[oak]", 2.0)],
    );
    hold_mdl(
        "w[Board, Edge] = 1 ~~|\nx[Board, \"a,b,c\"] = INTEG(w[Board, \"a,b,c\"] * 2, 5) ~~|\n\
         x[Board, sawn] = INTEG(w[Board, sawn], 6) ~~|\n\
         x[Board, \"planed, twice\"] = INTEG(w[Board, \"planed, twice\"], 7) ~~|\n",
        &[
            ("x[pine,_short,a,b,c]", 7.0),
            ("x[oak,sawn]", 7.0),
            ("x[pine,_short,planed,_twice]", 8.0),
        ],
    );
}

/// The attribute "lists comma-separated indices in dimension order" (XMILE 1.0 section
/// 4.1), so a name with a comma in it is in quotes there for any tool that reads it, as
/// a name that is not plain "MUST be" (section 3.2.2.1), and no other name is.
#[test]
fn xmile_has_the_name_in_quotes() {
    let source = format!(
        "{{UTF-8}}\n{DIMENSIONS}one dim[\"Pine, short\"] = 7 ~~|\none dim[oak] = 2 ~~|\n\
         two[\"Pine, short\", \"a,b,c\"] = 1 ~~|\ntwo[\"Pine, short\", sawn] = 2 ~~|\n\
         two[\"Pine, short\", \"planed, twice\"] = 3 ~~|\ntwo[oak, \"a,b,c\"] = 4 ~~|\n\
         two[oak, sawn] = 5 ~~|\ntwo[oak, \"planed, twice\"] = 6 ~~|\n{CONTROL}"
    );
    let xmile = crate::to_xmile(&parse_mdl(&source).expect("it opens")).expect("it saves");
    let subscripts = xmile.split("<element subscript=\"").skip(1);
    let mut subscripts: Vec<String> = subscripts
        .map(|rest| rest.split('"').next().unwrap().replace("&quot;", "\""))
        .collect();
    subscripts.sort();
    assert_eq!(
        subscripts,
        [
            "\"pine,_short\"",
            "\"pine,_short\",\"a,b,c\"",
            "\"pine,_short\",\"planed,_twice\"",
            "\"pine,_short\",sawn",
            "oak",
            "oak,\"a,b,c\"",
            "oak,\"planed,_twice\"",
            "oak,sawn",
        ],
        "{xmile}"
    );
}

/// Two elements that are stored under one key: nobody can say which an equation is
/// for, so the model does not run and is not saved.
#[test]
fn what_can_be_two_elements_is_refused() {
    let source = format!(
        "{{UTF-8}}\nWood: \"a,b\", a ~~|\nCut: c, \"b,c\" ~~|\n\
         x[\"a,b\", c] = 1 ~~|\nx[a, c] = 2 ~~|\n{CONTROL}"
    );
    let project = parse_mdl(&source).expect("it opens");
    let why = Simulation::compile(&project, "main")
        .unwrap_err()
        .to_string();
    assert!(why.contains("'a' and 'b,c', or 'a,b' and 'c'"), "{why}");
    let why = project_to_mdl(&project).unwrap_err().to_string();
    assert!(why.contains("'x' has an equation for 'a,b,c'"), "{why}");
}
