// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The edits that bring the sketch of a Vensim file to an edited one ([`edits`]).
//!
//! The file's sketch, the writer's of it, and the writer's of the edited project are
//! compared record by record. A record's number is another in each, so a variable is told
//! by its name and its place, an arrow by the variables it joins, and a flow's valve,
//! pipes and clouds go with its name. A record of the file takes the fields that differ
//! between the writer's two, and one that is only in the file stays. What is new is
//! numbered after the last of its view, since Vensim reads no record whose number is below
//! the one before it (`writer::SketchUidRemap`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Debug;
use std::ops::Range;

use simlin_base::canonicalize;
use simlin_base::datamodel::view_element::LinkShape;

use super::view::elements::{parse_int_field, split_field};
use super::view::processing::{connector_shape, valves_of_flows};
use super::writer::compute_control_point;
use crate::edits::{Edit, paired};

const ARROW: i32 = 1;
const VARIABLE: i32 = 10;
const VALVE: i32 = 11;
/// The field of an arrow that has its points.
const POINTS: usize = 13;

/// One record of a sketch.
struct Record<'a> {
    kind: i32,
    number: i32,
    /// Its kind and its number, and what else it has, the look of a thing and the points
    /// of an arrow each as one field.
    fields: Vec<&'a str>,
    /// Its line, and the line after it where that is its text.
    whole: Range<usize>,
}

impl Record<'_> {
    fn int(&self, field: usize) -> i32 {
        self.fields
            .get(field)
            .map_or(0, |text| parse_int_field(text).0)
    }

    fn place(&self) -> (i32, i32) {
        (self.int(3), self.int(4))
    }

    /// Whether an arrow is a pipe, by how thick it is: those of every file of the corpus
    /// are 22, and no other arrow from a valve is.
    fn is_pipe(&self) -> bool {
        self.kind == ARROW && self.int(7) == 22
    }
}

/// A variable or a ghost that a view draws, by the places of its records.
struct Node {
    label: usize,
    name: String,
    /// That of a flow.
    valve: Option<usize>,
}

/// A pipe of a flow, by the place of its record.
struct Pipe {
    at: usize,
    /// The stock that it ends at, or the valve of a flow that bends there.
    node: Option<usize>,
    /// Or the cloud, by the place of its record.
    cloud: Option<usize>,
}

impl Pipe {
    fn records(&self) -> impl Iterator<Item = usize> {
        [Some(self.at), self.cloud].into_iter().flatten()
    }
}

/// One view of a sketch.
pub(super) struct SketchView<'a> {
    /// The lines of its title and its font.
    head: Vec<&'a str>,
    records: Vec<Record<'a>>,
    nodes: Vec<Node>,
    /// The place of each number's record.
    at: HashMap<i32, usize>,
    /// The node that each number is of, a name's or a valve's.
    node: HashMap<i32, usize>,
    /// Where what is new goes, after the last record.
    end: usize,
}

/// The views of a sketch, as the reader parts them (`view::parse_views`).
pub(super) fn views(text: &str) -> Vec<SketchView<'_>> {
    let mut views: Vec<SketchView<'_>> = Vec::new();
    let mut in_view = false;
    let mut lines = text.split_inclusive('\n');
    while let Some(whole) = lines.next() {
        let Range { start, mut end } = place_in(text, whole);
        let line = whole.trim_end_matches(['\r', '\n']);
        if line.starts_with("///---\\\\\\") {
            break;
        }
        if line.starts_with("V300") || line.starts_with("V364") {
            views.push(SketchView {
                head: Vec::new(),
                records: Vec::new(),
                nodes: Vec::new(),
                at: HashMap::new(),
                node: HashMap::new(),
                end,
            });
            in_view = true;
            continue;
        }
        let Some(view) = views.last_mut().filter(|_| in_view) else {
            continue;
        };
        if line.starts_with(|c: char| c.is_ascii_digit()) {
            let fields = fields(line);
            let (kind, number) = (parse_int_field(line).0, fields.get(1).copied());
            let number = number.map_or(0, |number| parse_int_field(number).0);
            let mut record = Record {
                kind,
                number,
                fields,
                whole: start..end,
            };
            if kind == 12 && record.int(8) & 4 != 0 {
                end += lines.next().map_or(0, str::len);
                record.whole.end = end;
            }
            view.at.insert(number, view.records.len());
            view.records.push(record);
        } else if line.starts_with(['*', '$']) && view.records.is_empty() {
            view.head.push(line);
        } else {
            in_view = false;
            continue;
        }
        view.end = end;
    }
    views.iter_mut().for_each(SketchView::find_nodes);
    views
}

