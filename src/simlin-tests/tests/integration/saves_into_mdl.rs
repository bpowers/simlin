// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project saved into the Vensim file it was opened from: the file changes
//! where the project was edited, and nowhere else.
//!
//! Every edit is a patch, as a host lands one, over every Vensim file under
//! `test/`: the whole of it as a gate, and a few files in the default suite.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use rayon::prelude::*;
use simlin_base::canonicalize;
use simlin_base::datamodel::view_element::{Link, LinkShape};
use simlin_base::datamodel::{
    Aux, Compat, DimensionElements, Equation, Flow, GraphicalFunction, GraphicalFunctionKind,
    GraphicalFunctionScale, Project, SimMethod, Stock, StockFlow, Variable, View, ViewElement,
};
use simlin_base::{ModelOperation, ProjectOperation};
use simlin_formats::mdl::save_compare::{first_difference, normalized};
use simlin_formats::{
    FilesystemDataProvider, Saved, open_vensim, open_vensim_with_data, save_into_mdl, to_mdl,
};

use crate::corpus::corpus;
use crate::saves_into_xmile::{KINDS, edit_view, edited, landed, lines_beyond, place, rename};
use crate::test_helpers::{series_that_differ, try_simulated};

struct File {
    path: String,
    text: String,
    data: FilesystemDataProvider,
}

impl File {
    fn open(&self, text: &str) -> Project {
        let project = open_vensim_with_data(text, Some(&self.data));
        project.unwrap_or_else(|err| panic!("{}: {err}", self.path))
    }

    fn save(&self, text: &str, project: &Project) -> Saved {
        save_into_mdl(text, project, Some(&self.data)).expect("the project saves")
    }
}

/// Every Vensim file under `test/` that opens.
fn files() -> Vec<File> {
    let read = |path: String| {
        if !path.to_lowercase().ends_with(".mdl") {
            return None;
        }
        let at = Path::new("../..").join(&path);
        let file = File {
            text: std::fs::read_to_string(&at).ok()?,
            data: FilesystemDataProvider::new(at.parent()?),
            path,
        };
        open_vensim_with_data(&file.text, Some(&file.data)).ok()?;
        Some(file)
    };
    let files: Vec<File> = corpus().into_iter().filter_map(read).collect();
    assert!(files.len() > 240, "only {} files open", files.len());
    files
}

fn view_of(project: &Project) -> StockFlow {
    let View::StockFlow(view) = &project.models[0].views[0];
    view.clone()
}

/// What a project draws, by the reader's own account: each variable and its ghosts, each
/// pipe and each arrow, and where on its view it is, an arrow by the middle of its arc.
fn drawn(project: &Project) -> BTreeMap<String, Vec<(i64, i64)>> {
    let mut drawn: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    let Some(View::StockFlow(view)) = project.default_model().and_then(|m| m.views.first()) else {
        return drawn;
    };
    let views = view
        .sketch_compat
        .iter()
        .flat_map(|compat| &compat.segments);
    let views: Vec<(f64, f64)> = views.map(|view| (view.x_offset, view.y_offset)).collect();
    let name = |uid: i32| {
        let element = view.elements.iter().find(|e| e.get_uid() == uid);
        match element {
            Some(ViewElement::Cloud(_)) => "a cloud".to_string(),
            element => element
                .and_then(|e| e.get_name())
                .map_or(String::new(), |name| canonicalize(name).into_owned()),
        }
    };
    let of_ghost = |ghost: i32| {
        let of = view.elements.iter().find(|e| e.get_uid() == ghost);
        match of {
            Some(ViewElement::Alias(ghost)) => name(ghost.alias_of_uid),
            _ => name(ghost),
        }
    };
    for (elements, (dx, dy)) in simlin_formats::mdl::sketch_segments(view).iter().zip(views) {
        for e in &elements.1 {
            let (key, x, y) = match e {
                ViewElement::Aux(e) => (name(e.uid), e.x, e.y),
                ViewElement::Stock(e) => (name(e.uid), e.x, e.y),
                ViewElement::Flow(flow) => {
                    let ends = [flow.points.first(), flow.points.last()].map(|end| {
                        let end = end.and_then(|end| end.attached_to_uid);
                        end.map_or(String::new(), of_ghost)
                    });
                    let key = format!("{} from {} to {}", name(flow.uid), ends[0], ends[1]);
                    (key, flow.x, flow.y)
                }
                ViewElement::Alias(ghost) => (of_ghost(ghost.uid), ghost.x, ghost.y),
                ViewElement::Link(link) => {
                    let polarity = link.polarity;
                    let ends = [link.from_uid, link.to_uid].map(of_ghost);
                    let key = format!("arrow from {} to {} {polarity:?}", ends[0], ends[1]);
                    let ends = [link.from_uid, link.to_uid].map(|end| place(view, end).unwrap());
                    let (x, y) = middle(ends, &link.shape);
                    (key, x, y)
                }
                _ => continue,
            };
            let at = ((x - dx).round() as i64, (y - dy).round() as i64);
            drawn.entry(key).or_default().push(at);
        }
    }
    drawn.values_mut().for_each(|all| all.sort_unstable());
    drawn
}

/// The middle of the arc that an arrow is, which leaves the first of its ends at an angle.
fn middle([(ax, ay), (bx, by)]: [(f64, f64); 2], shape: &LinkShape) -> (f64, f64) {
    let (dx, dy) = (bx - ax, by - ay);
    let bend = match shape {
        LinkShape::Arc(angle) => (angle.to_radians() - dy.atan2(dx)) / 2.0,
        _ => 0.0,
    };
    let (x, y) = ((ax + bx) / 2.0, (ay + by) / 2.0);
    (x - dy / 2.0 * bend.tan(), y + dx / 2.0 * bend.tan())
}

/// What two texts say otherwise: the names of the entries that are in one alone, and the
/// lines after the equations that are.
fn changed(a: &str, b: &str) -> (BTreeSet<String>, Vec<String>) {
    let parts = |text: &'_ str| -> (Vec<String>, Vec<String>) {
        let text = ["\r", "{UTF-8}", "\\\n"]
            .iter()
            .fold(text.to_string(), |text, no| text.replace(no, ""));
        let (entries, rest) = text.split_at(text.find("\\\\\\---///").unwrap_or(text.len()));
        // A macro's head and its end are lines before an entry.
        let is_of_entry = |line: &&str| !line.starts_with(':') && !line.trim().is_empty();
        let entries = entries.split('|').map(|entry| {
            let lines: Vec<&str> = entry.lines().filter(is_of_entry).collect();
            lines.join("\n").trim().to_string()
        });
        (
            entries.collect(),
            rest.lines().map(str::to_string).collect(),
        )
    };
    let name = |entry: &str| {
        let quoted = entry.strip_prefix('"').map(|entry| {
            let end = entry.replace("\\\"", "__").find('"');
            entry[..end.unwrap_or(entry.len())].trim()
        });
        let end = entry.find(['=', '[', '(', ':', '~', '<']);
        let bare = entry[..end.unwrap_or(entry.len())].trim();
        match quoted {
            Some(name) => canonicalize(&format!("\"{name}\"")).into_owned(),
            None if entry.starts_with('*') => "a group".to_string(),
            None => canonicalize(bare).into_owned(),
        }
    };
    let ((a, a_rest), (b, b_rest)) = (parts(a), parts(b));
    let entries = beyond(&a, &b).into_iter().chain(beyond(&b, &a));
    let rest = beyond(&a_rest, &b_rest)
        .into_iter()
        .chain(beyond(&b_rest, &a_rest));
    (entries.map(|entry| name(&entry)).collect(), rest.collect())
}

