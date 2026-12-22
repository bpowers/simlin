// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project saved into the XMILE file it was opened from: the file changes
//! where the project was edited, and nowhere else.
//!
//! Every edit is a patch, as a host lands one, over every XMILE file under
//! `test/`: the whole of it as a gate, and a few files in the default suite.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use simlin_base::ast::print_ident;
use simlin_base::datamodel::{
    Aux, Compat, DataSource, DataSourceKind, Dimension, DimensionElements, Dt, Equation, Flow,
    Module, ModuleReference, Project, StockFlow, Variable, View, ViewElement, view_element,
};
use simlin_base::lexer::{Lexer, Token};
use simlin_base::{ModelOperation, ModelPatch, ProjectOperation, ProjectPatch, canonicalize};
use simlin_edit::apply_patch;
use simlin_formats::{Saved, open_xmile, save_into_xmile, to_xmile};

use crate::corpus::corpus;

fn open(text: &str) -> Project {
    open_xmile(&mut text.as_bytes()).unwrap_or_else(|err| panic!("{err}\n{text}"))
}

fn save(text: &str, project: &Project) -> Saved {
    save_into_xmile(text, project).expect("the project saves")
}

/// The text of every XMILE file under `test/` that opens, by its path.
fn files() -> Vec<(String, String)> {
    let paths = corpus().into_iter();
    let read = |path: String| {
        if path.to_lowercase().ends_with(".mdl") {
            return None;
        }
        let text = std::fs::read_to_string(format!("../../{path}")).ok()?;
        open_xmile(&mut text.as_bytes()).ok()?;
        Some((path, text))
    };
    let files: Vec<_> = paths.filter_map(read).collect();
    assert!(files.len() > 200, "only {} files open", files.len());
    files
}

/// The kinds of edit a host can make.
pub(crate) const KINDS: &[&str] = &[
    "an equation",
    "an element's equation",
    "units",
    "notes",
    "a table",
    "a new variable",
    "a variable deleted",
    "a variable renamed",
    "a stock's flows in another order",
    "a new element",
    "elements in another order",
    "a new dimension",
    "an element renamed",
    "a dimension renamed",
    "a moved box",
    "a new arrow",
    "an arrow reshaped",
    "a drawing removed",
    "a loop's name",
    "the run's times",
    "all of these at once",
];

/// `project` with one edit of a kind made to it, to the `nth` of what it can be
/// made to; None where there are not so many.
pub(crate) fn edited(project: &Project, kind: &str, nth: usize) -> Option<Project> {
    if kind == "all of these at once" {
        let others = KINDS.iter().filter(|other| **other != kind);
        let all = others.fold(project.clone(), |project, kind| {
            edited(&project, kind, nth).unwrap_or(project)
        });
        return (nth == 0).then_some(all);
    }
    let model = project.default_model()?;
    let of = |is: &dyn Fn(&Variable) -> bool| model.variables.iter().filter(|v| is(v)).nth(nth);
    let scalar =
        |v: &Variable| matches!(v.get_equation(), Some(Equation::Scalar(text)) if !text.is_empty());
    let ident = || Some(of(&scalar)?.get_ident().to_string());
    let named = || {
        let is_named =
            |d: &&Dimension| matches!(&d.elements, DimensionElements::Named(e) if e.len() > 1);
        project.dimensions.iter().filter(is_named).nth(nth)
    };
    let drawn = |is: fn(&ViewElement) -> bool| {
        let view = model.views.first();
        let all = view.map(|View::StockFlow(view)| view.elements.iter());
        all.into_iter().flatten().filter(move |e| is(e))
    };
    // What a file has one of is edited once.
    let once = || (nth == 0).then_some(());
    let op = match kind {
        "an equation" => {
            let ident = ident()?;
            let Some(Equation::Scalar(text)) = model.get_variable(&ident)?.get_equation() else {
                return None;
            };
            let equation = format!("({text}) * 2");
            ModelOperation::SetEquation { ident, equation }
        }
        "an element's equation" => {
            let of_one = |v: &Variable| {
                matches!(v.get_equation(), Some(Equation::Arrayed(over, own, ..))
                    if over.len() == 1 && !own.is_empty())
            };
            let variable = of(&of_one)?;
            let Some(Equation::Arrayed(_, own, ..)) = variable.get_equation() else {
                return None;
            };
            ModelOperation::SetElementEquation {
                ident: variable.get_ident().to_string(),
                element: vec![own[own.len() / 2].0.clone()],
                equation: Some("12 < 13".to_string()),
            }
        }
        "units" => ModelOperation::SetUnits {
            ident: ident()?,
            units: Some("widgets/year".to_string()),
        },
        "notes" => ModelOperation::SetNotes {
            ident: ident()?,
            notes: "a < b & \"c\"\non two lines".to_string(),
        },
        "a table" => {
            let variable = of(&|v| v.graphical_function().is_some())?;
            let mut lookup = variable.graphical_function()?.clone();
            *lookup.y_points.last_mut()? += 1.0;
            ModelOperation::SetLookup {
                ident: variable.get_ident().to_string(),
                element: None,
                lookup: Some(lookup),
            }
        }
        // Where it is drawn takes the layout a while to say.
        "a new variable" if nth > 2 => return None,
        "a new variable" => ModelOperation::UpsertAux(Aux {
            ident: "Brand new\\nthing".to_string(),
            equation: Equation::Scalar(format!("{} + 1", print_ident(&ident()?))),
            documentation: String::new(),
            units: Some("widgets".to_string()),
            gf: None,
            ai_state: None,
            uid: None,
            compat: Compat::default(),
        }),
        "a variable deleted" => ModelOperation::DeleteVariable { ident: ident()? },
        // One that nothing reads and no view draws leaves nothing to tell it by.
        "a variable renamed" => {
            let view = model.views.first();
            let drawn = view.map(|View::StockFlow(view)| view.elements.iter());
            let drawn = drawn
                .into_iter()
                .flatten()
                .filter_map(ViewElement::get_name);
            let mut shown: HashSet<String> = drawn.map(|n| canonicalize(n).into()).collect();
            let texts = model.variables.iter().flat_map(Variable::expression_texts);
            for (_, token, _) in texts.flat_map(|(_, text)| Lexer::new(text).flatten()) {
                if let Token::Ident(name) = token {
                    shown.insert(canonicalize(name).into());
                }
            }
            let is_shown = |v: &Variable| shown.contains(&*canonicalize(v.get_ident()));
            ModelOperation::RenameVariable {
                from: of(&is_shown)?.get_ident().to_string(),
                to: "Another name".to_string(),
            }
        }
        "a stock's flows in another order" => {
            let of_two = |v: &Variable| matches!(v, Variable::Stock(s) if s.inflows.len() > 1 || s.outflows.len() > 1);
            let Variable::Stock(mut stock) = of(&of_two)?.clone() else {
                return None;
            };
            stock.inflows.reverse();
            stock.outflows.reverse();
            ModelOperation::UpsertStock(stock)
        }
        "a moved box" => {
            let mut moved = drawn(|e| matches!(e, ViewElement::Aux(_) | ViewElement::Stock(_)));
            let mut moved = moved.nth(nth)?.clone();
            match &mut moved {
                ViewElement::Aux(e) => e.x += 10.3,
                ViewElement::Stock(e) => e.y += 10.3,
                _ => {}
            }
            edit_view(vec![moved], vec![])
        }
        "a new arrow" => {
            let ends = drawn(|e| matches!(e, ViewElement::Aux(_) | ViewElement::Alias(_)));
            let ends: Vec<i32> = ends.map(ViewElement::get_uid).collect();
            let (from, to) = (*ends.get(nth)?, *ends.last()?);
            let View::StockFlow(view) = model.views.first()?;
            edit_view(vec![arrow(view, from, to)], vec![])
        }
        "an arrow reshaped" => {
            let arrow = drawn(|e| matches!(e, ViewElement::Link(_))).nth(nth)?;
            let ViewElement::Link(mut link) = arrow.clone() else {
                return None;
            };
            let View::StockFlow(view) = model.views.first()?;
            let ((ax, ay), (bx, by)) = (place(view, link.from_uid)?, place(view, link.to_uid)?);
            let straight = (by - ay).atan2(bx - ax).to_degrees();
            link.shape = view_element::LinkShape::Arc((straight + 220.0).rem_euclid(360.0) - 180.0);
            edit_view(vec![ViewElement::Link(link)], vec![])
        }
        "a drawing removed" => {
            let mut removed = drawn(|e| matches!(e, ViewElement::Alias(_) | ViewElement::Link(_)));
            let removed = removed.nth(nth)?.get_uid();
            let joined = drawn(|e| matches!(e, ViewElement::Link(_)));
            let joined = joined.filter(|e| e.referenced_uids().contains(&removed));
            let with_it = joined.map(ViewElement::get_uid);
            edit_view(vec![], with_it.chain([removed]).collect())
        }
        "a loop's name" => {
            once()?;
            let mut project = project.clone();
            // As the agent server has every variable of a file it opens.
            let name = project.default_model_name().to_string();
            let mut variables = Vec::new();
            for (n, v) in (1000..)
                .zip(project.get_model(&name)?.variables.iter())
                .take(2)
            {
                variables.push((n, v.get_ident().to_string()));
            }
            for (n, ident) in &variables {
                match project.get_model_mut(&name)?.get_variable_mut(ident)? {
                    Variable::Stock(v) => v.uid = Some(*n),
                    Variable::Flow(v) => v.uid = Some(*n),
                    Variable::Aux(v) => v.uid = Some(*n),
                    Variable::Module(v) => v.uid = Some(*n),
                }
            }
            let op = ModelOperation::SetLoopName {
                variables: variables.into_iter().map(|(_, ident)| ident).collect(),
                name: "Growth & decay".to_string(),
                description: Some("two\nlines".to_string()),
            };
            return landed(&project, vec![], vec![op]);
        }
        _ => {
            let op = match kind {
                "a new element" => {
                    let mut dimension = named()?.clone();
                    if let DimensionElements::Named(elements) = &mut dimension.elements {
                        elements.insert(1, "Late".to_string());
                    }
                    ProjectOperation::UpsertDimension(dimension)
                }
                "elements in another order" => {
                    let mut dimension = named()?.clone();
                    if let DimensionElements::Named(elements) = &mut dimension.elements {
                        elements.reverse();
                    }
                    ProjectOperation::UpsertDimension(dimension)
                }
                "a new dimension" => {
                    once()?;
                    let elements = vec!["One".to_string(), "Two".to_string()];
                    let fresh = Dimension::named("Fresh Dim".to_string(), elements);
                    ProjectOperation::UpsertDimension(fresh)
                }
                "an element renamed" => {
                    let dimension = named()?;
                    let DimensionElements::Named(elements) = &dimension.elements else {
                        return None;
                    };
                    ProjectOperation::RenameElement {
                        dimension: dimension.name.clone(),
                        from: elements[0].clone(),
                        to: "Zeroth".to_string(),
                    }
                }
                "a dimension renamed" => ProjectOperation::RenameDimension {
                    from: project.dimensions.get(nth)?.name.clone(),
                    to: "other dim".to_string(),
                },
                "the run's times" => {
                    once()?;
                    let specs = model.sim_specs.as_ref().unwrap_or(&project.sim_specs);
                    let mut specs = specs.clone();
                    specs.stop += 7.0;
                    specs.save_step = Some(Dt::Dt(1.0));
                    ProjectOperation::SetSimSpecs(specs)
                }
                _ => unreachable!("{kind}"),
            };
            return landed(project, vec![op], vec![]);
        }
    };
    landed(project, vec![], vec![op])
}