/// The fields of a record: of an arrow all to its points, of anything else all to its
/// look, which is one field more. A record that ends before has no more than it has.
fn fields(line: &str) -> Vec<&str> {
    let most = if line.starts_with("1,") {
        POINTS + 1
    } else {
        10
    };
    let mut fields = Vec::with_capacity(most);
    let mut rest = Some(line);
    while let Some(text) = rest {
        let (field, after) = match fields.len() {
            2 => split_field(text),
            n if n + 1 < most => text.split_once(',').unwrap_or((text, "")),
            _ => (text, ""),
        };
        fields.push(field);
        rest = (field.len() < text.len()).then_some(after);
    }
    fields
}

impl SketchView<'_> {
    fn find_nodes(&mut self) {
        // The name of a flow and its valve each say that they are drawn together, and the
        // reader tells which are. A valve that does not say so is no variable's: 18 of the
        // 385 in the corpus.
        let says_so = |kind| {
            let of_kind = self.records.iter().filter(move |r| r.kind == kind);
            let own = of_kind.filter(|r| r.int(7) & 32 != 0);
            own.map(|r| (r.number, r.int(3), r.int(4)))
        };
        let valves = says_so(VALVE).map(|(number, x, y)| (number, (x, y)));
        let valves = valves_of_flows(says_so(VARIABLE).collect(), valves.collect());
        for (label, record) in self.records.iter().enumerate() {
            if record.kind != VARIABLE {
                continue;
            }
            let valve = valves.get(&record.number).and_then(|n| self.at.get(n));
            let valve = valve.copied();
            for at in [Some(label), valve].into_iter().flatten() {
                self.node.insert(self.records[at].number, self.nodes.len());
            }
            self.nodes.push(Node {
                label,
                name: canonicalize(record.fields.get(2).unwrap_or(&"")).into_owned(),
                valve,
            });
        }
    }

    /// The pipes of a flow, in the order they are written.
    fn pipes(&self, node: &Node) -> Vec<Pipe> {
        let valve = node.valve.map(|at| self.records[at].number);
        let all = self.records.iter().enumerate();
        let own = all.filter(|(_, r)| r.is_pipe() && Some(r.int(2)) == valve);
        let pipe = |(at, record): (usize, &Record<'_>)| {
            let end = record.int(3);
            let node = self.node.get(&end).copied();
            let cloud = self.at.get(&end).copied().filter(|_| node.is_none());
            Pipe { at, node, cloud }
        };
        own.map(pipe).collect()
    }

    /// What the pipes and the clouds of a flow look like, whatever their numbers are, with
    /// `name` for a stock that one ends at.
    fn look<N: Debug>(&self, node: &Node, name: impl Fn(usize) -> N) -> Vec<String> {
        let look = |pipe: Pipe| {
            let cloud = pipe.cloud.map(|at| self.records[at].fields.get(2..));
            let own = &self.records[pipe.at].fields[4..];
            format!("{:?} {cloud:?} {own:?}", pipe.node.map(&name))
        };
        let mut looks: Vec<String> = self.pipes(node).into_iter().map(look).collect();
        looks.sort_unstable();
        looks
    }

    /// Where a node is drawn, and its name: what tells it from all others.
    fn key(&self, node: usize) -> (&str, i32, i32) {
        let node = &self.nodes[node];
        let (x, y) = self.records[node.label].place();
        (&node.name, x, y)
    }

    /// All that the view draws, whatever the numbers and the order of the records are, and
    /// how its arrows are bent if `is_bent`.
    fn drawn(&self, is_bent: bool) -> Vec<String> {
        let node = |node: &Node| {
            let at = [Some(node.label), node.valve].into_iter().flatten();
            let own: Vec<_> = at.map(|at| self.records[at].fields.get(2..)).collect();
            format!("{own:?} {:?}", self.look(node, |n| self.key(n)))
        };
        let arrow = |(at, ends): (usize, [usize; 2])| {
            let ends = ends.map(|node| self.key(node));
            let to = POINTS + usize::from(is_bent);
            format!("{ends:?} {:?}", self.records[at].fields.get(4..to))
        };
        let mut drawn: Vec<String> = self.nodes.iter().map(node).collect();
        drawn.extend(self.arrows(false).into_iter().map(arrow));
        drawn.sort_unstable();
        drawn.extend(self.head.iter().map(|line| line.to_string()));
        drawn
    }

    /// The arrows between what is drawn, by their records' places and their ends.
    fn arrows(&self, are_pipes: bool) -> Vec<(usize, [usize; 2])> {
        let arrow = |(at, record): (usize, &Record<'_>)| {
            let ends = [2, 3].map(|end| self.node.get(&record.int(end)).copied());
            let is_one = record.kind == ARROW && record.is_pipe() == are_pipes;
            if is_one {
                Some((at, [ends[0]?, ends[1]?]))
            } else {
                None
            }
        };
        self.records.iter().enumerate().filter_map(arrow).collect()
    }

    /// Which node of this view each of another's is: the one of its name in its place, or
    /// else of its name.
    fn fellows(&self, of: &SketchView<'_>) -> Vec<Option<usize>> {
        let keys = |view: &SketchView<'_>| {
            let place = |n| {
                let (name, x, y) = view.key(n);
                (name.to_string(), Some((x, y)))
            };
            let name = |n: usize| (view.nodes[n].name.clone(), None);
            let all = 0..view.nodes.len();
            [
                all.clone().map(place).collect::<Vec<_>>(),
                all.map(name).collect(),
            ]
        };
        paired(keys(self), keys(of)).0
    }
}