/// A project as its equations have it: without the order of its dimensions, and without
/// where the numbers in it were read from, which a file alone can keep.
fn of_equations(project: &Project) -> Project {
    let mut project = normalized(project);
    project.dimensions.sort_by(|a, b| a.name.cmp(&b.name));
    for model in &mut project.models {
        model.variables.rewrite(|variables| {
            for v in variables {
                match v {
                    Variable::Aux(v) => v.compat.data_source = None,
                    Variable::Flow(v) => v.compat.data_source = None,
                    Variable::Stock(v) => v.compat.data_source = None,
                    Variable::Module(_) => {}
                }
            }
        });
    }
    project
}

/// Those of `a` that `b` has not.
fn beyond(a: &[String], b: &[String]) -> Vec<String> {
    let mut left: HashMap<&str, usize> = HashMap::new();
    b.iter()
        .for_each(|part| *left.entry(part.as_str()).or_default() += 1);
    let mut beyond = Vec::new();
    for part in a {
        match left.get_mut(part.as_str()) {
            Some(n) if *n > 0 => *n -= 1,
            _ => beyond.push(part.clone()),
        }
    }
    beyond
}

fn check_saved(
    file: &File,
    project: &Project,
    edited: &Project,
    saved: &Saved,
    kind: &str,
) -> Result<(), String> {
    if let Some(why) = &saved.written_anew {
        return Err(why.clone());
    }
    let reopened = file.open(&saved.text);
    let alone = to_mdl(edited).expect("the project saves");
    let of_alone = file.open(&alone);
    let differs = first_difference(&of_equations(&reopened), &of_equations(&of_alone));
    // Of two dimensions with the same elements the reader takes the first in the file for
    // that of a variable, and the file has its own order.
    if let Some(how) = differs {
        let run = |project: &Project| try_simulated(project).map_err(|err| err.to_string());
        let is_same = match (run(&reopened), run(&of_alone)) {
            (Ok(a), Ok(b)) => series_that_differ(&a, &b, &[]).is_empty(),
            (a, b) => a.err() == b.err(),
        };
        if !is_same {
            return Err(format!("it opens as another model: {how}"));
        }
    }
    // It changes no more than the edit does in what is written of the model.
    let written = |project: &Project| to_mdl(project).expect("the project saves");
    let (was, is) = (written(project), written(&of_alone));
    let ((names, lines), (of_model, _)) = (changed(&file.text, &saved.text), changed(&was, &is));
    // The rate of a stock that is no sum of flows is an entry of its own there, and here
    // when it or another that has the same flows is another.
    let is_of_model = |name: &&String| {
        let stock = name.strip_suffix("_net_flow").unwrap_or(name);
        let rate = format!("{stock}_net_flow");
        // The time a run ends at can be another variable's in the file, by name.
        let is_time = *name == "final_time" && kind == "a variable renamed";
        of_model.contains(*name)
            || is_time
            || project
                .default_model()
                .unwrap()
                .get_variable(&rate)
                .is_some()
    };
    let more: Vec<_> = names.iter().filter(|name| !is_of_model(name)).collect();
    // A list in the file goes by the order of a dimension's elements.
    let of_dimension = ["element", "a dimension", "all"];
    if !more.is_empty() && !of_dimension.iter().any(|word| kind.contains(word)) {
        return Err(format!("BEYOND it changes {more:?} beside {of_model:?}"));
    }
    let draws = [
        "variable", "box", "arrow", "drawing", "times", "all", "element", "flows", "renamed",
    ];
    let is_drawn = draws.iter().any(|word| kind.contains(word));
    if !is_drawn && names.is_subset(&of_model) && !lines.is_empty() {
        return Err(format!("DRAWN it changes {lines:?}"));
    }
    // An arrow is as the file written alone has it, or as the edited project does. It has a
    // whole point, by where the name of a flow is, which the writer puts elsewhere: where that
    // is close to its other end, half a point is some more in its middle.
    let (are, should) = (drawn(&reopened), drawn(&file.open(&alone)));
    let asked = drawn(edited);
    let near = |a: &[(i64, i64)], b: &[(i64, i64)], most: i64| {
        let near = |(a, b): (&(i64, i64), &(i64, i64))| {
            (a.0 - b.0).abs() <= most && (a.1 - b.1).abs() <= most
        };
        a.len() == b.len() && a.iter().zip(b).all(near)
    };
    for key in are.keys().chain(should.keys()) {
        let none = Vec::new();
        let [are, should, asked] = [&are, &should, &asked].map(|of| of.get(key).unwrap_or(&none));
        let is_arrow = key.starts_with("arrow");
        if !near(are, should, 2) && !(is_arrow && near(are, asked, 6)) {
            return Err(format!("'{key}' is drawn at {are:?}, not at {should:?}"));
        }
    }

    // Saved again, by the host that made the edit or by one that opens it now, it
    // stays as it is, so a file edited all day does not drift.
    for (host, project) in [("made", edited), ("opens", &reopened)] {
        let again = file.save(&saved.text, project);
        if again.text != saved.text {
            let gains = lines_beyond(&again.text, &saved.text);
            return Err(format!("saved again by what {host} it, it gains {gains:?}"));
        }
    }

    // Taken back, an edit leaves no more than what the writer has other words for, such
    // as `m/(s*s)` for `m/s/s`, in the equation that was edited. A flow that the reader
    // made up of a stock's rate has an entry of its own once more is said of it.
    let was = project.default_model().unwrap();
    let is_edited = |v: &&Variable| was.get_variable(v.get_ident()) != Some(v);
    let names_made_up = |v: &Variable| {
        let texts = v.expression_texts().into_iter().map(|(_, text)| text);
        let mut names = texts.chain([v.get_ident()]);
        names.any(|name| name.contains("net_flow")) && !file.text.contains("net flow")
    };
    let mut others = edited
        .default_model()
        .unwrap()
        .variables
        .iter()
        .filter(is_edited);
    let is_of_file = !others.any(names_made_up);
    if ["an equation", "units", "notes", "a new variable"].contains(&kind) && is_of_file {
        let back = file.save(&saved.text, project).text;
        let (gains, loses) = (
            lines_beyond(&back, &file.text),
            lines_beyond(&file.text, &back),
        );
        let most = match kind {
            "an equation" if file.text.contains("GET DIRECT") => 6,
            "an equation" => 3,
            "units" => 1,
            _ => 0,
        };
        if gains.len() > most || loses.len() > most {
            return Err(format!(
                "with the edit taken back it has {gains:?} for {loses:?}"
            ));
        }
    }
    Ok(())
}

/// Every file that opens, saved without an edit, is the same bytes.
#[test]
fn a_file_that_was_not_edited_is_the_same_bytes() {
    let check = |file: &File| {
        let saved = file.save(&file.text, &file.open(&file.text));
        assert!(saved.text == file.text, "{}", file.path);
        let said = (saved.warnings, saved.written_anew);
        assert_eq!(said, (vec![], None), "{}", file.path);
    };
    files().par_iter().for_each(check);
}

/// How often each kind of edit is made, to no more than `most` things of a file,
/// and where the save is not as it should be.
fn sweep(files: &[File], most: usize) -> Vec<(&'static str, usize, Vec<String>)> {
    let of_file = |kind: &str, file: &File| {
        let project = file.open(&file.text);
        // One of a large file takes seconds.
        let most = if file.text.len() > 100_000 {
            most.min(3)
        } else {
            most
        };
        let of_nth = |nth| {
            let edited = edited(&project, kind, nth)?;
            // What Vensim has no words for is refused, into a file or not.
            if to_mdl(&edited).is_err() {
                assert!(save_into_mdl(&file.text, &edited, Some(&file.data)).is_err());
                return Some(Ok(()));
            }
            let saved = file.save(&file.text, &edited);
            let checked = check_saved(file, &project, &edited, &saved, kind);
            Some(checked.map_err(|why| format!("{}, {nth}: {why}", file.path)))
        };
        (0..most).map_while(of_nth).collect::<Vec<_>>()
    };
    let of_kind = |kind: &&'static str| {
        let results = files.par_iter().flat_map(|file| of_file(kind, file));
        let results: Vec<Result<(), String>> = results.collect();
        let made = results.len();
        let wrong = results.into_iter().filter_map(Result::err).collect();
        (*kind, made, wrong)
    };
    KINDS.iter().map(of_kind).collect()
}