pub(crate) fn edit_view(upsert: Vec<ViewElement>, remove: Vec<i32>) -> ModelOperation {
    ModelOperation::EditView {
        index: 0,
        upsert,
        remove,
    }
}

/// Where what an arrow can end at is drawn.
pub(crate) fn place(view: &StockFlow, uid: i32) -> Option<(f64, f64)> {
    match view.elements.iter().find(|e| e.get_uid() == uid)? {
        ViewElement::Aux(e) => Some((e.x, e.y)),
        ViewElement::Stock(e) => Some((e.x, e.y)),
        ViewElement::Flow(e) => Some((e.x, e.y)),
        ViewElement::Alias(e) => Some((e.x, e.y)),
        ViewElement::Module(e) => Some((e.x, e.y)),
        _ => None,
    }
}

pub(crate) fn arrow(view: &StockFlow, from_uid: i32, to_uid: i32) -> ViewElement {
    let last = view.elements.iter().map(ViewElement::get_uid).max();
    ViewElement::Link(view_element::Link {
        uid: last.unwrap_or(0) + 1,
        from_uid,
        to_uid,
        shape: view_element::LinkShape::Arc(33.0),
        polarity: None,
    })
}

/// `project` with operations landed; None when they are refused. Where they say
/// which variables there are, the model's diagram, if it has one, is brought in
/// line as an agent's edit brings it (`edit_model`).
pub(crate) fn landed(
    project: &Project,
    project_ops: Vec<ProjectOperation>,
    ops: Vec<ModelOperation>,
) -> Option<Project> {
    let mut edited = project.clone();
    let name = project.default_model_name().to_string();
    let on_model = ModelPatch {
        name: name.clone(),
        ops,
    };
    let patch = ProjectPatch {
        project_ops,
        models: vec![on_model.clone()],
    };
    apply_patch(&mut edited, patch).ok()?;
    let to_draw = on_model.ops.iter().any(|op| {
        matches!(
            op,
            ModelOperation::UpsertAux(_)
                | ModelOperation::UpsertFlow(_)
                | ModelOperation::UpsertStock(_)
                | ModelOperation::DeleteVariable { .. }
                | ModelOperation::RenameVariable { .. }
        )
    });
    if let Some(View::StockFlow(view)) = project.default_model()?.views.first()
        && to_draw
        && !view.elements.is_empty()
    {
        let drawn = simlin_layout::incremental_layout(view, &edited, &name, &on_model).ok()?;
        edited.default_model_mut()?.views[0] = View::StockFlow(drawn);
    }
    Some(edited)
}

/// The lines of `a` that `b` has not, less how far in they are.
pub(crate) fn lines_beyond<'a>(a: &'a str, b: &str) -> Vec<&'a str> {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for line in b.lines() {
        *left.entry(line.trim()).or_default() += 1;
    }
    let mut beyond = Vec::new();
    for line in a.lines().map(str::trim) {
        match left.get_mut(line) {
            Some(n) if *n > 0 => *n -= 1,
            _ => beyond.push(line),
        }
    }
    beyond
}

/// A file without Stella's record of what each variable reads.
fn without_record(text: &str) -> String {
    let end = "</isee:dependencies>";
    match (text.find("<isee:dependencies"), text.find(end)) {
        (Some(start), Some(last)) => text[..start].to_string() + &text[last + end.len()..],
        _ => text.replace("<isee:dependencies/>", ""),
    }
}

/// What of a text another has not, where they differ in one place.
fn differing<'a>(a: &'a str, b: &str) -> &'a str {
    let same = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| -> usize {
        let pairs = std::iter::zip(a, b);
        pairs
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum()
    };
    let start = same(&mut a.chars(), &mut b.chars());
    let (a, b) = (&a[start..], &b[start..]);
    let end = same(&mut a.chars().rev(), &mut b.chars().rev());
    &a[..a.len() - end]
}

fn check_saved(
    text: &str,
    project: &Project,
    edited: &Project,
    saved: &Saved,
    kind: &str,
) -> Result<(), String> {
    if let Some(why) = &saved.written_anew {
        return Err(why.clone());
    }
    let written = |project: &Project| to_xmile(project).expect("the project saves");
    let (was, is) = (written(project), written(&open(&written(edited))));
    if written(&open(&saved.text)) != is {
        return Err("it opens as another model".to_string());
    }

    // Saved again, by the host that made the edit or by one that opens it now, it
    // stays as it is, so a file edited all day does not drift.
    for host in [edited, &open(&saved.text)] {
        if save(&saved.text, host).text != saved.text {
            return Err("saved again without an edit it is another file".to_string());
        }
    }

    if kind == "all of these at once" {
        return Ok(());
    }
    // It changes no more than what is written of the model does.
    let within = |lines: Vec<&str>, of_model: Vec<&str>, what: &str| {
        // What else an edit may touch: the prefix of what is new, a list that was
        // empty, and what Stella says of an equation or a name in places that are not
        // read.
        let beside = [
            "<xmile ",
            "<dimensions",
            "<doc></doc>",
            "<isee:summing/>",
            "<isee:delay_aux/>",
            "<connect2 ",
            "<entity ",
            "<isee:extra_collection_variable ",
        ];
        // A pipe is read by where its stocks are, so it is written anew where one
        // moves or goes, and what is drawn from it with it.
        let is_drawn = |line: &str| {
            let of_drawing = ["<flow ", "<connector ", "<pt "];
            let moves = ["a moved box", "a variable deleted"].contains(&kind);
            moves && of_drawing.iter().any(|b| line.starts_with(b))
        };
        let is_beside = |line: &&&str| {
            line.starts_with('<') && !is_drawn(line) && !beside.iter().any(|b| line.starts_with(b))
        };
        match lines.iter().filter(is_beside).count() {
            n if n <= of_model.len() => Ok(()),
            _ => Err(format!(
                "{what} {lines:#?}, where the model has {of_model:#?}"
            )),
        }
    };
    within(
        lines_beyond(&saved.text, text),
        lines_beyond(&is, &was),
        "it gains",
    )?;
    if !["a variable deleted", "a drawing removed"].contains(&kind) {
        let text = without_record(text);
        within(
            lines_beyond(&text, &saved.text),
            lines_beyond(&was, &is),
            "it loses",
        )?;
    }

    // What sets one text changes that text alone.
    if ["an equation", "units", "notes"].contains(&kind) {
        let lost = differing(text, &saved.text);
        if lost.contains('<') && !lost.contains("isee:") {
            return Err(format!("it loses {lost:?}"));
        }
        // A note may hold what the file escapes otherwise than the writer does.
        let taken_back = kind != "notes" && !lost.contains("isee:");
        if taken_back && save(&saved.text, project).text != text {
            return Err("with the edit taken back it is another file".to_string());
        }
    }
    Ok(())
}