/// Whether two sketches draw the same, and bend each arrow the same if `is_bent`.
pub(super) fn draws_as(a: &str, b: &str, is_bent: bool) -> bool {
    let drawn = |text| {
        let views = views(text);
        let drawn = views.iter().map(|view| view.drawn(is_bent));
        drawn.collect::<Vec<_>>()
    };
    a == b || drawn(a) == drawn(b)
}

/// The edits of the sketch `text`, whose views are `views`, that are between `was`, the
/// writer's of it, and `is`; None where there is no telling how to make them.
pub(super) fn edits(
    text: &str,
    views: &[SketchView<'_>],
    was: &str,
    is: &str,
) -> Option<Vec<Edit>> {
    let (was, is) = (self::views(was), self::views(is));
    if views.len() != was.len() || views.len() != is.len() {
        return None;
    }
    let mut edits = Vec::new();
    for ((file, was), is) in views.iter().zip(&was).zip(&is) {
        edits.extend(of_view(text, file, was, is)?);
    }
    Some(edits)
}

fn of_view(
    text: &str,
    file: &SketchView<'_>,
    was: &SketchView<'_>,
    is: &SketchView<'_>,
) -> Option<Vec<Edit>> {
    if was.head != is.head {
        return None;
    }
    let in_file: Vec<usize> = file.fellows(was).into_iter().collect::<Option<_>>()?;
    // What is a flow now and was none is another: its valve goes before its name.
    let mut before = was.fellows(is);
    for (node, before) in is.nodes.iter().zip(&mut before) {
        *before = before.filter(|&n| node.valve.is_none() || was.nodes[n].valve.is_some());
    }
    let number = |view: &SketchView<'_>, at: usize| view.records[at].number;
    let mut edits: Vec<Edit> = Vec::new();
    // The records of the file that go, and those of the writer's that are new.
    let (mut gone, mut new) = (HashSet::new(), BTreeSet::new());
    // The numbers in the file: of what has one in the writer's, and of the name of what has
    // no valve any more.
    let (mut numbers, mut names) = (HashMap::new(), HashMap::new());

    // The nodes of the file and of the new sketch as those of the old one.
    let of_was = |own: usize| in_file.iter().position(|&n| n == own).unwrap_or(usize::MAX);
    let known = |n: usize| before[n].unwrap_or(was.nodes.len() + n);
    // Where the file is to have each node, where the writer has it, and whether it moves.
    let mut places: Vec<([(i32, i32); 2], bool)> = Vec::new();
    for (n, node) in is.nodes.iter().enumerate() {
        let place = is.records[node.label].place();
        let Some(at) = before[n] else {
            places.push(([place, place], true));
            new.extend([Some(node.label), node.valve].into_iter().flatten());
            new.extend(is.pipes(node).iter().flat_map(Pipe::records));
            continue;
        };
        let (old, own) = (&was.nodes[at], &file.nodes[in_file[at]]);
        numbers.insert(number(is, node.label), number(file, own.label));
        let [(x, y), (x_was, y_was)] =
            [(file, own.label), (was, old.label)].map(|(view, at)| view.records[at].place());
        let own_place = (x + place.0 - x_was, y + place.1 - y_was);
        places.push(([own_place, place], place != (x_was, y_was)));
        amend(
            &mut edits,
            text,
            [(file, own.label), (was, old.label), (is, node.label)],
        )?;
        // A flow can be drawn as a name alone, where another view has its pipes.
        let (Some(own_valve), Some(old_valve)) = (own.valve, old.valve) else {
            continue;
        };
        if let Some(valve) = node.valve {
            numbers.insert(number(is, valve), number(file, own_valve));
            amend(
                &mut edits,
                text,
                [(file, own_valve), (was, old_valve), (is, valve)],
            )?;
        } else {
            gone.insert(own_valve);
            names.insert(number(file, own_valve), number(file, own.label));
        }
        if was.look(old, |n| n) == is.look(node, known) {
            continue;
        }
        let pipes = [file.pipes(own), was.pipes(old), is.pipes(node)];
        let ends = |of: usize, name: &dyn Fn(usize) -> usize| -> Vec<Option<usize>> {
            pipes[of].iter().map(|pipe| pipe.node.map(name)).collect()
        };
        let ends_were = ends(1, &|n| n);
        if ends(0, &of_was) == ends_were && ends_were == ends(2, &known) {
            let [own, old, now] = pipes
                .each_ref()
                .map(|pipes| pipes.iter().flat_map(Pipe::records).collect::<Vec<_>>());
            for ((own, old), now) in own.into_iter().zip(old).zip(now) {
                amend(&mut edits, text, [(file, own), (was, old), (is, now)])?;
            }
        } else {
            gone.extend(pipes[0].iter().flat_map(Pipe::records));
            new.extend(pipes[2].iter().flat_map(Pipe::records));
        }
    }
    let left = |of: &[Option<usize>], all: usize| -> Vec<usize> {
        (0..all).filter(|n| !of.contains(&Some(*n))).collect()
    };
    for n in left(&before, was.nodes.len()) {
        let own = &file.nodes[in_file[n]];
        gone.extend([Some(own.label), own.valve].into_iter().flatten());
        gone.extend(file.pipes(own).iter().flat_map(Pipe::records));
    }

    // Arrows, by what they join.
    let (were, are) = (was.arrows(false), is.arrows(false));
    // The reader has a pipe of a variable that is no flow in the model as an arrow.
    let arrows = [file.arrows(false), file.arrows(true)].concat();
    let ends = |of: &[(usize, [usize; 2])], name: &dyn Fn(usize) -> usize| -> Vec<[usize; 2]> {
        of.iter().map(|(_, ends)| ends.map(name)).collect()
    };
    let ends_were = ends(&were, &|n| n);
    let own = paired([ends(&arrows, &of_was)], [ends_were.clone()]).0;
    let before = paired([ends_were], [ends(&are, &known)]).0;
    for n in left(&before, were.len()) {
        gone.extend(own[n].map(|own| arrows[own].0));
    }
    let mut points = HashMap::new();
    for ((at, ends), before) in are.iter().zip(before) {
        let now = *is.records[*at].fields.get(POINTS)?;
        let bent = bent(now, ends.map(|n| places[n].0));
        let Some(n) = before else {
            new.insert(*at);
            points.insert(*at, bent);
            continue;
        };
        let (own, old) = (arrows[own[n]?].0, were[n].0);
        amend(&mut edits, text, [(file, own), (was, old), (is, *at)])?;
        // One that is straight has the same point in both of the writer's, wherever it is.
        let moves = ends.iter().any(|&n| places[n].1);
        if moves || *was.records[old].fields.get(POINTS)? != now {
            let field = file.records[own].fields.get(POINTS)?;
            edits.push((place_in(text, field), bent));
        }
    }
    // An arrow that no model keeps, drawn from Time or to a comment, goes with its ends.
    let went: HashSet<i32> = gone.iter().map(|&at| number(file, at)).collect();
    for (at, record) in file
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind == ARROW)
    {
        for (end, field) in record.fields.iter().enumerate().take(4).skip(2) {
            match names.get(&record.int(end)) {
                Some(name) => edits.push((place_in(text, field), name.to_string())),
                None if went.contains(&record.int(end)) => {
                    gone.insert(at);
                }
                None => {}
            }
        }
    }
    edits.retain(|(at, _)| {
        !gone
            .iter()
            .any(|&n| file.records[n].whole.contains(&at.start))
    });
    edits.extend(
        gone.iter()
            .map(|&at| (file.records[at].whole.clone(), String::new())),
    );

    let last = file.records.iter().map(|r| r.number).max().unwrap_or(0);
    numbers.extend(new.iter().map(|&at| number(is, at)).zip(last + 1..));
    let mut lines = String::new();
    for at in new {
        let record = &is.records[at];
        let ends = if record.kind == ARROW { 1..4 } else { 1..2 };
        let mut fields: Vec<String> = record.fields.iter().map(|f| f.to_string()).collect();
        for n in ends {
            fields[n] = numbers.get(&record.int(n))?.to_string();
        }
        if let Some(bent) = points.remove(&at) {
            fields[POINTS] = bent;
        }
        lines.push_str(&(fields.join(",") + "\n"));
    }
    if !lines.is_empty() {
        edits.push((file.end..file.end, lines));
    }
    Some(edits)
}