/// Where the project is written anew: a dimension that is another name for one whose
/// elements are in another order now, where which of the two is first in the file says how
/// their elements are numbered.
const ANEW: &[(&str, &str)] = &[
    (
        "elements in another order",
        "test/sdeverywhere/models/directdata/directdata.mdl",
    ),
    (
        "elements in another order",
        "test/sdeverywhere/models/subalias/subalias.mdl",
    ),
    (
        "elements in another order",
        "test/test-models/tests/subscript_copy/test_subscript_copy2.mdl",
    ),
];

#[test]
#[ignore = "edits and saves every Vensim file of the corpus in every way; run under the gates profile"]
fn any_edit_of_any_file_changes_what_it_edits_and_nothing_else() {
    let mut wrong = Vec::new();
    for (kind, made, of_kind) in sweep(&files(), 12) {
        println!("{kind}: made {made} times, {} not right", of_kind.len());
        assert!(made > 10, "{kind}: made {made} times");
        let is_of = |path: &str, why: &String| {
            why.starts_with(path) && why.contains("the file was written anew")
        };
        let anew = || ANEW.iter().filter(|(of, _)| *of == kind);
        for (_, path) in anew() {
            assert!(of_kind.iter().any(|why| is_of(path, why)), "{kind}: {path}");
        }
        let is_known = |why: &String| anew().any(|(_, path)| is_of(path, why));
        let unknown = of_kind.into_iter().filter(|why| !is_known(why));
        wrong.extend(unknown.map(|why| format!("{kind}: {why}")));
    }
    let n = wrong.len();
    assert!(n == 0, "{n} are not right:\n{}", wrong.join("\n"));
}

/// A few small files of every kind there is: several views, a sketch that is not read,
/// arrays given by element, by list and with `:EXCEPT:`, macros, tables, groups, and data
/// from other files.
const FEW: &[&str] = &[
    "test/bobby/vdf/econ/mark2.mdl",
    "test/metasd/FREE/FREE6/FREE6-original/energy_tech_cld.mdl",
    "test/metasd/pink-noise/PinkNoise2010.mdl",
    "test/sdeverywhere/models/directconst/directconst.mdl",
    "test/test-models/samples/SIR/SIR.mdl",
    "test/test-models/samples/teacup/teacup.mdl",
    "test/test-models/tests/except/test_except.mdl",
    "test/test-models/tests/lookups_inline/test_lookups_inline.mdl",
    "test/test-models/tests/macro_multi_expression/test_macro_multi_expression.mdl",
    "test/test-models/tests/subscript_2d_arrays/test_subscript_2d_arrays.mdl",
];

#[test]
fn an_edit_of_a_file_changes_what_it_edits_and_nothing_else() {
    let mut files = files();
    files.retain(|file| FEW.contains(&&file.path[..]));
    assert_eq!(files.len(), FEW.len());
    for (kind, made, wrong) in sweep(&files, 1) {
        assert!(made > 0, "{kind} is made to none of the files");
        assert_eq!(wrong, Vec::<String>::new(), "{kind}");
    }
}

/// Two views, a macro, groups, and what a project has no place for: comments, a slider, a
/// graph, ranges of units, `:SUPPLEMENTARY`, a custom graph, and the settings.
const FILE: &str = r#"{UTF-8}
:MACRO: DOUBLE(in put)
DOUBLE = in put*2 {twice}
	~	in put
	~		|
:END OF MACRO:
Region: North, South,West ~~|
Birth  Rate =
	0.10*DOUBLE( Food[North] ) /\
		1e3 {of the whole}
	~	1/year [0,1,0.1]
	~	How many are born. \
		Of the whole.
	~	:SUPPLEMENTARY
	|

Food[Region] = 1,2,
  3.50
	~	ton [0,?]
	~	|
Eaten[North] = Food[North] ~~|
Eaten[South] = :NA: ~ ton ~ In the south|
Eaten[West] = 0 ~~|

********************************************************
	.People
********************************************************~
		Who there is
	|

People= INTEG (
	births  - deaths,
		100)
	~	person
	~		|

births = People*Birth  Rate ~ person/year ~|
deaths =
	People*0.1
	~	person/year
	~		|
Stock Of Food=INTEG(SUM(Food[Region!])-People/100, 7) ~ ton ~|

********************************************************
	.Control
********************************************************~
		Simulation Control Parameters
	|

FINAL TIME  = 100
	~	year
	~	The final time for the simulation.
	|

INITIAL TIME  = 0 ~ year ~|
SAVEPER  = TIME STEP ~ year [0,?] ~|
TIME STEP  = 0.5
	~	year [0,?]
	~	|

\\\---/// Sketch information - do not modify anything except names
V300  Do not put anything below this section - it will be ignored
*First
$192-192-192,0,Times New Roman|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|72,72,100,0
10,1,People,300,200,40,20,3,3,0,0,0,0,0,0
12,2,48,150,200,10,8,0,3,0,0,-1,0,0,0
1,3,5,1,4,0,0,22,0,0,0,-1--1--1,,1|(240,200)|
1,4,5,2,100,0,0,22,0,0,0,-1--1--1,,1|(180,200)|
11,5,48,210,200,6,8,34,3,0,0,1,0,0,0
10,6,births,210,219,20,11,40,3,0,0,-1,0,0,0
12,7,0,60,60,40,20,8,4,0,0,-1,0,0,0
Written by hand, births too
12,8,0,60,90,60,20,3,12,0,0,0,0,0,0
Birth  Rate,0,1,0.1
10,9,Birth  Rate,210,300,40,11,8,3,0,0,0,0,0,0
1,10,9,6,1,0,43,0,0,64,0,-1--1--1,,1|(190,260)|
12,11,48,450,200,10,8,0,3,0,0,-1,0,0,0
1,12,14,11,4,0,0,22,0,0,0,-1--1--1,,1|(415,200)|
1,13,14,1,100,0,0,22,0,0,0,-1--1--1,,1|(360,200)|
11,14,48,380,200,6,8,34,3,0,0,1,0,0,0
10,15,deaths,380,219,20,11,40,3,0,0,-1,0,0,0
1,16,1,5,1,0,0,0,0,64,0,-1--1--1,,1|(250,180)|
1,17,1,14,1,0,0,0,0,64,0,-1--1--1,,1|(340,180)|
10,18,Food,100,300,40,20,8,2,0,3,-1,0,0,0,128-128-128,0-0-0,|12||128-128-128
1,19,18,9,0,0,0,0,0,64,0,-1--1--1,,1|(0,0)|
\\\---/// Sketch information - do not modify anything except names
V300  Do not put anything below this section - it will be ignored
*Second
$192-192-192,0,Times New Roman|12||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|72,72,100,0
10,1,Food,100,100,40,20,8,3,0,0,0,0,0,0
10,2,People,300,100,40,20,8,2,0,3,-1,0,0,0,128-128-128,0-0-0,|12||128-128-128
10,4,Eaten,100,200,40,20,8,3,0,0,0,0,0,0
1,5,1,4,0,0,0,0,0,64,0,-1--1--1,,1|(0,0)|
12,6,0,500,300,150,150,3,12,0,0,1,0,0,0
A_Graph
10,7,Stock Of Food,300,200,60,20,3,3,0,0,0,0,0,0
///---\\\
:GRAPH A_Graph
:TITLE Who eats
:X-AXIS Time
:SCALE
:VAR People
:VAR Birth  Rate|Born
:VAR deaths
:L<%^E!@
1:Current.vdf
9:Current
22:ton,tons,tonne
22:year,years
15:0,0,0,0,0,0
24:0
25:100
26:80
5:Birth  Rate
"#;

