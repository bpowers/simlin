// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the XMILE reader reads of a file, the writer writes back.

use simlin_base::datamodel::{Project, Variable};
use simlin_formats::{open_xmile, to_xmile};

use crate::corpus::{corpus, open};

fn reads_back(project: &Project) -> Project {
    let saved = to_xmile(project).expect("the project saves");
    open_xmile(&mut saved.as_bytes()).expect("the save opens")
}

/// `project` less what is read and not written: ISEE's AI information, which is
/// signed, and the engine cannot sign.
fn without_ai_information(mut project: Project) -> Project {
    project.ai_information = None;
    for model in &mut project.models {
        let has_state = |v: &Variable| v.get_ai_state().is_some();
        model.variables.edit_where(has_state, |v| match v {
            Variable::Stock(v) => v.ai_state = None,
            Variable::Flow(v) => v.ai_state = None,
            Variable::Aux(v) => v.ai_state = None,
            Variable::Module(v) => v.ai_state = None,
        });
    }
    project
}

/// A save into a file takes for unedited what the writer writes alike before and
/// after (`xmile::merge`), so what the reader read and the writer left out would
/// be an edit that is lost without a word.
#[test]
fn every_xmile_file_is_written_as_it_was_read() {
    let paths = corpus()
        .into_iter()
        .filter(|p| !p.to_lowercase().ends_with(".mdl"));
    let read = paths.filter_map(|path| Some((open(&path)?, path)));
    let mut count = 0;
    let mut changed = Vec::new();
    for (project, path) in read {
        let project = without_ai_information(project);
        count += 1;
        if reads_back(&project) != project {
            changed.push(path);
        }
    }
    assert!(count > 200, "only {count} files open");
    assert_eq!(changed, Vec::<String>::new());
}

/// No file of the corpus has these.
#[test]
fn a_models_own_settings_are_written() {
    let source = r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
        <sim_specs method="rk4" time_units="Months"><start>0</start><stop>10</stop><dt>1</dt></sim_specs>
        <model>
            <sim_specs><start>2</start><stop>5</stop><dt reciprocal="true">4</dt></sim_specs>
            <variables><aux name="a"><eqn>TIME</eqn></aux></variables>
        </model>
    </xmile>"#;
    let project = open_xmile(&mut source.as_bytes()).unwrap();
    assert_eq!(project.models[0].sim_specs.as_ref().unwrap().stop, 5.0);
    assert!(reads_back(&project) == project);
}