/// Every file that opens, saved without an edit, is the same bytes.
#[test]
fn a_file_that_was_not_edited_is_the_same_bytes() {
    for (path, text) in files() {
        let saved = save(&text, &open(&text));
        assert!(saved.text == text, "{path}");
        assert_eq!(
            (saved.warnings, saved.written_anew),
            (vec![], None),
            "{path}"
        );
    }
}

/// How often each kind of edit is made, to no more than `most` things of a file,
/// and where the save is not as it should be.
fn sweep(files: &[(String, String)], most: usize) -> Vec<(&'static str, usize, Vec<String>)> {
    let of_file = |kind: &str, (path, text): &(String, String)| {
        let project = open(text);
        let of_nth = |nth| {
            let edited = edited(&project, kind, nth)?;
            let saved = save(text, &edited);
            let checked = check_saved(text, &project, &edited, &saved, kind);
            Some(checked.map_err(|why| format!("{path}, {nth}: {why}")))
        };
        (0..most).map_while(of_nth).collect::<Vec<_>>()
    };
    let of_kind = |kind: &&'static str| {
        let results = files.par_iter().flat_map(|file| of_file(kind, file));
        let results: Vec<Result<(), String>> = results.collect();
        let made = results.len();
        (
            *kind,
            made,
            results.into_iter().filter_map(Result::err).collect(),
        )
    };
    KINDS.iter().map(of_kind).collect()
}

#[test]
#[ignore = "edits and saves every XMILE file of the corpus in every way; run under the gates profile"]
fn any_edit_of_any_file_changes_what_it_edits_and_nothing_else() {
    let mut wrong = Vec::new();
    for (kind, made, of_kind) in sweep(&files(), usize::MAX) {
        println!("{kind}: made {made} times, {} not right", of_kind.len());
        assert!(made > 10, "{kind}: made {made} times");
        wrong.extend(of_kind.into_iter().map(|why| format!("{kind}: {why}")));
    }
    let n = wrong.len();
    assert!(n == 0, "{n} are not right:\n{}", wrong.join("\n"));
}

/// A few small files of every kind there is: Stella's own with modules, arrays,
/// tables and an interface page, its draft format, and others' tools'.
const FEW: &[&str] = &[
    "test/ai-information/WithModulesAndArrays.stmx",
    "test/test-models/samples/arrays/non-a2a/non-a2a-gf.stmx",
    "test/test-models/samples/teacup/teacup_legacy.stmx",
    "test/test-models/samples/SIR/SIR.stmx",
    "test/cross_element_ltm/cross_element.stmx",
    "test/logistic_growth_ltm/logistic_growth.stmx",
    "test/test-models/tests/lookups_inline/test_lookups_inline.xmile",
    "test/test-models/tests/non_negative_all/test_non_negative_all1.xmile",
];

#[test]
fn an_edit_of_a_file_changes_what_it_edits_and_nothing_else() {
    let mut files = files();
    files.retain(|(path, _)| FEW.contains(&&path[..]));
    assert_eq!(files.len(), FEW.len());
    for (kind, made, wrong) in sweep(&files, 1) {
        assert!(made > 0, "{kind} is made to none of the files");
        assert_eq!(wrong, Vec::<String>::new(), "{kind}");
    }
}

/// A file as Stella writes one, with this before its model and among its
/// variables.
fn file(before: &str, variables: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0" xmlns:isee="http://iseesystems.com/XMILE">
	<header>
		<vendor>isee systems, inc.</vendor>
		<product version="1.9.4" lang="en">Stella Professional</product>
	</header>
	<sim_specs method="RK4" time_units="Months">
		<start>1</start>
		<stop>13</stop>
		<dt reciprocal="true">4</dt>
	</sim_specs>
{before}	<model>
		<variables>
{variables}		</variables>
	</model>
</xmile>
"#
    )
}

pub(crate) fn set(ident: &str, equation: &str) -> ModelOperation {
    ModelOperation::SetEquation {
        ident: ident.to_string(),
        equation: equation.to_string(),
    }
}

pub(crate) fn constant(name: &str, equation: &str) -> Aux {
    Aux {
        ident: name.to_string(),
        equation: Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        ai_state: None,
        uid: None,
        compat: Compat::default(),
    }
}