/// Saves edits into `text`, one after the other, which must be done in its place, and
/// says what is said of it.
fn save_edits(
    text: &str,
    project_ops: Vec<ProjectOperation>,
    ops: Vec<Vec<ModelOperation>>,
) -> (String, Vec<String>) {
    let project = open_vensim(text).expect("the text opens");
    let edited = landed(&project, project_ops, vec![]).expect("the edits land");
    let edited = ops.into_iter().fold(edited, |project, ops| {
        landed(&project, vec![], ops).expect("the edits land")
    });
    let saved = save_into_mdl(text, &edited, None).expect("the project saves");
    assert_eq!(saved.written_anew, None, "{text}");
    let again = save_into_mdl(&saved.text, &edited, None).expect("the project saves");
    assert_eq!(again.text, saved.text, "saved again it is another file");
    let said = saved.warnings.into_iter().map(|w| w.message);
    (saved.text, said.collect())
}

/// `text` with each of `changes` made in the one place that has it.
fn with(text: &str, changes: &[(&str, &str)]) -> String {
    let mut text = text.to_string();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replace(from, to);
    }
    text
}

fn aux(ident: &str, equation: &str) -> Aux {
    Aux {
        ident: ident.to_string(),
        equation: Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        ai_state: None,
        uid: None,
        compat: Compat::default(),
    }
}

fn element(ident: &str, element: &str, equation: &str) -> ModelOperation {
    ModelOperation::SetElementEquation {
        ident: ident.to_string(),
        element: vec![element.to_string()],
        equation: Some(equation.to_string()),
    }
}

/// A day's edits of [`FILE`], and what each changes.
#[allow(clippy::type_complexity)]
fn a_days_edits() -> (
    Vec<ProjectOperation>,
    Vec<Vec<ModelOperation>>,
    Vec<(&'static str, &'static str)>,
) {
    let project = open_vensim(FILE).expect("the text opens");
    let mut specs = project.sim_specs.clone();
    specs.stop = 200.0;
    specs.sim_method = SimMethod::RungeKutta4;
    let View::StockFlow(view) = &project.default_model().unwrap().views[0];
    let food = view.elements.iter().find(|e| e.get_name() == Some("Food"));
    let Some(ViewElement::Aux(food)) = food else {
        panic!("it is drawn");
    };
    let mut food = food.clone();
    food.x += 12.0;
    let ops = vec![
        rename("birth_rate", "Fertility"),
        ModelOperation::SetEquation {
            ident: "births".to_string(),
            equation: "People * Fertility + 1".to_string(),
        },
        ModelOperation::SetUnits {
            ident: "food".to_string(),
            units: Some("tonne".to_string()),
        },
        ModelOperation::SetNotes {
            ident: "eaten".to_string(),
            notes: "Not in the north".to_string(),
        },
        element("food", "south", "20"),
        element("eaten", "west", "food[west] / 2"),
    ];
    let moved = vec![edit_view(vec![ViewElement::Aux(food)], vec![])];
    let project_ops = vec![ProjectOperation::SetSimSpecs(specs)];
    let changes = vec![
        ("\nBirth  Rate =\n", "\nFertility =\n"),
        (
            "births = People*Birth  Rate ~",
            "births = People*Fertility + 1 ~",
        ),
        ("ton [0,?]\n\t~	|\nEaten", "tonne [0,?]\n\t~	|\nEaten"),
        ("~ ton ~ In the south|", "~ ton ~ Not in the north|"),
        ("= 1,2,\n  3.50", "= 1,20,\n  3.50"),
        ("Eaten[West] = 0 ~~|", "Eaten[West] = Food[west] / 2 ~~|"),
        ("10,1,Food,100,100", "10,1,Food,112,100"),
        ("FINAL TIME  = 100", "FINAL TIME  = 200"),
        ("\n25:100\n", "\n25:200\n"),
        ("15:0,0,0,0,0,0", "15:0,0,0,1,0,0"),
        ("\nBirth  Rate,0,1", "\nFertility,0,1"),
        ("10,9,Birth  Rate,", "10,9,Fertility,"),
        (":VAR Birth  Rate|Born", ":VAR Fertility|Born"),
        ("5:Birth  Rate", "5:Fertility"),
    ];
    (project_ops, vec![ops, moved], changes)
}

/// Each of a day's edits is where it was made, and nothing else of the file is other,
/// however its lines end and whether it says that it is in UTF-8 or does not.
#[test]
fn several_edits_in_one_save_are_each_in_their_place() {
    let (project_ops, ops, changes) = a_days_edits();
    let expected = with(FILE, &changes);
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let unmarked = |text: &str| text.replace("{UTF-8}\n", "");
    for (text, expected) in [
        (FILE.to_string(), expected.clone()),
        (crlf(FILE), crlf(&expected)),
        (unmarked(FILE), unmarked(&expected)),
    ] {
        let (saved, said) = save_edits(&text, project_ops.clone(), ops.clone());
        assert_eq!(saved, expected);
        assert_eq!(said, Vec::<String>::new());
    }
}

/// The rate and the initial value of the one stock of [`FILE`] whose rate is no sum of
/// flows, and what the flow that the reader makes of it comes after.
const RATE: &str = "INTEG(SUM(Food[Region!])-People/100, 7)";
const AFTER_FOOD: &str = "3.50\n\t~\tton [0,?]\n\t~\t|";
const NO_UNITS: &str = "\n\t~\t\n\t~\t\n\t|";