/// The points of an arrow as the file is to have them. The reader takes the bend of an
/// arrow from where its ends are, and of a flow that is where its name is, which a person
/// can have put elsewhere than the writer does. So `ends` are the places of each in the file
/// and as the writer has them, and `points` are the writer's.
fn bent(points: &str, ends: [[(i32, i32); 2]; 2]) -> String {
    let [own, written] = [0, 1].map(|of| ends.map(|end| end[of]));
    let point = points.strip_prefix("1|(").and_then(|p| p.split_once(','));
    let Some((x, y)) = point.filter(|_| own != written) else {
        return points.to_string();
    };
    let [from, to] = written.map(|(x, y)| (x.into(), y.into()));
    let point = (parse_int_field(x).0, parse_int_field(y).0);
    let (x, y) = match connector_shape(from, to, point) {
        LinkShape::Arc(angle) => compute_control_point(own[0], own[1], angle),
        _ => (0, 0),
    };
    format!("1|({x},{y})|")
}

/// Where a part of `text` is in it.
fn place_in(text: &str, part: &str) -> Range<usize> {
    let start = part.as_ptr() as usize - text.as_ptr() as usize;
    start..start + part.len()
}

/// Makes the fields of a record of the file that the writer's two say otherwise be as the
/// second says, but for the points of an arrow ([`bent`]). A place moves by as much as it
/// was moved: the name of a flow is where the file has it, and the writer puts it where one
/// goes.
fn amend(
    edits: &mut Vec<Edit>,
    text: &str,
    [own, was, is]: [(&SketchView<'_>, usize); 3],
) -> Option<()> {
    let [own, was, is] = [own, was, is].map(|(view, at)| &view.records[at]);
    let is_arrow = own.kind == ARROW;
    let first = if is_arrow { 4 } else { 2 };
    for (n, &now) in is.fields.iter().enumerate().skip(first) {
        let is_bend = is_arrow && n == POINTS && !is.is_pipe();
        if is_bend || *was.fields.get(n)? == now {
            continue;
        }
        let field = *own.fields.get(n)?;
        let new = match !is_arrow && (n == 3 || n == 4) {
            true => (own.int(n) + is.int(n) - was.int(n)).to_string(),
            false => now.to_string(),
        };
        edits.push((place_in(text, field), new));
    }
    Some(())
}