pub(crate) fn flow(name: &str, equation: &str) -> Flow {
    Flow {
        ident: name.to_string(),
        equation: Equation::Scalar(equation.to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        ai_state: None,
        uid: None,
        compat: Compat::default(),
    }
}

pub(crate) fn rename(from: &str, to: &str) -> ModelOperation {
    ModelOperation::RenameVariable {
        from: from.to_string(),
        to: to.to_string(),
    }
}

pub(crate) fn delete(ident: &str) -> ModelOperation {
    ModelOperation::DeleteVariable {
        ident: ident.to_string(),
    }
}

/// Saves an edit into `text`, which must be done in its place, and says what is
/// said of it.
fn save_edit(text: &str, op: ModelOperation) -> (String, Vec<String>) {
    let edited = landed(&open(text), vec![], vec![op]).expect("the edit lands");
    let saved = save(text, &edited);
    assert_eq!(saved.written_anew, None, "{text}");
    let said = saved.warnings.into_iter().map(|w| w.message);
    (saved.text, said.collect())
}

/// However a file is written, an equation is put where the other stood and the
/// rest stays: how `a` is written, and what the edit makes of it.
#[test]
fn a_file_keeps_the_way_it_is_written() {
    const PLAIN: &str = r#"<aux name="a"><eqn>1</eqn></aux>"#;
    const EDITED: &str = r#"<aux name="a"><eqn>"b" &lt; 2</eqn></aux>"#;
    let of = |aux: &str| file("", &format!("\t\t\t{aux}\n"));
    let mut rows: Vec<(String, String)> = [
        (
            r#"<aux name='a' ><doc>it&apos;s &#x61;</doc><eqn>1</eqn ></aux >"#,
            r#"<aux name='a' ><doc>it&apos;s &#x61;</doc><eqn>"b" &lt; 2</eqn ></aux >"#,
        ),
        (
            r#"<aux name="a"><eqn><![CDATA[1 > 2]]></eqn></aux>"#,
            r#"<aux name="a"><eqn><![CDATA["b" < 2]]></eqn></aux>"#,
        ),
        (
            r#"<!-- a --><aux name="a"><!-- <b> --><eqn>1<!-- > c --></eqn></aux>"#,
            r#"<!-- a --><aux name="a"><!-- <b> --><eqn>"b" &lt; 2<!-- > c --></eqn></aux>"#,
        ),
        (
            r#"<aux name="a"><eqn/><isee:x y='<>'/></aux>"#,
            r#"<aux name="a"><eqn>"b" &lt; 2</eqn><isee:x y='<>'/></aux>"#,
        ),
        (
            // The space around an equation is the equation's.
            "<aux name=\"a\"><eqn>\n  \"b\" &lt; 2\n</eqn></aux>",
            "<aux name=\"a\"><eqn>\"b\" &lt; 2</eqn></aux>",
        ),
        (
            r#"<aux name="a"><isee:range min="1"/></aux>"#,
            "<aux name=\"a\"><isee:range min=\"1\"/><eqn>\"b\" &lt; 2</eqn></aux>",
        ),
        (
            r#"<aux name="a" isee:x="" />"#,
            "<aux name=\"a\" isee:x=\"\">\n\t\t\t\t<eqn>\"b\" &lt; 2</eqn>\n\t\t\t</aux>",
        ),
    ]
    .map(|(aux, edited)| (of(aux), of(edited)))
    .into();
    let doctype = "<!DOCTYPE xmile [ <!ENTITY e \"<x>\"> ]>\n<?go on?>\n<!-- <xmile> -->\n<xmile ";
    let ways: [&dyn Fn(String) -> String; 6] = [
        &|text| text.replace("<model>", "<model name=\"main\">"),
        &|text| format!("\u{feff}{text}"),
        &|text| text.replace('\n', "\r\n"),
        &|text| text.replace(['\n', '\t'], ""),
        &|text| text.replace("<xmile ", doctype),
        &|text| {
            let text = text.replace('<', "<x:").replace("<x:/", "</x:");
            text.replace("<x:?", "<?").replace("xmlns=", "xmlns:x=")
        },
    ];
    rows.extend(ways.iter().map(|way| (way(of(PLAIN)), way(of(EDITED)))));
    for (text, expected) in rows {
        let (saved, said) = save_edit(&text, set("a", "\"b\" < 2"));
        assert_eq!(saved, expected);
        assert_eq!(said, Vec::<String>::new());
    }

    // An equation that is taken away takes nothing with it.
    let ranged = |inside: &str| {
        of(&format!(
            "<aux name='a'>{inside}<isee:range min='0'/></aux>"
        ))
    };
    let text = ranged("<eqn>1</eqn>");
    assert_eq!(save_edit(&text, set("a", "")).0, ranged(""));
    // What a name holds is escaped for the quotes it is between.
    let text = of("<aux name='a'><eqn>1</eqn></aux><aux name=\"b\"><eqn>a</eqn></aux>");
    let (saved, _) = save_edit(&text, rename("a", "it's"));
    let renamed = text.replace("name='a'", "name='it&apos;s'");
    assert_eq!(saved, renamed.replace("<eqn>a<", "<eqn>\"it's\"<"));

    // What is new has the prefix that the file's own elements have, and one that
    // the file does not declare is declared once.
    let plain = file("", "").replace(" xmlns:isee=\"http://iseesystems.com/XMILE\"", "");
    let text = ways[5](plain);
    let from_data = Compat {
        data_source: Some(DataSource {
            kind: DataSourceKind::Constants,
            file: "a.csv".to_string(),
            tab_or_delimiter: ",".to_string(),
            row_or_col: "B2".to_string(),
            cell: String::new(),
        }),
        ..Compat::default()
    };
    let two = ["c", "d"].map(|name| {
        let mut new = constant(name, "1");
        new.compat = from_data.clone();
        ModelOperation::UpsertAux(new)
    });
    let edited = landed(&open(&text), vec![], two.into()).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(saved.written_anew, None);
    assert_eq!(saved.text.matches("<x:aux name=").count(), 2);
    assert_eq!(saved.text.matches("<x:eqn>").count(), 2);
    assert_eq!(saved.text.matches(" xmlns:simlin=").count(), 1);
    assert!(!saved.text.contains("<aux"), "{}", saved.text);
}

/// What is new is written as the file writes: as far in, in the letters it gives a
/// dimension, with the line ends it has.
#[test]
fn what_is_new_is_written_as_the_file_writes() {
    let dimensions = r#"	<dimensions>
		<dim name="Region">
			<elem name="North"/>
			<elem name="South"/>
		</dim>
	</dimensions>
"#;
    let old = r#"			<aux name="b">
				<eqn>1</eqn>
			</aux>
"#;
    let new = r#"			<aux name="c\nd">
				<dimensions>
					<dim name="Region"/>
				</dimensions>
				<element subscript="North">
					<eqn>b &gt; 1</eqn>
				</element>
				<eqn>b</eqn>
			</aux>
"#;
    let op = ModelOperation::UpsertAux(Aux {
        ident: "c\\nd".to_string(),
        equation: Equation::Arrayed(
            vec!["region".to_string()],
            vec![("north".to_string(), "b > 1".to_string(), None, None)],
            Some("b".to_string()),
            true,
        ),
        documentation: String::new(),
        units: None,
        gf: None,
        ai_state: None,
        uid: None,
        compat: Compat::default(),
    });
    let ways: [&dyn Fn(String) -> String; 3] =
        [&|text| text, &|text| text.replace('\n', "\r\n"), &|text| {
            text.replace(['\n', '\t'], "")
        }];
    // Which the header lists already.
    let listed =
        "\t\t<options>\n\t\t\t<uses_arrays maximum_dimensions=\"1\"/>\n\t\t</options>\n\t</header>";
    let file = |variables: &str| file(dimensions, variables).replace("\t</header>", listed);
    for way in ways {
        let text = way(file(old));
        let expected = way(file(&format!("{old}{new}")));
        assert_eq!(save_edit(&text, op.clone()).0, expected);
    }
}

/// A Stella model with pages of controls, on which one sets the baseline contact
/// rate and a graph shows who is infected.
fn with_pages() -> String {
    std::fs::read_to_string("../../test/conveyors/covid19_severity.stmx").expect("the file reads")
}

/// What a page shows of a variable, and what Stella says of it, follow it to its
/// new name.
#[test]
fn a_renamed_variable_is_renamed_where_only_stella_reads() {
    let text = with_pages();
    let slider = r#"<entity name="baseline_contact_rate"/>"#;
    let sliders = text.matches(slider).count();
    assert!(sliders > 0);
    let (saved, said) = save_edit(&text, rename("baseline contact rate", "Contacts\\na day"));
    let renamed = r#"<entity name="Contacts_a_day"/>"#;
    assert_eq!(saved.matches(renamed).count(), sliders);
    assert!(!saved.contains(slider));
    assert_eq!(said, Vec::<String>::new());

    // One that is an array, by its elements.
    let (saved, _) = save_edit(&text, rename("active by condition for display", "shown"));
    assert!(text.contains(r#"<entity name="active_by_condition_for_display[*]"/>"#));
    assert!(saved.contains(r#"<entity name="shown[*]"/>"#));
    assert!(!saved.contains("active_by_condition_for_display"));

    // And as the run's length, by the name it is displayed by.
    let (saved, _) = save_edit(&text, rename("Sim Duration", "Seconds shown"));
    assert!(text.contains(r#" isee:sim_duration="Sim Duration""#));
    assert!(saved.contains(r#" isee:sim_duration="Seconds shown""#));
}

/// The box that an edit renames is the one the file has, with all it says of it.
#[test]
fn a_renamed_variable_keeps_what_only_the_file_knows_of_it() {
    let text = file(
        "",
        r#"			<aux name="a" isee:color="red">
				<eqn>1</eqn>
				<isee:range min="0" max="9"/>
			</aux>
			<aux name="b">
				<eqn>a + 1</eqn>
			</aux>
"#,
    );
    // Nothing is drawn, so what reads it says who it was.
    let renamed = |text: &str| {
        text.replace("name=\"a\"", "name=\"c\"")
            .replace("a + 1", "c + 1")
    };
    assert_eq!(save_edit(&text, rename("a", "c")).0, renamed(&text));

    // Or else where it is drawn does, though a variable that takes the place of
    // another there is not the other.
    let unread = text.replace("a + 1", "2");
    let drawn = r#"		<views>
			<view>
				<aux x="9" y="9" name="a"/>
			</view>
		</views>
	</model>
"#;
    let text = unread.replace("\t</model>\n", drawn);
    let named = |x: f64| {
        ViewElement::Aux(view_element::Aux {
            name: "c".to_string(),
            uid: 9,
            x,
            y: 9.0,
            label_side: view_element::LabelSide::Bottom,
            compat: None,
        })
    };
    for (equation, x, is_it) in [("1", 9.0, true), ("7", 9.0, false), ("1", 50.0, false)] {
        // The box makes the variable, as a person draws one.
        let ops = vec![edit_view(vec![named(x)], vec![1]), set("c", equation)];
        let project = landed(&open(&text), vec![], ops).unwrap();
        assert!(project.models[0].get_variable("a").is_none());
        let saved = save(&text, &project);
        assert_eq!(saved.written_anew, None);
        assert_eq!(saved.text.contains("isee:range"), is_it, "{equation} {x}");
    }
}

/// A variable that equations read where they read another was renamed when they
/// agree on it. One that two have taken the place of was not, and one that has
/// taken the place of two is neither.
#[test]
fn equations_agree_on_a_rename() {
    let text = |b: &str, d: &str| {
        let one = |(name, mark, equation): (&str, &str, &str)| {
            format!("\t\t\t<aux name=\"{name}\"{mark}><eqn>{equation}</eqn></aux>\n")
        };
        let (a, z) = (("a", " isee:x=\"1\"", "1"), ("z", " isee:x=\"2\"", "2"));
        file("", &[a, z, ("b", "", b), ("d", "", d)].map(one).concat())
    };
    let new = |name: &str| ModelOperation::UpsertAux(constant(name, "7"));
    let as_flow = |name: &str| ModelOperation::UpsertFlow(flow(name, "7"));
    let rows = [
        (("a + 1", "a + 2"), ("c + 1", "c + 2"), new("c"), true),
        (("a + 1", "a + 2"), ("c + 1", "e + 2"), new("c"), false),
        (("a + z", "z"), ("c + c", "c"), new("c"), false),
        // One of another kind is another.
        (("a + 1", "a + 2"), ("c + 1", "c + 2"), as_flow("c"), false),
    ];
    for (was, is, new_c, is_it) in rows {
        let text = text(was.0, was.1);
        let ops = vec![delete("a"), delete("z"), new_c, new("e")];
        let ops = [ops, vec![set("b", is.0), set("d", is.1)]].concat();
        let saved = save(&text, &landed(&open(&text), vec![], ops).unwrap());
        assert_eq!(saved.written_anew, None);
        assert_eq!(saved.text.contains("isee:x"), is_it, "{was:?} {is:?}");
    }
}

/// Nothing but its value says that a new variable is an old one renamed, and many
/// have one value.
#[test]
fn a_new_variable_of_the_same_value_is_another() {
    let page = "\t\t<views>\n\t\t\t<view type=\"interface\">\n\t\t\t\t<slider><entity name=\"tax_rate\"/></slider>\n\t\t\t</view>\n\t\t</views>\n\t</model>\n";
    let of = |variable: &str| file("", variable).replace("\t</model>\n", page);
    let text = of("\t\t\t<aux name=\"tax rate\"><eqn>0</eqn><isee:range max=\"9\"/></aux>\n");
    let new = ModelOperation::UpsertAux(constant("initial population", "0"));
    let edited = landed(&open(&text), vec![], vec![delete("tax rate"), new]).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(
        without_views(&saved.text),
        without_views(&of(
            "\t\t\t<aux name=\"initial population\">\n\t\t\t\t<eqn>0</eqn>\n\t\t\t</aux>\n"
        ))
    );
    assert!(saved.text.contains("<entity name=\"tax_rate\"/>"));
    let left = "the model has no 'tax_rate' any more, and 1 slider in the file still names it";
    let said: Vec<String> = saved.warnings.into_iter().map(|w| w.message).collect();
    assert_eq!(said, [left]);
}

/// The text of a file before what it draws.
fn without_views(text: &str) -> &str {
    text.split("<views>").next().unwrap_or(text)
}

/// A variable of another kind is the one it was, and so is its drawing: all that is
/// not of the kind stays.
#[test]
fn a_variable_that_becomes_another_kind_keeps_the_rest() {
    let of = |tag: &str, eqn: &str, more: &str| {
        let own = format!(
            "\t\t\t<{tag} name=\"a\" isee:x=\"1\">\n\t\t\t\t<eqn>{eqn}</eqn>\n{more}\t\t\t\t<isee:range max=\"9\"/>\n\t\t\t</{tag}>\n"
        );
        file("", &(own + "\t\t\t<aux name=\"b\"><eqn>a</eqn></aux>\n"))
    };
    let as_flow = |eqn: &str| ModelOperation::UpsertFlow(flow("a", eqn));
    let as_aux = |eqn: &str| ModelOperation::UpsertAux(constant("a", eqn));
    let sum = "\t\t\t\t<isee:summing/>\n";
    let zero = "\t\t\t\t<non_negative/>\n";
    for (text, op, expected) in [
        (of("aux", "1", ""), as_flow("1"), of("flow", "1", "")),
        (of("aux", "1", sum), as_flow("1"), of("flow", "1", "")),
        (of("flow", "1", zero), as_aux("2"), of("aux", "2", "")),
        (of("stock", "1", zero), as_flow("b"), of("flow", "b", "")),
    ] {
        assert_eq!(save_edit(&text, op).0, expected);
    }

    // One that is a single tag has its new name at both its ends.
    let text = file("", "\t\t\t<aux name=\"a\" isee:x=\"1\"/>\n");
    let (saved, _) = save_edit(&text, as_flow("1"));
    let opened = "\t\t\t<flow name=\"a\" isee:x=\"1\">\n\t\t\t\t<eqn>1</eqn>\n\t\t\t</flow>\n";
    assert_eq!(saved, file("", opened));

    // Drawn, it keeps its colour.
    let text = with_pages();
    let was = "<aux color=\"red\" x=\"437.675\" y=\"169.143\" name=\"baseline contact\\nrate\"/>";
    let text = text.replacen(&was.replace(" color=\"red\"", ""), was, 1);
    assert!(text.contains(was));
    let (saved, _) = save_edit(
        &text,
        ModelOperation::UpsertFlow(flow("baseline contact\\nrate", "1")),
    );
    let drawn = saved
        .lines()
        .find(|line| line.contains("name=\"baseline contact\\nrate\"") && line.contains("x="));
    let drawn = drawn.expect("it is drawn").trim();
    assert!(drawn.starts_with("<flow color=\"red\" x="), "{drawn}");
    assert!(!saved.contains(was));
}

/// A view that is given a name is the one it was.
#[test]
fn a_view_that_is_named_keeps_its_style() {
    let text = with_pages();
    let project = open(&text);
    let View::StockFlow(mut view) = project.models[0].views[0].clone();
    view.name = Some("Whole model".to_string());
    let view = View::StockFlow(view);
    let (saved, _) = save_edit(&text, ModelOperation::UpsertView { index: 0, view });
    let is_changed = |(was, is): &(&str, &str)| was != is;
    let changed: Vec<(&str, &str)> = text.lines().zip(saved.lines()).filter(is_changed).collect();
    let [(was, is)] = changed[..] else {
        panic!("{changed:#?}");
    };
    assert_eq!(is, was.replace(">", " name=\"Whole model\">"));
    assert_eq!(saved.lines().count(), text.lines().count());
}

/// A page can hold an element that is called a model and is none.
#[test]
fn a_rename_is_followed_after_a_model_that_is_none() {
    let path = "../../test/conveyors/sir_social_distancing_mixnot.stmx";
    let text = std::fs::read_to_string(path).unwrap();
    let submodel = "\t<model name=\"Not_Mixing\">\n";
    let shown = format!("{submodel}\t\t<isee:x><model name=\"Top-Level\"/></isee:x>\n");
    assert_eq!(text.matches(submodel).count(), 1);
    let text = text.replace(submodel, &shown);
    let mut project = open(&text);
    let model = ModelPatch {
        name: "Not_Mixing".to_string(),
        ops: vec![rename("susceptible", "healthy")],
    };
    let patch = ProjectPatch {
        project_ops: vec![],
        models: vec![model],
    };
    apply_patch(&mut project, patch).unwrap();
    let saved = save(&text, &project).text;
    let own = |text: &str, name: &str| text.matches(&format!("<entity name=\"{name}\"/>")).count();
    let others = own(&text, "susceptible") - own(&saved, "susceptible");
    assert_eq!((others, own(&saved, "healthy")), (1, 1));
}

/// "If a file makes use of any of the following functionality, it MUST be listed
/// under the <options> tag" (XMILE 1.0 section 2.2.1), or where Stella lists it.
#[test]
fn a_file_lists_what_it_comes_to_use() {
    let variable = "\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n";
    let stella = "\t\t<smile version=\"1.0\" namespace=\"std, isee\"";
    let with =
        |listed: &str| file("", variable).replace("\t</header>", &format!("{listed}\n\t</header>"));
    let dimension = |name: &str| {
        let elements = vec!["one".to_string(), "two".to_string()];
        ProjectOperation::UpsertDimension(Dimension::named(name.to_string(), elements))
    };
    let of = |names: &[&str]| ModelOperation::SetDimensions {
        ident: "a".to_string(),
        dimensions: names.iter().map(|name| name.to_string()).collect(),
        keep: None,
    };
    let header = |text: &str| text.split("</header>").next().unwrap().to_string();
    let empty = "\t\t<options namespace=\"std\"/>";
    let listed = |inside: &str| format!("\t\t<options namespace=\"std\">\n{inside}\t\t</options>");
    for (was, one, two) in [
        (
            format!("{stella}/>"),
            format!("{stella} uses_arrays=\"1\"/>"),
            format!("{stella} uses_arrays=\"2\"/>"),
        ),
        (
            empty.to_string(),
            listed("\t\t\t<uses_arrays maximum_dimensions=\"1\"/>\n"),
            listed("\t\t\t<uses_arrays maximum_dimensions=\"2\"/>\n"),
        ),
    ] {
        let text = with(&was);
        let project = open(&text);
        let dimensions = vec![dimension("d"), dimension("e")];
        let edited = landed(&project, dimensions, vec![of(&["d"])]).unwrap();
        let saved = save(&text, &edited);
        assert_eq!(header(&saved.text), header(&with(&one)));
        let again = landed(&edited, vec![], vec![of(&["d", "e"])]).unwrap();
        let saved = save(&saved.text, &again);
        assert_eq!(header(&saved.text), header(&with(&two)));
    }

    // Any other model is a submodel, and a stock can be a conveyor.
    let text = with(&format!("{stella}/>"));
    let mut project = open(&text);
    let mut other = project.models[0].clone();
    other.name = "other".to_string();
    project.models.push(other);
    let saved = save(&text, &project).text;
    let expected = with(&format!("{stella} uses_submodels=\"\"/>"));
    assert_eq!(header(&saved), header(&expected));

    // Stella lists no macro (`test/conveyors/depreciate.stmx`).
    let macros = "\t<macro name=\"twice\"><parm>x</parm><eqn>x * 2</eqn></macro>\n";
    let saved = save(&text, &open(&file(macros, variable))).text;
    assert!(saved.contains("<macro name=\"twice\">"));
    assert_eq!(header(&saved), header(&text));
}

/// Older files of Stella say what each variable reads, which an edit of an
/// equation makes false.
#[test]
fn a_record_of_what_equations_read_goes_with_them() {
    let of = |eqn: &str, record: &str| {
        let variables = format!("\t\t\t<aux name=\"a\"><eqn>{eqn}</eqn></aux>\n{record}");
        file("", &variables)
    };
    let record =
        "\t\t\t<isee:dependencies>\n\t\t\t\t<var name=\"a\"/>\n\t\t\t</isee:dependencies>\n";
    let text = of("1", record);
    assert_eq!(save_edit(&text, set("a", "2")).0, of("2", ""));
    let notes = ModelOperation::SetNotes {
        ident: "a".to_string(),
        notes: "one".to_string(),
    };
    let noted = text.replace("</eqn>", "</eqn><doc>one</doc>");
    assert_eq!(save_edit(&text, notes).0, noted);
}

/// Several edits that are saved at once each land in their place.
#[test]
fn edits_that_are_saved_together_each_land() {
    let all = |edits: &[(&str, &str)], text: &str| {
        edits.iter().fold(text.to_string(), |text, (was, is)| {
            assert_eq!(text.matches(was).count(), 1, "{was}");
            text.replace(was, is)
        })
    };
    let variables = r#"			<stock name="level">
				<doc>What is there</doc>
				<eqn>100</eqn>
				<inflow>filling</inflow>
				<outflow>use</outflow>
				<isee:range min="0" max="9"/>
			</stock>
			<flow name="filling" isee:x="1">
				<eqn>rate</eqn>
			</flow>
			<flow name="use">
				<eqn>level / 5</eqn>
				<units>l/s</units>
			</flow>
			<aux name="rate"><eqn>2</eqn></aux>
			<aux name="left over"><eqn>level</eqn></aux>
"#;
    let text = file("", variables);
    let mut specs = open(&text).sim_specs.clone();
    (specs.time_units, specs.stop) = (None, 20.0);
    let ops = vec![
        rename("level", "Water"),
        set("filling", "rate * 2"),
        ModelOperation::SetUnits {
            ident: "use".to_string(),
            units: None,
        },
        delete("left over"),
        ModelOperation::UpsertAux(constant("zeal", "Water + 1")),
    ];
    let project_ops = vec![ProjectOperation::SetSimSpecs(specs)];
    let edited = landed(&open(&text), project_ops, ops).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(saved.written_anew, None);
    let expected = all(
        &[
            (" time_units=\"Months\"", ""),
            ("<stop>13</stop>", "<stop>20</stop>"),
            ("<stock name=\"level\">", "<stock name=\"Water\">"),
            ("<eqn>rate</eqn>", "<eqn>rate * 2</eqn>"),
            (
                "<eqn>level / 5</eqn>\n\t\t\t\t<units>l/s</units>",
                "<eqn>water / 5</eqn>",
            ),
            ("\t\t\t<aux name=\"left over\"><eqn>level</eqn></aux>\n", ""),
            // After the one before it by name.
            (
                "\t\t\t</stock>\n",
                "\t\t\t</stock>\n\t\t\t<aux name=\"zeal\">\n\t\t\t\t<eqn>Water + 1</eqn>\n\t\t\t</aux>\n",
            ),
        ],
        &text,
    );
    assert_eq!(saved.text, expected);

    // In a large file, with its pages.
    let text = with_pages();
    let ops = vec![
        rename("baseline contact rate", "Encounters"),
        set("tested_adjustment", "0.25"),
        ModelOperation::SetNotes {
            ident: "global_change_duration".to_string(),
            notes: "In days".to_string(),
        },
    ];
    let edited = landed(&open(&text), vec![], ops).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(saved.written_anew, None);
    // By name on the pages and in the arrows, and as the patch writes it in what
    // reads it.
    let expected = text
        .replace("name=\"baseline contact\\nrate\"", "name=\"Encounters\"")
        .replace("<from>baseline_contact_rate<", "<from>Encounters<")
        .replace(
            "<entity name=\"baseline_contact_rate\"/>",
            "<entity name=\"Encounters\"/>",
        )
        .replace("baseline_contact_rate", "encounters");
    let expected = all(
        &[
            (
                "<aux name=\"tested\\nadjustment\">\n\t\t\t\t<eqn>0.005</eqn>",
                "<aux name=\"tested\\nadjustment\">\n\t\t\t\t<eqn>0.25</eqn>",
            ),
            (
                "duration\">\n\t\t\t\t<eqn>14</eqn>",
                "duration\">\n\t\t\t\t<eqn>14</eqn>\n\t\t\t\t<doc>In days</doc>",
            ),
        ],
        &expected,
    );
    let differ = lines_beyond(&saved.text, &expected);
    assert!(saved.text == expected, "{differ:#?}");
}

/// The points of a table that is edited have between them what they had.
#[test]
fn a_table_keeps_what_the_file_has_between_its_points() {
    let table = |points: &str| {
        let points = points.replace(',', ";");
        let table =
            format!("<xscale min=\"0\" max=\"2\"/>\n\t\t\t\t\t<ypts sep=\";\">{points}</ypts>");
        let table = format!("<eqn>1</eqn>\n\t\t\t\t<gf>\n\t\t\t\t\t{table}\n\t\t\t\t</gf>");
        let aux = format!("\t\t\t<aux name=\"a\">\n\t\t\t\t{table}\n\t\t\t</aux>\n");
        file("", &aux)
    };
    let text = table("3,4,5");
    let project = open(&text);
    let read = project.models[0].get_variable("a").unwrap();
    let mut lookup = read.graphical_function().unwrap().clone();
    assert_eq!(lookup.y_points, [3.0, 4.0, 5.0]);
    lookup.y_points[1] = 4.5;
    let edit = ModelOperation::SetLookup {
        ident: "a".to_string(),
        element: None,
        lookup: Some(lookup),
    };
    assert_eq!(save_edit(&text, edit), (table("3,4.5,5"), vec![]));
}

/// A page names a variable of a module by its path, whose every part follows.
#[test]
fn a_path_on_a_page_follows_a_rename_in_each_model() {
    let path = "../../test/conveyors/sir_social_distancing_mixnot.stmx";
    let text = std::fs::read_to_string(path).unwrap();
    let shows = |text: &str, name: &str| text.contains(&format!("<entity name=\"{name}\"/>"));
    assert!(shows(&text, "Not_Mixing.Infected"));

    let (saved, said) = save_edit(&text, rename("Not Mixing", "Apart"));
    assert!(shows(&saved, "Apart.Infected") && !shows(&saved, "Not_Mixing.Infected"));
    assert_eq!(said, Vec::<String>::new());

    let project = open(&text);
    // One of another model that is drawn in its place is another.
    let View::StockFlow(view) = &project.models[0].views[0];
    let is_it = |e: &&ViewElement| {
        e.get_name()
            .is_some_and(|n| canonicalize(n) == "not_mixing")
    };
    let Some(ViewElement::Module(old)) = view.elements.iter().find(is_it) else {
        panic!("it is a module");
    };
    let mut new = old.clone();
    (new.name, new.uid) = ("Other".to_string(), 9_999);
    let Some(Variable::Module(mut module)) = project.models[0].get_variable("not_mixing").cloned()
    else {
        panic!("it is a module");
    };
    (module.ident, module.model_name) = ("other".to_string(), "perfect_mixing".to_string());
    module.references.clear();
    let ops = vec![
        edit_view(vec![ViewElement::Module(new)], vec![old.uid]),
        ModelOperation::UpsertModule(module),
    ];
    let saved = save(&text, &landed(&project, vec![], ops).unwrap());
    assert!(shows(&saved.text, "Not_Mixing.Infected") && !shows(&saved.text, "Other.Infected"));

    let edit = |op: ModelOperation| {
        let mut edited = project.clone();
        let model = ModelPatch {
            name: "Not_Mixing".to_string(),
            ops: vec![op],
        };
        let patch = ProjectPatch {
            project_ops: vec![],
            models: vec![model],
        };
        apply_patch(&mut edited, patch).unwrap();
        save(&text, &edited)
    };
    let saved = edit(rename("Infected", "Ill (now)"));
    assert!(
        shows(&saved.text, "Not_Mixing.&quot;Ill_(now)&quot;"),
        "{}",
        saved.text
    );
    assert_eq!(saved.warnings, []);
    let said = edit(delete("Infected")).warnings;
    let said: Vec<String> = said.into_iter().map(|w| w.message).collect();
    // One on the module's own page, and one on the root model's.
    let left = "the model has no 'infected' any more, and 2 graphs and tables in the file still \
                name it";
    assert_eq!(said, [left]);
}

/// A file is Stella's to order: a page before the drawing of the model, and what
/// is not read inside a variable.
#[test]
fn an_edit_finds_its_place_among_what_is_not_read() {
    let page = "\t\t\t<view type=\"interface\">\n\t\t\t\t<slider x=\"1\"/>\n\t\t\t</view>\n";
    let views = |x: u32| {
        let drawn =
            format!("\t\t\t<view>\n\t\t\t\t<aux x=\"{x}\" y=\"9\" name=\"a\"/>\n\t\t\t</view>\n");
        let views = format!("\t\t<views>\n{page}{drawn}\t\t</views>\n\t</model>\n");
        let aux = "\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n";
        file("", aux).replace("\t</model>\n", &views)
    };
    let text = views(10);
    let View::StockFlow(view) = &open(&text).models[0].views[0];
    let ViewElement::Aux(mut a) = view.elements[0].clone() else {
        panic!("it is an auxiliary");
    };
    a.x = 70.0;
    let (saved, _) = save_edit(&text, edit_view(vec![ViewElement::Aux(a)], vec![]));
    assert_eq!(saved, views(70));

    // A name that is renamed inside a variable that goes, goes with it.
    let own =
        "\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n\t\t\t<aux name=\"d\"><eqn>a</eqn></aux>\n";
    let shown = "\t\t\t<aux name=\"b\"><eqn>a</eqn><isee:x><entity name=\"a\"/></isee:x></aux>\n";
    let text = file("", &format!("{own}{shown}"));
    let ops = vec![rename("a", "c"), delete("b")];
    let saved = save(&text, &landed(&open(&text), vec![], ops).unwrap());
    let own = own.replace("\"a\"", "\"c\"").replace("<eqn>a<", "<eqn>c<");
    assert_eq!(saved.text, file("", &own));
}

/// ISEE's AI information is signed for the model, so an edit makes it false, and
/// the save says so.
#[test]
fn a_signature_that_an_edit_makes_false_is_told_of() {
    let path = "../../test/ai-information/WithModulesAndArrays.stmx";
    let text = std::fs::read_to_string(path).unwrap();
    let project = open(&text);
    assert_eq!(save(&text, &project).warnings, []);
    let ops = vec![ModelOperation::UpsertAux(constant("one more", "1"))];
    let said = save(&text, &landed(&project, vec![], ops).unwrap()).warnings;
    let signed = "the file's AI information is signed for the model as it was before this edit";
    assert_eq!(
        said.into_iter().map(|w| w.message).collect::<Vec<_>>(),
        [signed]
    );
}

/// The names a deleted variable leaves behind are told of. A group's list of its
/// variables says nothing else, so there it goes.
#[test]
fn what_still_names_a_deleted_variable_is_told() {
    let text = with_pages();
    let (saved, said) = save_edit(&text, delete("baseline contact rate"));
    assert!(saved.contains(r#"<entity name="baseline_contact_rate"/>"#));
    assert_eq!(
        said,
        [
            "the model has no 'baseline_contact_rate' any more, and 2 sliders in the file still \
             name it"
        ]
    );

    // So is an element, which can be one of several dimensions'.
    let rename = ProjectOperation::RenameElement {
        dimension: "severity".to_string(),
        from: "asymptomatic".to_string(),
        to: "unnoticed".to_string(),
    };
    let edited = landed(&open(&text), vec![rename], vec![]).unwrap();
    let said: Vec<String> = save(&text, &edited)
        .warnings
        .into_iter()
        .map(|w| w.message)
        .collect();
    assert_eq!(
        said,
        ["the model has no 'asymptomatic' any more, and 1 pie input in the file still names it"]
    );

    let path = "../../test/land_model/land_model.stmx";
    let text = std::fs::read_to_string(path).unwrap();
    let member = r#"<entity name="training_enrollment"/>"#;
    assert_eq!(text.matches(member).count(), 1);
    let (saved, said) = save_edit(&text, delete("training_enrollment"));
    assert!(!saved.contains(member));
    assert_eq!(said, Vec::<String>::new());
}

/// Stella gives the corner of a box that it gives a size, and the writer its
/// middle. The box keeps its size and moves by as much as it was moved.
#[test]
fn a_moved_box_keeps_the_size_the_file_gives_it() {
    let text = with_pages();
    let was = r#"<stock x="990.38" y="333.5" width="45" height="35" name="recovered"/>"#;
    assert!(text.contains(was));
    let project = open(&text);
    let View::StockFlow(view) = &project.models[0].views[0];
    let is_it = |e: &&ViewElement| e.get_name() == Some("recovered");
    let ViewElement::Stock(mut stock) = view.elements.iter().find(is_it).unwrap().clone() else {
        panic!("it is a stock");
    };
    (stock.x, stock.y) = (stock.x + 7.25, stock.y - 100.1);
    let (saved, _) = save_edit(&text, edit_view(vec![ViewElement::Stock(stock)], vec![]));
    let is = r#"<stock x="997.63" y="233.4" width="45" height="35" name="recovered"/>"#;
    assert!(saved.contains(is) && !saved.contains(was));
    // With it move the ends of the pipes that fill it.
    let new = lines_beyond(&saved, &text);
    let is_of_it = |line: &&str| line.starts_with("<stock ") || line.starts_with("<pt ");
    assert!(new.iter().all(is_of_it), "{new:#?}");

    // So does one of any other kind. What moves with it is the angle of a straight
    // arrow.
    let modules = std::fs::read_to_string("../../test/modules2/modules2.xmile").unwrap();
    for (text, before, corner, rest, size) in [
        (
            &text,
            "<aux label_side=\"bottom\"",
            116.98,
            "y=\"712.549\"",
            18.0,
        ),
        (
            &text,
            "<alias font_style=\"italic\" uid=\"45\"",
            136.071,
            "y=\"1051.79\"",
            45.0,
        ),
        (&text, "<flow", 689.318, "y=\"1014.57\"", 18.0),
        (&modules, "<module", 698.75, "y=\"266.5\"", 79.0),
    ] {
        let line = |x: f64| format!("{before} x=\"{x}\" {rest} width=\"{size}\"");
        assert!(text.contains(&line(corner)), "{}", line(corner));
        let project = open(text);
        let View::StockFlow(view) = &project.models[0].views[0];
        let middle = corner + size / 2.0;
        let moved = view.elements.iter().find_map(|e| {
            let mut e = e.clone();
            let x = match &mut e {
                ViewElement::Aux(e) => &mut e.x,
                ViewElement::Alias(e) => &mut e.x,
                ViewElement::Flow(e) => &mut e.x,
                ViewElement::Module(e) => &mut e.x,
                _ => return None,
            };
            (*x == middle).then(|| *x += 7.25)?;
            Some(e)
        });
        let op = edit_view(vec![moved.expect("the box is read")], vec![]);
        let (saved, _) = save_edit(text, op);
        let new = lines_beyond(&saved, text);
        let is = line(middle + 7.25 - size / 2.0);
        assert!(
            new.iter().any(|line| line.starts_with(&is)),
            "{is}: {new:#?}"
        );
        let others = new.iter().filter(|line| !line.starts_with(&is));
        assert!(
            others.clone().all(|line| line.starts_with("<connector ")),
            "{new:#?}"
        );
    }

    // No corner has the middle at exactly this place, by the last digit of it.
    let (x, y) = (0.1, 0.7);
    assert!(x - 22.5 + 22.5 != x && y - 17.5 + 17.5 != y);
    let ViewElement::Stock(mut stock) = view.elements.iter().find(is_it).unwrap().clone() else {
        panic!("it is a stock");
    };
    (stock.x, stock.y) = (x, y);
    let (saved, _) = save_edit(&text, edit_view(vec![ViewElement::Stock(stock)], vec![]));
    let new = lines_beyond(&saved, &text);
    assert!(new.iter().all(is_of_it), "{new:#?}");
}

/// Two drawings of one variable, and arrows from each: the file numbers them its
/// own way, which is the only name an arrow has for one.
#[test]
fn a_ghost_keeps_the_files_number() {
    let view = |inside: &str| {
        let views = format!("\t\t<views>\n\t\t\t<view>\n{inside}\t\t\t</view>\n\t\t</views>\n");
        let model = file(
            "",
            "\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n\t\t\t<aux name=\"b\"><eqn>a</eqn></aux>\n",
        );
        model.replace("\t</model>\n", &format!("{views}\t</model>\n"))
    };
    let boxes = r#"				<aux x="10" y="10" name="a"/>
				<aux x="100" y="10" name="b"/>
"#;
    let ghost = |uid: u32, x: u32, more: &str| {
        format!(
            "\t\t\t\t<alias uid=\"{uid}\" x=\"{x}\" y=\"50\"{more}>\n\t\t\t\t\t<of>a</of>\n\t\t\t\t</alias>\n"
        )
    };
    let arrow_from = |uid: u32, more: &str| {
        format!(
            "\t\t\t\t<connector{more} angle=\"12\">\n\t\t\t\t\t<from>\n\t\t\t\t\t\t<alias uid=\"{uid}\"/>\n\
             \t\t\t\t\t</from>\n\t\t\t\t\t<to>b</to>\n\t\t\t\t</connector>\n"
        )
    };
    let first = ghost(3, 20, " color=\"red\"") + &arrow_from(3, " uid=\"4\"");
    let second = ghost(7, 60, "") + &arrow_from(7, " uid=\"9\" color=\"blue\"");
    let text = view(&format!("{boxes}{first}{second}"));
    let project = open(&text);
    let View::StockFlow(drawn) = &project.models[0].views[0];
    let uids: Vec<i32> = drawn.elements.iter().map(ViewElement::get_uid).collect();
    let [a, b, ghost_1, arrow_1, _, _] = uids[..] else {
        panic!("{uids:?}");
    };

    // The first one goes, with its arrow; the other is still the file's.
    let (saved, _) = save_edit(&text, edit_view(vec![], vec![ghost_1, arrow_1]));
    assert_eq!(saved, view(&format!("{boxes}{second}")));

    // A third takes a number that nothing in the file has, and so does its arrow.
    let third = ViewElement::Alias(view_element::Alias {
        uid: 50,
        alias_of_uid: a,
        x: 80.0,
        y: 50.0,
        label_side: view_element::LabelSide::Bottom,
        compat: None,
    });
    let from_third = ViewElement::Link(view_element::Link {
        uid: 51,
        from_uid: 50,
        to_uid: b,
        shape: view_element::LinkShape::Arc(-12.0),
        polarity: None,
    });
    let (saved, _) = save_edit(&text, edit_view(vec![third, from_third], vec![]));
    let third = r#"				<alias x="80" y="50" uid="1" label_side="bottom">
					<of>a</of>
				</alias>
"#;
    let from_third = arrow_from(1, "");
    assert_eq!(
        saved,
        view(&format!("{boxes}{first}{second}{third}{from_third}"))
    );
}

/// The parser reads either end of a line as one, so a note is written with the
/// file's.
#[test]
fn a_note_has_the_files_line_ends() {
    let with = |note: &str| {
        let aux = format!("\t\t\t<aux name=\"a\"><doc>{note}</doc><eqn>1</eqn></aux>\n");
        file("", &aux).replace('\n', "\r\n")
    };
    let notes = ModelOperation::SetNotes {
        ident: "a".to_string(),
        notes: "p\nq".to_string(),
    };
    assert_eq!(save_edit(&with("x\ny"), notes).0, with("p\nq"));
}

/// Stella writes each input of a module twice, and both follow an edit.
#[test]
fn an_input_of_a_module_is_edited_where_it_is_said_twice() {
    let path = "../../test/conveyors/sir_social_distancing_mixnot.stmx";
    let text = std::fs::read_to_string(path).unwrap();
    let was = [
        r#"<connect to="Not_Mixing.contact_rate" from=".contact_rate_not"/>"#,
        r#"<connect2 to="Not_Mixing.contact_rate" from="contact_rate_not"/>"#,
    ];
    assert!(was.iter().all(|line| text.contains(line)));
    let (saved, _) = save_edit(&text, rename("contact_rate_not", "of one"));
    for line in [
        r#"<connect to="Not_Mixing.contact_rate" from=".of_one"/>"#,
        r#"<connect2 to="Not_Mixing.contact_rate" from="of_one"/>"#,
    ] {
        assert!(saved.contains(line), "{line}");
    }
    assert!(!saved.contains("contact_rate_not"));

    // An input that another variable gives is the same input.
    let project = open(&text);
    let read = project.models[0].get_variable("not_mixing").unwrap();
    let Variable::Module(mut module) = read.clone() else {
        panic!("it is a module");
    };
    let from = |module: &mut Module, from: &str, to: &str| {
        let mut inputs = module.references.iter_mut();
        let is_it = |input: &&mut ModuleReference| input.src == from;
        inputs.find(is_it).expect("an input").src = to.to_string();
    };
    from(&mut module, "\u{b7}contact_rate_not", "\u{b7}infectivity");
    let (saved, _) = save_edit(&text, ModelOperation::UpsertModule(module));
    let is = was.map(|line| line.replace("contact_rate_not", "infectivity"));
    let expected = text.replacen(was[0], &is[0], 1).replacen(was[1], &is[1], 1);
    assert_eq!(saved, expected);

    let (saved, _) = save_edit(&text, delete("contact_rate_not"));
    assert!(was.iter().all(|line| !saved.contains(line)));
    let inputs = |text: &str, tag: &str| text.matches(tag).count();
    assert_eq!(inputs(&saved, "<connect "), inputs(&saved, "<connect2 "));
}

/// Stella marks a variable that is the sum of what is drawn into it, or a delay.
/// It stays so under other names, and not under another equation.
#[test]
fn a_mark_of_what_an_equation_was_goes_with_it() {
    let sum = |equation: &str, mark: &str| {
        let sum = format!("<aux name=\"s\"><eqn>{equation}</eqn>{mark}</aux>");
        file(
            "",
            &format!("\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n\t\t\t{sum}\n"),
        )
    };
    for mark in ["<isee:summing/>", "<isee:delay_aux/>"] {
        let text = sum("a + 1", mark);
        let (saved, _) = save_edit(&text, set("s", "a * 2"));
        assert_eq!(saved, sum("a * 2", ""));
        let (saved, _) = save_edit(&text, rename("a", "c"));
        assert_eq!(
            saved,
            sum("c + 1", mark).replace("name=\"a\"", "name=\"c\"")
        );
    }
}

/// A day's work on one file: a host that opened it once makes every kind of edit,
/// each saved into what the last left. Each lands, and the file is never written
/// anew.
#[test]
fn a_file_edited_all_day_does_not_drift() {
    let path = "../../test/test-models/tests/delays2/delays.xmile";
    let text = std::fs::read_to_string(path).unwrap();
    let (mut project, mut now) = (open(&text), text.clone());
    for kind in KINDS.iter().chain(KINDS) {
        let Some(next) = edited(&project, kind, 0) else {
            continue;
        };
        let saved = save(&now, &next);
        assert_eq!(saved.written_anew, None, "{kind}");
        let written = |project: &Project| to_xmile(project).unwrap();
        let alone = open(&written(&next));
        assert!(written(&open(&saved.text)) == written(&alone), "{kind}");
        (project, now) = (next, saved.text);
    }
    // All that only Stella reads of its pages is there, under the names of now.
    let shown = |text: &str| ["<entity ", "<plot ", "<graph "].map(|tag| text.matches(tag).count());
    assert!(shown(&text).iter().all(|n| *n > 3), "{:?}", shown(&text));
    assert_eq!(shown(&now), shown(&text));
}

/// Where the edit cannot be made in the file, the project is written alone, and
/// the save says so and what that leaves out.
#[test]
fn a_file_that_is_written_anew_is_said_to_be() {
    let project = open(&with_pages());
    let alone = to_xmile(&project).unwrap();
    for (text, why) in [
        ("", "what it held is not a model that Simlin reads"),
        ("<svg/>", "what it held is not a model that Simlin reads"),
        ("not XML <", "what it held is not a model that Simlin reads"),
    ] {
        let saved = save(text, &project);
        assert_eq!(saved.text, alone);
        let expected = format!("the file was written anew, because {why}");
        assert_eq!(saved.written_anew, Some(expected));
    }

    // An arrow can name a ghost by its number alone, and the file gives it none.
    let view = r#"		<views>
			<view>
				<aux x="10" y="10" name="a"/>
				<alias x="20" y="50"><of>a</of></alias>
				<text_box x="1" y="1">What a is</text_box>
			</view>
		</views>
"#;
    let model = file("", "\t\t\t<aux name=\"a\"><eqn>1</eqn></aux>\n");
    let text = model.replace("\t</model>\n", &format!("{view}\t</model>\n"));
    let project = open(&text);
    let View::StockFlow(drawn) = &project.models[0].views[0];
    let uids: Vec<i32> = drawn.elements.iter().map(ViewElement::get_uid).collect();
    let op = edit_view(vec![arrow(drawn, uids[1], uids[0])], vec![]);
    let edited = landed(&project, vec![], vec![op]).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(saved.text, to_xmile(&edited).unwrap());
    assert_eq!(
        saved.written_anew.as_deref(),
        Some(
            "the file was written anew, because the edit could not be made in it as it stood; \
             1 text box in this file is not kept"
        )
    );

    // A macro of one expression is written as a variable, and beside that the old
    // expression would be another tool's.
    let macros = "\t<macro name=\"twice\"><parm>x</parm><eqn>x * 2</eqn></macro>\n";
    let text = file(macros, "\t\t\t<aux name=\"a\"><eqn>twice(4)</eqn></aux>\n");
    let mut project = open(&text);
    let patch = ProjectPatch {
        project_ops: vec![],
        models: vec![ModelPatch {
            name: "twice".to_string(),
            ops: vec![set("twice", "x + x")],
        }],
    };
    apply_patch(&mut project, patch).unwrap();
    let saved = save(&text, &project);
    assert!(saved.written_anew.is_some() && saved.text == to_xmile(&project).unwrap());
    // The rest of such a file is edited as any is.
    assert_eq!(
        save_edit(&text, set("a", "twice(5)")).0,
        text.replace("(4)", "(5)")
    );
}

/// Whatever a file holds, a save into it ends, and soon: thousands of
/// variables, and what is not read nested as deep and repeated as often.
#[test]
fn a_save_into_a_large_file_takes_time_that_grows_with_it() {
    const MANY: usize = 5_000;
    let several = |one: &dyn Fn(usize) -> String| (0..MANY).map(one).collect::<String>();
    let variables = several(&|n| format!("<aux name=\"v {n}\"><eqn>v_{}</eqn></aux>", n / 2));
    let deep = "<b>".repeat(MANY) + &"</b>".repeat(MANY);
    let entities = several(&|n| format!("<entity name=\"v_{n}\">")) + &"</entity>".repeat(MANY);
    let same = "<isee:c x='1'/>".repeat(MANY);
    let text = file(
        "",
        &format!("{variables}<isee:a>{deep}{entities}</isee:a>{same}"),
    );
    let project = open(&text);
    let edited = landed(&project, vec![], vec![rename("v 7", "seven")]).unwrap();
    let saved = save(&text, &edited);
    assert_eq!(saved.written_anew, None);
    let expected = text.replace("<aux name=\"v 7\">", "<aux name=\"seven\">");
    let expected = expected.replace("<eqn>v_7<", "<eqn>seven<");
    assert!(saved.text == expected.replace("<entity name=\"v_7\">", "<entity name=\"seven\">"));
}