/// Each edit of [`FILE`], what it changes, and what is said of it.
#[test]
fn an_edit_is_where_the_file_has_what_it_is_of() {
    let deleted = |name: &str| ModelOperation::DeleteVariable {
        ident: name.to_string(),
    };
    let equation = |name: &str, equation: &str| ModelOperation::SetEquation {
        ident: name.to_string(),
        equation: equation.to_string(),
    };
    check_edits(&[
        // An element of a list that is no number: each has an equation of its own.
        (
            element("food", "south", "TIME"),
            &[(
                "Food[Region] = 1,2,\n  3.50\n\t~\tton [0,?]\n\t~\t|\n",
                "Food[North]=\n\t1\n\t~~|\nFood[South]=\n\tTime\n\t~~|\nFood[West]=\n\t3.5\n\t~\tton [0,?]\n\t~\t\n\t|\n",
            )],
            &[],
        ),
        // A rate that is no sum of flows is in the stock's own equation, until it is
        // another, or the stock has another name and the flow has not.
        (
            equation("stock_of_food_net_flow", "SUM(Food[*]) - People / 50"),
            &[
                (RATE, "INTEG(stock of food net flow, 7)"),
                (
                    AFTER_FOOD,
                    &format!(
                        "{AFTER_FOOD}\n\nstock of food net flow = SUM(Food[Region!]) - People / 50{NO_UNITS}"
                    ),
                ),
            ],
            &[],
        ),
        (
            rename("stock_of_food", "Larder"),
            &[
                ("Stock Of Food=", "Larder="),
                (RATE, "INTEG(stock of food net flow, 7)"),
                (
                    AFTER_FOOD,
                    &format!(
                        "{AFTER_FOOD}\n\nstock of food net flow = SUM(Food[Region!]) - People / 100{NO_UNITS}"
                    ),
                ),
                ("10,7,Stock Of Food,", "10,7,Larder,"),
            ],
            &[],
        ),
        // What is of the stock alone leaves its rate where it is.
        (
            equation("stock_of_food", "8"),
            &[("People/100, 7)", "People/100, 8)")],
            &[],
        ),
        // The same name spelled otherwise.
        (
            rename("deaths", "Deaths"),
            &[
                ("- deaths,", "- Deaths,"),
                ("\ndeaths =", "\nDeaths ="),
                ("10,15,deaths,", "10,15,Deaths,"),
                (":VAR deaths", ":VAR Deaths"),
            ],
            &[],
        ),
        (
            deleted("birth_rate"),
            &[
                (
                    "\nBirth  Rate =\n\t0.10*DOUBLE( Food[North] ) /\\\n\t\t1e3 {of the whole}\n\t~\t1/year [0,1,0.1]\n\t~\tHow many are born. \\\n\t\tOf the whole.\n\t~\t:SUPPLEMENTARY\n\t|",
                    "",
                ),
                ("10,9,Birth  Rate,210,300,40,11,8,3,0,0,0,0,0,0\n", ""),
                ("1,10,9,6,1,0,43,0,0,64,0,-1--1--1,,1|(190,260)|\n", ""),
                // Its ghost of what only it read.
                (
                    "10,18,Food,100,300,40,20,8,2,0,3,-1,0,0,0,128-128-128,0-0-0,|12||128-128-128\n",
                    "",
                ),
                ("1,19,18,9,0,0,0,0,0,64,0,-1--1--1,,1|(0,0)|\n", ""),
            ],
            &[
                "the model has no 'birth_rate' any more, and 1 line of a custom graph and 1 slider in the file still name it",
            ],
        ),
        // The flows of a stock that is gone are flows of none, which the reader has as
        // auxiliaries: each keeps its name's record alone.
        (
            deleted("people"),
            &[
                (
                    "\n\nPeople= INTEG (\n\tbirths  - deaths,\n\t\t100)\n\t~\tperson\n\t~\t\t|",
                    "",
                ),
                (
                    "10,1,People,300,200,40,20,3,3,0,0,0,0,0,0\n12,2,48,150,200,10,8,0,3,0,0,-1,0,0,0\n1,3,5,1,4,0,0,22,0,0,0,-1--1--1,,1|(240,200)|\n1,4,5,2,100,0,0,22,0,0,0,-1--1--1,,1|(180,200)|\n11,5,48,210,200,6,8,34,3,0,0,1,0,0,0\n10,6,births,210,219,",
                    "10,6,births,210,180,",
                ),
                ("1|(190,260)|", "1|(180,240)|"),
                (
                    "12,11,48,450,200,10,8,0,3,0,0,-1,0,0,0\n1,12,14,11,4,0,0,22,0,0,0,-1--1--1,,1|(415,200)|\n1,13,14,1,100,0,0,22,0,0,0,-1--1--1,,1|(360,200)|\n11,14,48,380,200,6,8,34,3,0,0,1,0,0,0\n10,15,deaths,380,219,20,11,40,3,0,0,-1,0,0,0\n1,16,1,5,1,0,0,0,0,64,0,-1--1--1,,1|(250,180)|\n1,17,1,14,1,0,0,0,0,64,0,-1--1--1,,1|(340,180)|\n",
                    "10,15,deaths,380,220,20,11,40,3,0,0,-1,0,0,0\n",
                ),
                (
                    "10,2,People,300,100,40,20,8,2,0,3,-1,0,0,0,128-128-128,0-0-0,|12||128-128-128\n",
                    "",
                ),
            ],
            &[
                "the model has no 'people' any more, and 1 line of a custom graph in the file still names it",
            ],
        ),
        // One that is new has its place among the others and its arrow.
        (
            ModelOperation::UpsertAux(aux("Brand New", "Food[North] + 1")),
            &[
                (
                    ":SUPPLEMENTARY\n\t|\n",
                    &format!(":SUPPLEMENTARY\n\t|\n\nBrand New = Food[North] + 1{NO_UNITS}\n"),
                ),
                (
                    "10,7,Stock Of Food,300,200,60,20,3,3,0,0,0,0,0,0\n",
                    "10,7,Stock Of Food,300,200,60,20,3,3,0,0,0,0,0,0\n10,8,Brand New,100,38,40,20,8,3,0,0,-1,0,0,0\n1,9,1,8,0,0,0,0,0,64,0,-1--1--1,,1|(0,0)|\n",
                ),
            ],
            &[],
        ),
        // One of another kind is what it was, but for its equation and its shape.
        (
            ModelOperation::UpsertAux(aux("Stock Of Food", "People * 7")),
            &[
                (
                    AFTER_FOOD,
                    &format!(
                        "{AFTER_FOOD}\n\nstock of food net flow = SUM(Food[Region!]) - People / 100{NO_UNITS}"
                    ),
                ),
                (&format!("{RATE} ~ ton"), "People * 7 ~ "),
                (
                    "10,7,Stock Of Food,300,200,60,20,3,3,0,0,0,0,0,0\n",
                    "10,7,Stock Of Food,300,200,40,20,8,3,0,0,-1,0,0,0\n1,8,2,7,1,0,0,0,0,64,0,-1--1--1,,1|(335,150)|\n",
                ),
            ],
            &[],
        ),
    ]);
}

/// Each edit alone, the places it changes, and what is said of it.
type Row<'a> = (ModelOperation, &'a [(&'a str, &'a str)], &'a [&'a str]);

fn check_edits(rows: &[Row<'_>]) {
    for (op, changes, warns) in rows {
        let (saved, said) = save_edits(FILE, vec![], vec![vec![op.clone()]]);
        assert_eq!(saved, with(FILE, changes));
        assert_eq!(said, *warns);
    }
}

/// What only a part of the files has: a sketch of an old version, data in other files, and
/// lines that end as no other's.
#[test]
fn a_file_that_is_not_read_whole_is_edited_where_it_is_read() {
    // The sketch is not read, so it stays as long as the project is not drawn anew.
    let old = "a = 1 ~~|\nb = a ~~|\n\\\\\\---/// Sketch information\nV160  Do not put\n*View\n10,1,a,1,2\n///---\\\\\\\n15:0,0,0\n";
    let equation = |name: &str, equation: &str| ModelOperation::SetEquation {
        ident: name.to_string(),
        equation: equation.to_string(),
    };
    let (saved, said) = save_edits(old, vec![], vec![vec![equation("a", "2")]]);
    assert_eq!((saved, said), (old.replace("a = 1", "a = 2"), vec![]));
    let project = open_vensim(old).unwrap();
    let mut drawn = landed(&project, vec![], vec![equation("a", "2")]).unwrap();
    drawn.models[0].views = open_vensim(FILE).unwrap().models[0].views.clone();
    let saved = save_into_mdl(old, &drawn, None).unwrap();
    assert_eq!(saved.text, old.replace("a = 1", "a = 2"));
    let said: Vec<_> = saved.warnings.iter().map(|w| &w.message[..]).collect();
    assert!(
        said.iter()
            .any(|said| said.contains("the diagram drawn here is not saved")),
        "{said:?}"
    );

    let cr = "a = 1 ~~|\rb = a ~~|\r\\\\\\---/// Sketch\r";
    let (saved, _) = save_edits(cr, vec![], vec![vec![equation("a", "2")]]);
    assert_eq!(saved, cr.replace("a = 1", "a = 2"));

    // The data that an array is read from is not at hand here.
    let given = "D: A, B ~~|\nx[D] = GET DIRECT CONSTANTS('there.csv', ',', 'B2') ~~|\ny = 1 ~~|\n\\\\\\---///\n";
    let dir = std::env::temp_dir().join(format!("saves_into_mdl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("there.csv"), "a,b\n1,5\n2,6\n").unwrap();
    let data = FilesystemDataProvider::new(&dir);
    let project = open_vensim_with_data(given, Some(&data)).unwrap();
    let edited = landed(&project, vec![], vec![equation("y", "2")]).unwrap();
    let with_data = save_into_mdl(given, &edited, Some(&data)).unwrap();
    // Its own numbers edited, they are the array's own.
    let numbers = landed(&project, vec![], vec![element("x", "b", "7")]).unwrap();
    let numbers = save_into_mdl(given, &numbers, Some(&data)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(with_data.text, given.replace("y = 1", "y = 2"));
    let call = "GET DIRECT CONSTANTS('there.csv', ',', 'B2')";
    assert_eq!(numbers.text, given.replace(call, "5, 7"));
    let said = numbers.warnings.iter().map(|w| &w.message[..]);
    let own = "'x' was read from other files, and has the numbers that were there in its own equation now";
    assert_eq!(said.collect::<Vec<_>>(), [own]);
    let without = save_into_mdl(given, &edited, None).unwrap();
    assert_eq!(without.text, to_mdl(&edited).unwrap());
    let why = without.written_anew.expect("it says why");
    assert!(why.contains("not a model that Simlin reads"), "{why}");
}

/// An element is edited in the equation that the file has for it, whatever the writer
/// makes of the array: here it has a list for the first, and an equation for each element
/// of the second.
#[test]
fn an_element_is_edited_in_its_own_equation() {
    let text = "D: A, B, C ~~|\nRest: B, C ~~|\nx[A] = 1 {one} ~~|\nx[B]=2.0 ~~|\nx[C]=3 ~ ton ~ all|\n\
                y[A]=x[A]  *2 ~~|\ny[Rest] = x[A]*3 + x[Rest] ~~|\n\\\\\\---///\n";
    for (op, changes) in [
        (element("x", "b", "5"), ("x[B]=2.0", "x[B]=5")),
        (
            element("x", "a", "TIME"),
            ("x[A] = 1 {one}", "x[A] = Time {one}"),
        ),
        (element("y", "a", "x[a] * 7"), ("x[A]  *2", "x[A]  *7")),
    ] {
        let (saved, said) = save_edits(text, vec![], vec![vec![op]]);
        assert_eq!((saved, said), (with(text, &[changes]), vec![]));
    }
}

/// What a file has no place for yet is put in: a diagram, a unit and a note. A pipe that
/// is moved alone is moved where it is.
#[test]
fn what_a_file_has_no_place_for_is_put_in() {
    let text = "a = 1|\nb = a ~ ton|\n";
    let units = ModelOperation::SetUnits {
        ident: "a".to_string(),
        units: Some("ton".to_string()),
    };
    let notes = ModelOperation::SetNotes {
        ident: "b".to_string(),
        notes: "all".to_string(),
    };
    let (saved, said) = save_edits(text, vec![], vec![vec![units, notes]]);
    let expected = "a = 1\n\t~\tton\n\t~\t\n\t|\nb = a ~ ton\n\t~\tall\n\t|\n";
    assert_eq!((&saved[..], said), (expected, vec![]));

    for text in [
        text.to_string(),
        format!("{text}\\\\\\---///\n///---\\\\\\\n"),
    ] {
        let mut project = open_vensim(&text).unwrap();
        let box_of_a = "10,1,a,100,100,40,20,8,3,0,0,0,0,0,0";
        let drawn = format!("a = 1|\n\\\\\\---///\nV300\n*V\n{box_of_a}\n///---\\\\\\\n");
        project.models[0].views = open_vensim(&drawn).unwrap().models.remove(0).views;
        let saved = save_into_mdl(&text, &project, None).unwrap();
        assert_eq!(saved.written_anew, None);
        assert!(
            saved.text.starts_with("a = 1|\nb = a ~ ton|\n"),
            "{}",
            saved.text
        );
        assert!(saved.text.contains("10,1,a,100,100,"), "{}", saved.text);
    }

    let mut project = open_vensim(FILE).unwrap();
    let mut view = view_of(&project);
    view.elements.update(|e| match e {
        ViewElement::Flow(flow) if flow.name == "births" => {
            let mut flow = flow.clone();
            flow.points.iter_mut().for_each(|point| point.y += 5.0);
            flow.y += 5.0;
            Some(ViewElement::Flow(flow))
        }
        _ => None,
    });
    project.models[0].views = vec![View::StockFlow(view)];
    let saved = save_into_mdl(FILE, &project, None).unwrap();
    assert_eq!(saved.written_anew, None);
    let beyond = lines_beyond(&saved.text, FILE);
    assert!(
        beyond.iter().any(|line| line.starts_with("1,4,5,2,100,")),
        "{beyond:?}"
    );
    assert!(beyond.len() < 8, "{beyond:?}");
}

/// What no host does but by hand, or few files have, is written anew, and the save says why.
#[test]
fn a_rare_edit_is_written_anew() {
    let mut renamed = open_vensim(FILE).unwrap();
    let mut view = view_of(&renamed);
    view.elements.update(|e| match e {
        ViewElement::Group(group) if group.name == "Second" => {
            let mut group = group.clone();
            group.name = "Other".to_string();
            Some(ViewElement::Group(group))
        }
        _ => None,
    });
    renamed.models[0].views = vec![View::StockFlow(view)];
    let two = "E <-> F ~~|\nF: F1, F2 ~~|\ne[E] = 10, 20 ~~|\nf[F] = 1, 2 ~~|\n\\\\\\---///\n";
    let mut reordered = open_vensim(two).unwrap();
    for dimension in reordered.dimensions.iter_mut().filter(|d| d.name == "F") {
        if let DimensionElements::Named(elements) = &mut dimension.elements {
            elements.reverse();
        }
    }
    for (text, project) in [(FILE, renamed), (two, reordered)] {
        let saved = save_into_mdl(text, &project, None).unwrap();
        assert_eq!(saved.text, to_mdl(&project).unwrap());
        let why = saved.written_anew.expect("it says why");
        assert!(why.contains("could not be made in it as it stood"), "{why}");
    }
}

/// A file that is no model any more is not edited; the project is written, and says so.
#[test]
fn a_file_that_is_no_model_any_more_is_written_anew() {
    let project = open_vensim(FILE).unwrap();
    let saved = save_into_mdl("a = = 1 ~~|", &project, None).unwrap();
    assert_eq!(saved.text, to_mdl(&project).unwrap());
    let why = saved.written_anew.expect("it says why");
    assert!(why.contains("not a model that Simlin reads"), "{why}");
}

fn set(ident: &str, equation: &str) -> ModelOperation {
    ModelOperation::SetEquation {
        ident: ident.to_string(),
        equation: equation.to_string(),
    }
}

fn units(ident: &str, units: Option<&str>) -> ModelOperation {
    ModelOperation::SetUnits {
        ident: ident.to_string(),
        units: units.map(str::to_string),
    }
}

/// `text` after a drawing in it is changed, which must be done in its place.
fn redrawn(text: &str, change: impl Fn(&ViewElement) -> Option<ViewElement>) -> String {
    let mut project = open_vensim(text).expect("the text opens");
    let mut view = view_of(&project);
    view.elements.update(change);
    project.models[0].views = vec![View::StockFlow(view)];
    let saved = save_into_mdl(text, &project, None).expect("the project saves");
    assert_eq!(saved.written_anew, None, "{text}");
    assert_ne!(saved.text, text, "nothing is drawn otherwise");
    let again = save_into_mdl(&saved.text, &project, None).expect("the project saves");
    assert_eq!(again.text, saved.text, "saved again it is another file");
    saved.text
}

fn moved(name: &'static str, by: (f64, f64)) -> impl Fn(&ViewElement) -> Option<ViewElement> {
    move |e| match e {
        ViewElement::Flow(flow) if flow.name == name => {
            let mut flow = flow.clone();
            for point in &mut flow.points {
                (point.x, point.y) = (point.x + by.0, point.y + by.1);
            }
            (flow.x, flow.y) = (flow.x + by.0, flow.y + by.1);
            Some(ViewElement::Flow(flow))
        }
        ViewElement::Aux(aux) if aux.name == name => {
            let mut aux = aux.clone();
            (aux.x, aux.y) = (aux.x + by.0, aux.y + by.1);
            Some(ViewElement::Aux(aux))
        }
        _ => None,
    }
}

/// The name of `births` where a person has put it, away from its valve.
const ASIDE: (&str, &str) = ("10,6,births,210,219,", "10,6,births,236,240,");

/// An arrow has the bend that it is given, by where the file has its ends.
#[test]
fn an_arrow_is_reshaped() {
    let aside = with(FILE, &[ASIDE]);
    for text in [FILE, &aside] {
        let links = |project: &Project| -> Vec<Link> {
            let is_link = |e: &ViewElement| match e {
                ViewElement::Link(link) => Some(link.clone()),
                _ => None,
            };
            view_of(project)
                .elements
                .iter()
                .filter_map(is_link)
                .collect()
        };
        let all = links(&open_vensim(text).unwrap());
        assert_eq!(all.len(), 5);
        for (n, link) in all.iter().enumerate() {
            let saved = redrawn(text, |e| match e {
                ViewElement::Link(own) if own.uid == link.uid => {
                    let shape = LinkShape::Arc(10.0);
                    Some(ViewElement::Link(Link {
                        shape,
                        ..own.clone()
                    }))
                }
                _ => None,
            });
            let beyond = lines_beyond(&saved, text);
            assert!(
                matches!(&beyond[..], [one] if one.starts_with("1,")),
                "{beyond:?}"
            );
            let LinkShape::Arc(angle) = links(&open_vensim(&saved).unwrap())[n].shape else {
                panic!("it is straight");
            };
            // A bend is by one whole point, which is more degrees the shorter the arrow is.
            assert!((angle - 10.0).abs() < 3.0, "{n}: {angle}");
        }
    }
}

/// The name of a flow that a person has put aside stays as far from its valve when the
/// flow moves. A straight arrow stays so when an end of it moves.
#[test]
fn what_is_drawn_moves_by_as_much_as_it_was_moved() {
    let saved = redrawn(&with(FILE, &[ASIDE]), moved("births", (0.0, 5.0)));
    for line in ["\n11,5,48,210,205,", "\n10,6,births,236,245,"] {
        assert!(saved.contains(line), "{line} in {saved}");
    }
    // The point is on the line between the two, which the reader has as no bend, and the
    // writer, whose name of the flow is elsewhere, writes no point before or after.
    let rate = "10,9,Birth  Rate,210,300,";
    let text = with(FILE, &[ASIDE, ("|(190,260)|", "|(223,270)|")]);
    let saved = redrawn(&text, moved("Birth_Rate", (40.0, 0.0)));
    let expected = [
        (rate, "10,9,Birth  Rate,250,300,"),
        ("|(223,270)|", "|(0,0)|"),
    ];
    assert_eq!(saved, with(&text, &expected));
}

/// The name of a flow need not be numbered after its valve: the reader takes the one that
/// is where the writer puts one.
#[test]
fn a_flow_is_edited_whatever_its_numbers_are() {
    let text = with(
        FILE,
        &[
            ("10,6,births,", "10,20,births,"),
            ("1,10,9,6,", "1,10,9,20,"),
        ],
    );
    let saved = redrawn(&text, moved("births", (0.0, 5.0)));
    for line in ["\n11,5,48,210,205,", "\n10,20,births,210,224,"] {
        assert!(saved.contains(line), "{line} in {saved}");
    }
    let births = ModelOperation::DeleteVariable {
        ident: "births".to_string(),
    };
    let (saved, _) = save_edits(&text, vec![], vec![vec![births]]);
    for line in [
        "\n11,5,", "\n10,20,", "\n1,3,", "\n1,4,", "\n12,2,", "\n1,10,",
    ] {
        assert!(!saved.contains(line), "{line} in {saved}");
    }
}

/// An arrow from a valve is no pipe, and is from the name of the flow once that has no
/// valve.
#[test]
fn an_arrow_from_a_valve_is_no_pipe() {
    let ghost = "10,18,Food,100,300,";
    let seen = "10,20,Seen,480,300,40,20,8,3,0,0,0,0,0,0\n1,21,14,20,1,0,43,0,0,64,0,-1--1--1,,1|(440,240)|\n";
    let text = with(
        FILE,
        &[
            ("\nStock Of Food=", "\nSeen = deaths ~~|\nStock Of Food="),
            (ghost, &format!("{seen}{ghost}")),
        ],
    );
    let people = ModelOperation::DeleteVariable {
        ident: "people".to_string(),
    };
    let (saved, _) = save_edits(&text, vec![], vec![vec![people]]);
    assert!(saved.contains("\n1,21,15,20,1,0,43,"), "{saved}");
}

/// A variable that is made a flow has a valve, which is numbered before its name.
#[test]
fn a_variable_becomes_a_flow() {
    let text = "a = 1 {one} ~ ton ~|\ns = INTEG(b, 5) ~ ton ~|\nb = 2 ~ ton ~|\n\\\\\\---///\nV300\n*V\n\
                10,1,s,300,200,40,20,3,3,0,0,0,0,0,0\n12,2,48,150,200,10,8,0,3,0,0,-1,0,0,0\n\
                1,3,5,1,4,0,0,22,0,0,0,-1--1--1,,1|(240,200)|\n1,4,5,2,100,0,0,22,0,0,0,-1--1--1,,1|(180,200)|\n\
                11,5,48,210,200,6,8,34,3,0,0,1,0,0,0\n10,6,b,210,219,20,11,40,3,0,0,-1,0,0,0\n\
                10,7,a,300,400,40,20,8,3,0,0,0,0,0,0\n///---\\\\\\\n";
    let a = Flow {
        ident: "a".to_string(),
        equation: Equation::Scalar("1".to_string()),
        documentation: String::new(),
        units: Some("ton".to_string()),
        gf: None,
        ai_state: None,
        uid: None,
        compat: Compat::default(),
    };
    let ops = vec![
        ModelOperation::UpsertFlow(a),
        ModelOperation::UpdateStockFlows {
            ident: "s".to_string(),
            inflows: vec!["b".to_string(), "a".to_string()],
            outflows: vec![],
        },
    ];
    let (saved, _) = save_edits(text, vec![], vec![ops]);
    assert!(saved.starts_with("a = 1 {one} ~ ton ~|\n"), "{saved}");
    let number = |line: &str| line.split(',').nth(1).unwrap().parse::<i32>().unwrap();
    let name = saved
        .lines()
        .find(|line| line.starts_with("10,") && line.contains(",a,"));
    let name = number(name.expect("it is drawn"));
    let valve = format!("\n11,{},", name - 1);
    assert!(name != 7 && saved.contains(&valve), "{saved}");
}

/// A record that ends before the field that is to be edited is no record to edit.
#[test]
fn a_record_that_is_cut_short_is_not_edited() {
    let sketch = |records: &str| {
        format!("a = 1 ~~|\nb = a ~~|\n\\\\\\---///\nV300\n*V\n{records}\n///---\\\\\\\n")
    };
    let b = "10,2,b,300,100,40,20,8,3,0,0,0,0,0,0";
    for a in ["10,1,a,100,100", "10,1,a,100,100,40,20,8,3"] {
        let text = sketch(&[a, b].join("\n"));
        let project = open_vensim(&text).unwrap();
        let saved = redrawn(&text, moved("a", (0.0, 20.0)));
        assert!(saved.contains("\n10,1,a,100,120"), "{saved}");
        // What it is drawn as is after the last of them.
        let stock = ModelOperation::UpsertStock(Stock {
            ident: "a".to_string(),
            equation: Equation::Scalar("1".to_string()),
            documentation: String::new(),
            units: None,
            inflows: vec![],
            outflows: vec![],
            ai_state: None,
            uid: None,
            compat: Compat::default(),
        });
        let edited = landed(&project, vec![], vec![stock]).unwrap();
        let saved = save_into_mdl(&text, &edited, None).unwrap();
        assert_eq!(saved.text, to_mdl(&edited).unwrap());
        assert!(saved.written_anew.is_some());
    }
    // Wherever one ends, it is saved.
    let a = "10,1,a,100,100,40,20,8,3,0,0,0,0,0,0";
    let arrow = "1,3,1,2,0,0,0,0,0,64,0,-1--1--1,,1|(200,60)|";
    for (before, last) in [(a.to_string(), b), ([a, b].join("\n"), arrow)] {
        for end in 0..last.len() {
            let text = sketch(&[&before, &last[..end]].join("\n"));
            let Ok(project) = open_vensim(&text) else {
                continue;
            };
            for op in [rename("b", "c"), ModelOperation::UpsertAux(aux("b", "2"))] {
                let edited = landed(&project, vec![], vec![op]).expect("the edit lands");
                save_into_mdl(&text, &edited, None).expect("the project saves");
            }
        }
    }
}

/// A range that a unit has stays where the unit goes, and one alone is no unit.
#[test]
fn a_range_stays_without_its_unit() {
    let text = "a = 1 ~ ton [0,9] ~|\nb = 2 ~ [0,9,1] ~|\n\\\\\\---///\n";
    let project = open_vensim(text).unwrap();
    assert_eq!(
        project.models[0].get_variable("b").unwrap().get_units(),
        None
    );
    for (op, change) in [
        (units("a", None), ("ton [0,9]", "[0,9]")),
        (units("b", Some("ton")), ("[0,9,1]", "ton [0,9,1]")),
    ] {
        let (saved, said) = save_edits(text, vec![], vec![vec![op]]);
        assert_eq!((saved, said), (with(text, &[change]), vec![]));
    }
}

/// The unit of an array is that of each of its equations that says one.
#[test]
fn a_unit_is_edited_wherever_it_is_said() {
    let text =
        "D: A, B, C ~~|\nx[A] = 1 ~ ton ~|\nx[B] = 2 ~~|\nx[C] = 3 ~ ton ~ all|\n\\\\\\---///\n";
    let (saved, _) = save_edits(text, vec![], vec![vec![units("x", Some("kg"))]]);
    assert_eq!(saved, text.replace("ton", "kg"));
}

/// The method alone, also in a file that has no line for it: `15:` is put after the last
/// of the settings, and a file that ends before them is given the writer's.
#[test]
fn the_method_is_edited() {
    let equations = "a = 1 ~~|\n";
    let sketch = "\\\\\\---///\nV300\n*V\n10,1,a,100,100,40,20,8,3,0,0,0,0,0,0\n";
    let settings = "///---\\\\\\\n:L<%^E!@\n1:a.vdf\n9:a";
    let no_line = [equations, sketch, settings, "\n"].concat();
    let in_place = |text: &str| {
        let mut specs = open_vensim(text).unwrap().sim_specs;
        specs.sim_method = SimMethod::RungeKutta4;
        let ops = vec![ProjectOperation::SetSimSpecs(specs)];
        save_edits(text, ops, vec![]).0
    };
    assert_eq!(
        in_place(FILE),
        with(FILE, &[("15:0,0,0,0,0,0", "15:0,0,0,1,0,0")])
    );
    assert_eq!(
        in_place(&no_line),
        with(&no_line, &[("\n9:a", "\n9:a\n15:0,0,0,1,0,0")])
    );
    for (text, markers) in [
        (equations.to_string(), 1),
        ([equations, sketch].concat(), 1),
    ] {
        let saved = in_place(&text);
        assert!(saved.starts_with(&text), "{saved}");
        assert!(saved.contains("\n15:0,0,0,1,0,0"), "{saved}");
        for marker in ["\\\\\\---///", "///---\\\\\\"] {
            assert_eq!(saved.matches(marker).count(), markers, "{saved}");
        }
    }
}

/// An element and a dimension have their new names wherever the file says them.
#[test]
fn an_element_is_renamed_after_the_equations_too() {
    let text = with(
        FILE,
        &[
            (":X-AXIS Time", ":X-AXIS Food[North]|Most"),
            (":VAR deaths", ":VAR Food[ North ]\n:VAR Eaten[Region]|all"),
            ("\nBirth  Rate,0,1,0.1", "\nFood[South,North],0,1,0.1"),
            ("5:Birth  Rate", "5:Food[North]\n6:North\n6:West"),
        ],
    );
    let element = ProjectOperation::RenameElement {
        dimension: "Region".to_string(),
        from: "North".to_string(),
        to: "Up".to_string(),
    };
    let dimension = ProjectOperation::RenameDimension {
        from: "Region".to_string(),
        to: "Place".to_string(),
    };
    let food = || vec![vec![rename("food", "Bread")]];
    for (op, lines) in [
        (
            element,
            [
                ":X-AXIS Bread[Up]|Most",
                ":VAR Bread[ Up ]",
                ":VAR Eaten[Region]|all",
                "Bread[South,Up],0,1,0.1",
                "5:Bread[Up]",
                "6:Up",
                "6:West",
            ],
        ),
        (
            dimension,
            [
                ":X-AXIS Bread[North]|Most",
                ":VAR Bread[ North ]",
                ":VAR Eaten[Place]|all",
                "Bread[South,North],0,1,0.1",
                "5:Bread[North]",
                "6:North",
                "6:West",
            ],
        ),
    ] {
        let (saved, said) = save_edits(&text, vec![op], food());
        for line in lines {
            assert!(saved.contains(&format!("\n{line}\n")), "{line} in {saved}");
        }
        assert_eq!(said, Vec::<String>::new());
    }
}

/// What the file says of a variable before its equation stays, but where the new equation
/// does not read there.
#[test]
fn the_kind_of_a_variable_stays() {
    let text = "h = 3 ~~|\nx :RAW: := h * 2 {c} ~~|\ny :INTERPOLATE: := x ~~|\n\\\\\\---///\n";
    for (op, change) in [
        (set("x", "7"), (":= h * 2 {c}", ":= 7 {c}")),
        (set("y", "h + x"), (":= x ", ":= h + x ")),
    ] {
        let (saved, _) = save_edits(text, vec![], vec![vec![op]]);
        assert_eq!(saved, with(text, &[change]));
    }
    let table = GraphicalFunction {
        kind: GraphicalFunctionKind::Continuous,
        x_points: Some(vec![0.0, 1.0]),
        y_points: vec![2.0, 3.0],
        x_scale: GraphicalFunctionScale { min: 0.0, max: 1.0 },
        y_scale: GraphicalFunctionScale { min: 0.0, max: 3.0 },
    };
    let table = ModelOperation::SetLookup {
        ident: "x".to_string(),
        element: None,
        lookup: Some(table),
    };
    let (saved, _) = save_edits(text, vec![], vec![vec![table]]);
    assert!(saved.contains("WITH LOOKUP"), "{saved}");
    assert!(!saved.contains(":RAW:"), "{saved}");
    assert!(saved.starts_with("h = 3 ~~|\n"), "{saved}");
}
