// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Loops, links and groups as a person reads them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use super::Ready;
use super::choose::{self, Found};
use super::conveyors::Unscored;
use super::edges::{Budget, Edges, Node, Of, collapse};
use super::links::{By, How};
use super::score::{self, Saved, Scores};
use super::search::{Ask, Search};
use super::settled::{self, Seen};
use super::split::Role;
use crate::finding::Finding;
use crate::ir::{ArrayFunction, Op, VarId};
use crate::run::{History, Run};
use simlin_base::dimensions::NONE;
use simlin_base::function::Function;
use simlin_base::names::Map;

/// A sign over a run.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Sign {
    Plus,
    /// Both, and plus for 99 parts of 100 or more.
    MostlyPlus,
    MostlyMinus,
    Minus,
    /// Both, neither by so much.
    Mixed,
    /// It never acted.
    None,
}

impl Sign {
    /// The sign of two things together: none that is known where they are of
    /// different ones, and what never acted is not counted.
    fn with(self, other: Sign) -> Sign {
        use Sign::*;
        match (self, other) {
            (None, one) | (one, None) => one,
            (a, b) if a == b => a,
            (Plus | MostlyPlus, Plus | MostlyPlus) => MostlyPlus,
            (Minus | MostlyMinus, Minus | MostlyMinus) => MostlyMinus,
            _ => Mixed,
        }
    }
}

/// One variable on a loop.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    /// Its name, with its element (`population[north]`).
    pub name: String,
    pub stock: bool,
    /// The functions on the way to the next, such as `smth1` or `sum`.
    pub via: Vec<String>,
    /// The sign of the link to the next over the run, each row counted by how
    /// much the loop mattered then.
    pub sign: Sign,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Loop {
    pub chain: Vec<Step>,
    /// Its group in [`Loops::groups`], which its shares are shares of, and its
    /// family in [`Loops::families`].
    pub group: usize,
    pub family: usize,
    pub sign: Sign,
    /// How much of what it did was of one sign, from 0 to 1.
    pub confidence: f64,
    /// Its score at each row, and that over the sum of every loop's of its
    /// group.
    pub score: Vec<f64>,
    pub share: Vec<f64>,
    /// The mean of its share's size over the rows at which its group acts.
    pub mean: f64,
    /// Whether any other loop is in its group; alone, its share is one whatever
    /// it does.
    pub competes: bool,
    /// What it goes by that there is no rule for ([`super::conveyors`]): nothing for a
    /// loop that has a score. One that has none is never among those of a run, and is
    /// one of the structure.
    pub unscored: Vec<Unscored>,
}

/// Loops through the same variables by the same ways, whatever the elements:
/// what there is to say of an array of a thousand elements that each have the
/// same loop. A loop that touches no array is a family by itself.
#[derive(Clone, PartialEq, Debug)]
pub struct Family {
    /// What tells it from every other loop of the model: the same in every run
    /// and in the structure of one compiled model.
    pub id: u64,
    /// The variables around it, without their elements. One that it passes at
    /// several elements is there as often.
    pub chain: Vec<Step>,
    /// The groups it is in, in [`Loops::groups`]: one, where the elements feed
    /// each other, or as many as go their own way.
    pub groups: Vec<usize>,
    /// How many loops it is, and which of [`Loops::loops`] are of it.
    pub loops: usize,
    pub told: Vec<usize>,
    pub sign: Sign,
    pub confidence: f64,
    /// The part of its group's activity that all of them together are, which
    /// over the families of a group adds up to one. In several groups it is the
    /// mean over those that act. And its mean over the run.
    pub share: Vec<f64>,
    pub mean: f64,
    /// Their scores together, which in several groups is the mean too.
    pub score: Vec<f64>,
    /// As [`Loop::unscored`].
    pub unscored: Vec<Unscored>,
}

/// Variables that all feed each other, whose loops compete.
#[derive(Clone, PartialEq, Debug)]
pub struct Group {
    /// What tells it from every other group of the model, as a family's does.
    pub id: u32,
    pub stocks: Vec<String>,
    /// How many loops of it ever acted.
    pub loops: usize,
    /// Whether elements of an array meet in a total here, and then no loop is
    /// said to lead ([`Ready::meeting`]).
    pub meets: bool,
    /// Whether some loop of it has no score, told or not: shares are then of what the
    /// others did.
    pub leaves_out: bool,
}

/// The loops of a run, or those a model's equations make.
#[derive(Clone, PartialEq, Debug)]
pub struct Loops {
    /// Whether these are the loops of the structure: signs are then those that the
    /// equations settle, by the values of the run if there is one,
    /// [`Sign::Mixed`] where they settle none, and there are no scores and no
    /// shares.
    pub structure: bool,
    /// The time of each row that the run saved, which scores and shares are at, or
    /// would be were these the loops of the run.
    pub times: Vec<f64>,
    /// The first of those rows was scored, and every so many after it, where to
    /// score each would be too much. The others have what the last one before them
    /// that was scored has.
    pub every: usize,
    /// The most important first; of the structure, the shortest.
    pub loops: Vec<Loop>,
    /// The same by family.
    pub families: Vec<Family>,
    pub groups: Vec<Group>,
    /// How many loops ever acted, and how many of those were worth telling: at
    /// some row a thousandth of what went on in their group.
    pub found: usize,
    pub worth: usize,
    /// How many families were worth telling, of which at most two hundred are
    /// told, with their loops as far as there is room: nothing where they were not
    /// all seen, or too many to add up.
    pub lines: Option<usize>,
    /// `false` where there were too many loops to see all: these are then of the
    /// strongest at each row, as far as they were found by following the
    /// strongest links there, and shares are of those that were seen.
    pub complete: bool,
    /// What the loops that have no score go by, told or not.
    pub unscored: Vec<Unscored>,
}

impl Loops {
    /// The first few families of those that are wanted, with the loops of those alone.
    pub fn some(mut self, is_wanted: impl Fn(&Family) -> bool, most: usize) -> Loops {
        self.families.retain(is_wanted);
        self.families.truncate(most);
        let mut loops = Vec::new();
        for (i, family) in self.families.iter_mut().enumerate() {
            for l in &mut family.told {
                let mut one = self.loops[*l].clone();
                one.family = i;
                *l = loops.len();
                loops.push(one);
            }
        }
        self.loops = loops;
        self
    }
}

/// A search for loops, to be gone on with until it is done, or to stop at any
/// point.
pub struct LoopSearch {
    ready: Ready,
    search: Search,
    saved: Saved,
    structure: bool,
    /// Which steps of loops have no score, where some have none.
    unscored: Option<Kinds<Hop>>,
}

/// A step of a loop: its ends, and the variable that it goes through if nobody sees
/// that.
type Hop = (u32, u32, u32);

/// Things that are to be had by links that have a score, and with each kind of those
/// that have none what is to be had too.
struct Kinds<T> {
    scored: HashSet<T>,
    with: Vec<(Unscored, HashSet<T>)>,
}

impl<T: Eq + Hash> Kinds<T> {
    /// None where every link has a score. `of` has what is to be had by the links that
    /// are scored in some ways.
    fn new(
        links: &super::links::Links,
        of: impl Fn(&dyn Fn(How) -> bool) -> HashSet<T>,
    ) -> Option<Kinds<T>> {
        let is_scored = |how| !matches!(how, How::Unscored(_));
        let kinds = links.unscored().into_iter();
        let with = |by| (by, of(&|how| is_scored(how) || how == How::Unscored(by)));
        let with: Vec<_> = kinds.map(with).collect();
        (!with.is_empty()).then(|| Kinds {
            scored: of(&is_scored),
            with,
        })
    }

    /// What some things go by that has no score.
    fn of(&self, all: impl Iterator<Item = T>) -> Vec<Unscored> {
        let mut by = BTreeSet::new();
        for one in all.filter(|one| !self.scored.contains(one)) {
            let own = self.with.iter().filter(|(_, with)| with.contains(&one));
            let own: Vec<Unscored> = own.map(|(by, _)| *by).collect();
            // What takes several kinds together may go by any.
            let every = || self.with.iter().map(|(by, _)| *by).collect();
            by.extend(if own.is_empty() { every() } else { own });
        }
        by.into_iter().collect()
    }
}

impl LoopSearch {
    /// Begins to look for the loops of a run. One in which no stock moves has
    /// none, whatever the rounding of its numbers says, and is searched by its
    /// structure.
    pub fn of_run(history: &History) -> Result<LoopSearch, Box<Finding>> {
        LoopSearch::of_run_within(history, Ask::default())
    }

    /// The same, to tell every loop that ever acted.
    #[cfg(test)]
    pub(crate) fn of_run_untrimmed(history: &History) -> Result<LoopSearch, Box<Finding>> {
        let ask = Ask {
            most: usize::MAX,
            worth: 0.0,
            ..Ask::default()
        };
        LoopSearch::of_run_within(history, ask)
    }

    pub(crate) fn of_run_within(history: &History, ask: Ask) -> Result<LoopSearch, Box<Finding>> {
        let ready = Ready::new(&history.compiled, false)?;
        let (run, scores) = score::scores(&ready, history, ask.scores)?;
        // A series that is told has every row that was saved.
        let ask = Ask {
            told: ask.told / scores.saved.every,
            ..ask
        };
        if ready.is_still(&run) {
            return LoopSearch::by_structure(ready, history, Some((&run, None)), scores.saved);
        }
        Ok(LoopSearch {
            search: Search::new(ready.edges(&scores), &ready.nodes(), ask),
            ready,
            saved: scores.saved,
            structure: false,
            unscored: None,
        })
    }

    /// Begins to look for the loops that a model's equations make, by the
    /// numbers that a history begins with.
    pub fn of_structure(history: &History) -> Result<LoopSearch, Box<Finding>> {
        let ready = Ready::new(&history.compiled, false)?;
        LoopSearch::by_structure(ready, history, None, Saved::default())
    }

    /// The same, but where the equations settle no sign of a link it is the one that
    /// the link has in the run that the history is of.
    pub fn of_structure_in_run(history: &History) -> Result<LoopSearch, Box<Finding>> {
        let ready = Ready::new(&history.compiled, false)?;
        let (run, scores) = score::scores(&ready, history, Ask::default().scores)?;
        let moved = (!ready.is_still(&run)).then_some(&scores);
        LoopSearch::by_structure(ready, history, Some((&run, moved)), Saved::default())
    }

    fn by_structure(
        ready: Ready,
        history: &History,
        run: Option<Seen>,
        saved: Saved,
    ) -> Result<LoopSearch, Box<Finding>> {
        let nodes = ready.nodes();
        let scores = settled::settled(&ready, &nodes, history, run)?;
        let ask = Ask::of_structure();
        Ok(LoopSearch {
            search: Search::new(ready.edges(&scores), &nodes, ask),
            unscored: Kinds::new(&ready.links, |is_wanted| {
                ready.hops(&scores, &nodes, is_wanted)
            }),
            ready,
            saved,
            structure: true,
        })
    }

    /// Whether it sees every loop there is, as soon as that is known: where it
    /// does not it still goes on, to find the strongest.
    pub fn sees_all(&self) -> Option<bool> {
        let whole = !self.ready.links.cut;
        self.search.sees_all().map(|all| all && whole)
    }

    /// Goes on for about `work`, two million of which is a few milliseconds, and
    /// says whether it is done.
    pub fn advance(&mut self, work: u64) -> bool {
        self.search.advance(work)
    }

    /// Tells what was found, from all of the loops if the search is done and
    /// from those it saw if not. The loops through all of the variables of one
    /// of `kept` and no others are always told, if they ever acted: for those
    /// that a person has named, which a file has by their variables in whatever
    /// order.
    pub fn finish(self, kept: &[Vec<String>]) -> Loops {
        let LoopSearch {
            ready,
            search,
            saved,
            structure,
            unscored,
        } = self;
        let found = search.finish(&ready.variables(kept));
        ready.report(found, saved, structure, unscored.as_ref())
    }
}

impl Ready {
    /// The variables of each loop to keep. One through a variable that the model
    /// does not have is no loop of it.
    fn variables(&self, kept: &[Vec<String>]) -> Vec<Vec<u32>> {
        if kept.is_empty() {
            return Vec::new();
        }
        let flat = self.compiled.flat();
        let written = (0..flat.vars.len() as u32).filter(|&v| flat.vars[v as usize].written);
        let known: HashMap<String, u32> = written.map(|v| (flat.name(VarId(v)), v)).collect();
        let of = |names: &Vec<String>| {
            let all = names.iter().map(|v| known.get(v).copied());
            all.collect::<Option<_>>().unwrap_or_default()
        };
        kept.iter().map(of).collect()
    }

    /// The links that acted, to search for loops.
    fn edges(&self, scores: &Scores) -> Edges {
        self.edges_of(scores, |_| true)
    }

    /// The same of the links that are scored in some ways.
    fn edges_of(&self, scores: &Scores, is_wanted: impl Fn(How) -> bool) -> Edges {
        let mut edges = Edges::new(scores.rows, scores.signs);
        for m in self.links.moves.iter().filter(|m| is_wanted(m.how)) {
            for i in m.links.0..m.links.1 {
                let l = &self.links.links[i as usize];
                if l.from != l.to {
                    let series = scores.series(i as usize).iter().copied();
                    edges.push(l.from, l.to, Of::Link(i), series);
                }
            }
        }
        edges
    }

    /// The steps that every way is made of by the links that are scored in some ways,
    /// given what sign each link has.
    fn hops(
        &self,
        scores: &Scores,
        nodes: &[Node],
        is_wanted: &dyn Fn(How) -> bool,
    ) -> HashSet<Hop> {
        let mut budget = Budget::new(Ask::of_structure().work);
        let edges = self.edges_of(scores, is_wanted);
        let (edges, _) = collapse(edges, nodes, &mut budget);
        (0..edges.len() as u32)
            .map(|e| self.hop(&edges, e))
            .collect()
    }

    fn hop(&self, edges: &Edges, e: u32) -> Hop {
        let e = e as usize;
        let through = match edges.of[e] {
            Of::Through(last) => self.owner[last as usize].0,
            _ => NONE,
        };
        (edges.from[e], edges.to[e], through)
    }

    /// Whether a variable is a node of its own though nobody wrote it: a
    /// reduction in an equation, or a function that gives an array. Without one,
    /// what each reads and what reads it would be linked each to each. An option of a
    /// conveyor is one too, so that a loop through it is not one with those beside it.
    fn is_joint(&self, v: VarId) -> bool {
        let flat = self.compiled.flat();
        let is_array = |x| matches!(flat.exprs.op(x), Op::Array(..));
        let mut equations = flat.equations(flat.var(v).equations).iter();
        matches!(self.roles[v.0 as usize], Role::Reducer(_) | Role::Option(_))
            || equations.any(|e| is_array(e.x)) && !flat.is_inside(v)
    }

    /// What each place is to a search.
    fn nodes(&self) -> Vec<Node> {
        let flat = self.compiled.flat();
        let vars = (0..flat.vars.len() as u32).map(VarId);
        let is_hidden = |v: VarId| !flat.var(v).written && !self.is_joint(v);
        let hidden: Vec<bool> = vars.clone().map(is_hidden).collect();
        let named = |v: VarId| hidden[v.0 as usize] && self.function(v).is_some();
        let named: Vec<bool> = vars.map(named).collect();
        let node = |(place, v): (usize, &VarId)| {
            let var = flat.vars.get(v.0 as usize);
            Node {
                variable: v.0,
                shown: var.is_some_and(|v| v.written),
                hidden: hidden.get(v.0 as usize).is_some_and(|h| *h),
                named: named.get(v.0 as usize).is_some_and(|n| *n),
                stock: self.is_stock(place as u32),
                element: var.is_some_and(|v| v.len > 1),
                group: self.links.group[place],
            }
        };
        self.owner.iter().enumerate().map(node).collect()
    }

    /// The groups in which elements of an array meet in a total:
    /// some reduction there is of more than one element of an array that it
    /// feeds in its turn.
    ///
    /// No loop is said to lead in such a group. Each element's loop back through
    /// the total carries only that element's share of it, so the more elements
    /// there are the less any of them is seen to limit the whole, though
    /// together they do what one undivided variable would: split a population
    /// that grows to a limit into parts, and the loops that limit it seem to
    /// lead later and later, and then never. What to say of an array instead is
    /// open, so this is the one place that decides it.
    fn meeting(&self) -> HashSet<u32> {
        let flat = self.compiled.flat();
        let is_reduction = |v: VarId| {
            let is = |x| matches!(flat.exprs.op(x), Op::Reduce(..) | Op::Select(..));
            flat.equations(flat.var(v).equations)
                .iter()
                .any(|e| is(e.x))
        };
        let group = |p: u32| self.links.group[p as usize];
        let mut first: Map<(u32, u32), u32> = Map::default();
        let meets = |l: &&super::links::Link| {
            group(l.from) == group(l.to) && {
                let (from, to) = (self.owner[l.from as usize], self.owner[l.to as usize]);
                is_reduction(to) && *first.entry((l.to, from.0)).or_insert(l.from) != l.from
            }
        };
        let links = self.links.links.iter().filter(meets);
        links.map(|l| group(l.to)).collect()
    }

    /// The groups that have a loop without a score.
    fn leaving_out(&self) -> HashSet<u32> {
        let moves = self.links.moves.iter();
        let moves = moves.filter(|m| matches!(m.how, How::Unscored(_)));
        let links = moves.flat_map(|m| m.links.0..m.links.1);
        let ends = links.map(|i| self.links.links[i as usize]);
        let group = |place: u32| self.links.group[place as usize];
        let within = ends.filter(|l| group(l.from) == group(l.to));
        within.map(|l| group(l.from)).collect()
    }

    /// Whether no stock on a loop moves by more than the rounding of what flows
    /// through it, and there is one.
    fn is_still(&self, run: &Run) -> bool {
        let range = |p: u32| {
            let least_and_most = (f64::INFINITY, f64::NEG_INFINITY);
            run.series(p)
                .fold(least_and_most, |(low, high), v| (low.min(v), high.max(v)))
        };
        let size = |p: u32| {
            let (low, high) = range(p);
            low.abs().max(high.abs())
        };
        let mut scale: Map<u32, f64> = Map::default();
        let mut stocks = Vec::new();
        for m in &self.links.moves {
            for l in &self.links.links[m.links.0 as usize..m.links.1 as usize] {
                match m.how {
                    How::Sum => *scale.entry(l.to).or_default() += size(l.from),
                    How::Stock | How::Belt if self.is_stock(l.to) => stocks.push(*l),
                    _ => {}
                }
            }
        }
        let is_still = |l: &super::links::Link| {
            let (low, high) = range(l.to);
            let flows = scale.get(&l.from).copied().unwrap_or_default();
            high == low || high - low <= 1e-10 * size(l.to).max(flows).min(f64::MAX)
        };
        !stocks.is_empty() && stocks.iter().all(is_still)
    }

    /// The name of a place: its variable's, and its element.
    fn name(&self, place: u32) -> String {
        let (flat, v) = (self.compiled.flat(), self.owner[place as usize]);
        let element = place - self.compiled.program().slots[v.0 as usize].at;
        flat.name(v) + &flat.subscripts(v, element)
    }

    /// What to call a variable that nobody wrote: the function it is of. A net flow
    /// goes without, and so does what a conveyor has inside.
    fn function(&self, v: VarId) -> Option<String> {
        let flat = self.compiled.flat();
        let var = flat.var(v);
        match (self.roles[v.0 as usize], var.written) {
            (Role::Net | Role::Taken | Role::Part | Role::Kept, _) | (_, true) => return None,
            (Role::Reducer(function), _) => return Some(function.name().into()),
            (Role::Option(option), _) => return Some(option.name().into()),
            (Role::Model, _) => {}
        }
        let called = flat.called(v)?;
        let first = flat.equations(var.equations).first();
        let function = first.and_then(|e| match flat.exprs.op(e.x) {
            Op::Array(function, ..) if var.made && called == "array" => Some(match function {
                ArrayFunction::SortOrder => Function::VectorSortOrder,
                ArrayFunction::Rank => Function::Rank,
                ArrayFunction::ElmMap => Function::VectorElmMap,
                ArrayFunction::AllocateAvailable => Function::AllocateAvailable,
                ArrayFunction::AllocateByPriority => Function::AllocateByPriority,
            }),
            _ if called == "delayed" => Some(Function::Delay),
            _ => None,
        });
        Some(function.map_or(called, |f| f.name().into()))
    }

    fn report(
        &self,
        found: Found,
        saved: Saved,
        structure: bool,
        unscored: Option<&Kinds<Hop>>,
    ) -> Loops {
        let goes_by = |path: &[u32]| {
            unscored.map_or_else(Vec::new, |unscored| {
                let mut single = Vec::new();
                found.edges.unfold(path, &mut single);
                unscored.of(single.iter().map(|&e| self.hop(&found.edges, e)))
            })
        };
        // Of a structure there is nothing to say of any row.
        let whole = |series: &[f64]| {
            if structure {
                Vec::new()
            } else {
                saved.whole(series)
            }
        };
        let meeting = self.meeting();
        let leaving_out = self.leaving_out();
        let mut groups: Vec<Group> = Vec::new();
        let mut known: Map<u32, usize> = Map::default();
        let mut group_of = |g: u32| {
            *known.entry(g).or_insert_with(|| {
                groups.push(Group {
                    id: g,
                    stocks: Vec::new(),
                    loops: found.tallies[g as usize].loops,
                    meets: meeting.contains(&g),
                    leaves_out: leaving_out.contains(&g),
                });
                groups.len() - 1
            })
        };
        let mut names: Map<u32, String> = Map::default();
        let sign = |sides| {
            if structure {
                settled_sign(sides)
            } else {
                sign(sides)
            }
        };
        let tell = |c: &choose::Cycle| {
            let (sign, confidence) = sign(choose::sides(&c.share));
            Loop {
                chain: self.chain(&found.edges, &c.path, &c.share, &mut names),
                group: group_of(c.group),
                family: 0,
                sign,
                confidence,
                score: whole(&c.score),
                share: whole(&c.share),
                mean: c.mean,
                competes: c.competes,
                unscored: goes_by(&c.path),
            }
        };
        let mut loops: Vec<Loop> = found.cycles.iter().map(tell).collect();
        let mut families = Vec::new();
        for (i, f) in found.families.iter().enumerate() {
            let (sign, confidence) = sign(f.sides);
            let mut chain = self.chain(&found.edges, &f.path, &f.share, &mut names);
            let bare = |s: &mut Step| s.name.truncate(s.name.find('[').unwrap_or(s.name.len()));
            chain.iter_mut().for_each(bare);
            turn(&mut chain);
            f.told.iter().for_each(|&l| loops[l].family = i);
            families.push(Family {
                id: f.mark,
                chain,
                groups: f.groups.iter().map(|&g| group_of(g)).collect(),
                loops: f.loops,
                told: f.told.clone(),
                sign,
                confidence,
                share: whole(&f.share),
                mean: f.mean,
                score: whole(&f.score),
                unscored: goes_by(&f.path),
            });
        }
        for place in 0..self.owner.len() as u32 {
            let group = known.get(&self.links.group[place as usize]);
            if let Some(&g) = group.filter(|_| self.is_written(place) && self.is_stock(place)) {
                groups[g].stocks.push(self.name(place));
            }
        }
        groups.iter_mut().for_each(|g| g.stocks.sort());
        Loops {
            structure,
            every: saved.every.max(1),
            times: saved.times,
            loops,
            families,
            groups,
            found: found.found,
            worth: found.worth,
            lines: found.lines.filter(|_| !self.links.cut),
            complete: found.complete && !self.links.cut,
            unscored: self.links.unscored(),
        }
    }

    /// The written variables around a loop, from the least by name.
    fn chain(
        &self,
        edges: &Edges,
        path: &[u32],
        share: &[f64],
        names: &mut Map<u32, String>,
    ) -> Vec<Step> {
        let mut single: Vec<u32> = Vec::new();
        edges.unfold(path, &mut single);
        // A cycle passes a written variable: what is hidden only feeds the
        // equation it is part of.
        let is_written = |&e: &u32| self.is_written(edges.from[e as usize]);
        let first = single.iter().position(is_written);
        single.rotate_left(first.unwrap_or(0));
        let mut chain: Vec<Step> = Vec::new();
        for hop in single.split_inclusive(|&e| self.is_written(edges.to[e as usize])) {
            let between = hop.iter().flat_map(|&e| {
                let through = if let Of::Through(last) = edges.of[e as usize] {
                    Some(last)
                } else {
                    None
                };
                [through, Some(edges.to[e as usize])]
            });
            let mut via: Vec<String> = Vec::new();
            for function in between
                .flatten()
                .filter_map(|p| self.function(self.owner[p as usize]))
            {
                if !via.contains(&function) {
                    via.push(function);
                }
            }
            let from = edges.from[hop[0] as usize];
            chain.push(Step {
                name: names.entry(from).or_insert_with(|| self.name(from)).clone(),
                stock: self.is_stock(from),
                via,
                sign: hop_sign(edges, hop, share),
            });
        }
        turn(&mut chain);
        chain
    }
}

/// Turns a chain to begin at the least of its variables by name.
fn turn(chain: &mut [Step]) {
    let names = |i: usize| {
        let turned = chain[i..].iter().chain(&chain[..i]);
        turned.map(|s| (&s.name, &s.via))
    };
    let least = (0..chain.len()).min_by(|&a, &b| names(a).cmp(names(b)));
    chain.rotate_left(least.unwrap_or(0));
}

/// The sign of the way from one shown variable to the next, each row counted by
/// the loop's share at it.
fn hop_sign(edges: &Edges, hop: &[u32], share: &[f64]) -> Sign {
    // Nearly every link has one sign all along, and then it does not matter how
    // the rows count.
    let one = hop.iter().try_fold(1.0, |sign, &e| {
        let of = edges.series(e).iter();
        let (low, high) = of.fold((0.0f64, 0.0f64), |(low, high), &v| {
            (low.min(v), high.max(v))
        });
        if low < 0.0 && high > 0.0 {
            None
        } else {
            Some(if low < 0.0 { -sign } else { sign })
        }
    });
    if let Some(one) = one {
        return if one > 0.0 { Sign::Plus } else { Sign::Minus };
    }
    let at = |t: usize| {
        hop.iter()
            .map(|&e| edges.series(e)[t].signum())
            .product::<f64>()
    };
    let rows = share.iter().enumerate();
    let weighed: Vec<f64> = rows.map(|(t, s)| at(t) * s.abs()).collect();
    sign(choose::sides(&weighed)).0
}

/// The sign of what had so much of a plus and so much of a minus, and how far it
/// is one sign and not the other (the reference, section 13.7, with Stella's
/// 0.99).
pub(super) fn sign((plus, minus): (f64, f64)) -> (Sign, f64) {
    let confidence = if plus + minus > 0.0 {
        (plus - minus).abs() / (plus + minus)
    } else {
        0.0
    };
    let sign = match (plus > 0.0, minus > 0.0) {
        (true, false) => Sign::Plus,
        (false, true) => Sign::Minus,
        (false, false) => Sign::None,
        _ if confidence < 0.99 => Sign::Mixed,
        _ if plus > minus => Sign::MostlyPlus,
        _ => Sign::MostlyMinus,
    };
    (sign, confidence)
}

/// The sign of what the equations let have a plus, or a minus: none is known of
/// what could have both, however little of the one.
fn settled_sign((plus, minus): (f64, f64)) -> (Sign, f64) {
    match (plus > 0.0, minus > 0.0) {
        (true, false) => (Sign::Plus, 1.0),
        (false, true) => (Sign::Minus, 1.0),
        _ => (Sign::Mixed, 0.0),
    }
}

/// A link between two variables that a person wrote, whatever it goes through
/// on the way.
#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    pub from: String,
    pub to: String,
    /// The sign that the run shows. Of what it did not move it is the one that the
    /// target's equation settles by the values that there were, and without a run
    /// the one that it settles by itself. [`Sign::Mixed`] where there is none of
    /// these, and where elements of an array go different ways.
    pub sign: Sign,
    /// How much of the target's change the source makes at each row, by all the
    /// ways from the one to the other. Of arrays it is what all the elements of
    /// the source make together, on average over the elements of the target that
    /// any variable makes something of.
    pub score: Vec<f64>,
    /// The same over the sum of the sizes of what every variable makes of that
    /// element: the shares of a target add up to one.
    pub share: Vec<f64>,
    /// What it goes by that there is no rule for, if by nothing else: nothing for a link
    /// that has a score. One that has none counts for nothing in the shares of its
    /// target.
    pub unscored: Vec<Unscored>,
}

/// Every link between a model's variables.
#[derive(Clone, PartialEq, Debug)]
pub struct Links {
    /// The time of each row that the run saved, and which of them were scored
    /// ([`Loops::every`]).
    pub times: Vec<f64>,
    pub every: usize,
    pub links: Vec<Link>,
    /// `false` if there were too many to follow.
    pub complete: bool,
}

/// The links of a run in the order of their names. Of one that has taken no step
/// they have signs alone.
pub fn links(history: &History) -> Result<Links, Box<Finding>> {
    links_within(history, Ask::default())
}

pub(crate) fn links_within(history: &History, ask: Ask) -> Result<Links, Box<Finding>> {
    let ready = Ready::new(&history.compiled, true)?;
    let (run, scores) = score::scores(&ready, history, ask.scores)?;
    let run = (history.step > 0).then_some((&run, None));
    let settled = settled::settled(&ready, &ready.nodes(), history, run)?;
    let unscored = Kinds::new(&ready.links, |is_wanted| {
        let (made, _) = ready.made(ready.edges_of(&settled, is_wanted));
        let ends = |(place, made): (u32, Made)| {
            let to = ready.owner[place as usize].0;
            made.into_keys().map(move |from| (from, to))
        };
        made.into_iter().flat_map(ends).collect()
    });
    let goes_by = |ends| unscored.as_ref().map(|all| all.of(std::iter::once(ends)));
    let (settled, followed) = ready.made(ready.edges(&settled));
    let (made, whole) = ready.made(ready.edges(&scores));
    let flat = ready.compiled.flat();
    let mut links: BTreeMap<(u32, u32), Link> = BTreeMap::new();
    for (place, made) in settled {
        let to = ready.owner[place as usize].0;
        for (from, [up, down]) in made {
            let link = links.entry((from, to)).or_insert_with(|| Link {
                from: flat.name(VarId(from)),
                to: flat.name(VarId(to)),
                sign: Sign::None,
                score: vec![0.0; scores.rows],
                share: vec![0.0; scores.rows],
                unscored: goes_by((from, to)).unwrap_or_default(),
            });
            let (sign, _) = settled_sign((up.iter().sum(), down.iter().sum()));
            link.sign = link.sign.with(sign);
        }
    }
    // What all the variables make of each place, and how many places of a variable
    // any makes something of.
    let none = || vec![0.0; scores.rows];
    let number = |v: f64| if v.is_nan() { 0.0 } else { v };
    let mut acting: Map<u32, Vec<f64>> = Map::default();
    let of_place = |(place, made): (u32, Made)| {
        let own = |(from, [up, down]): (u32, [Vec<f64>; 2])| {
            let score = up.iter().zip(&down).map(|(&up, &down)| net(up, down));
            (from, score.collect::<Vec<f64>>())
        };
        let made: Vec<(u32, Vec<f64>)> = made.into_iter().map(own).collect();
        let mut total = none();
        for (_, score) in &made {
            total.iter_mut().zip(score).for_each(|(t, s)| *t += s.abs());
        }
        let to = ready.owner[place as usize].0;
        let acting = acting.entry(to).or_insert_with(none).iter_mut();
        let acts = acting.zip(&total).filter(|(_, t)| **t > 0.0);
        acts.for_each(|(acting, _)| *acting += 1.0);
        (to, made, total)
    };
    let made: Vec<_> = made.into_iter().map(of_place).collect();
    let mut shown: Map<(u32, u32), Sign> = Map::default();
    for (to, made, total) in made {
        let acting = &acting[&to];
        for (from, score) in made {
            let Some(link) = links.get_mut(&(from, to)) else {
                continue;
            };
            let of = score.iter().zip(&total);
            let share: Vec<f64> = of.map(|(s, t)| number(s / t)).collect();
            for (t, s) in score.iter().enumerate().filter(|(_, s)| **s != 0.0) {
                link.score[t] += s / acting[t];
                link.share[t] += share[t] / acting[t];
            }
            // Elements that go different ways are of no one sign, however few.
            let shown = shown.entry((from, to)).or_insert(Sign::None);
            *shown = shown.with(sign(choose::sides(&share)).0);
        }
    }
    for (ends, shown) in shown.into_iter().filter(|s| s.1 != Sign::None) {
        links.get_mut(&ends).expect("it has a score").sign = shown;
    }
    let mut links: Vec<Link> = links.into_values().collect();
    links.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
    let saved = scores.saved;
    for link in &mut links {
        (link.score, link.share) = (saved.whole(&link.score), saved.whole(&link.share));
    }
    Ok(Links {
        every: saved.every,
        times: saved.times,
        links,
        complete: followed && whole && !ready.links.cut,
    })
}

/// What is left of what has a plus and what has a minus. Where they cancel but for
/// rounding that is nothing, or it would be all there is where nothing else acts.
fn net(up: f64, down: f64) -> f64 {
    let net = up - down;
    if net.is_nan() || net.abs() <= 1e-9 * (up + down).min(f64::MAX) {
        0.0
    } else {
        net
    }
}

/// What variables make of one place at each row, by the variable: how much with a
/// plus, and how much with a minus.
type Made = BTreeMap<u32, [Vec<f64>; 2]>;

impl Ready {
    /// What the variables that a person wrote make of each place of the others, all
    /// the elements of one together, and whether every way was followed.
    ///
    /// A variable makes what it does by all the ways there are: read as it is, and
    /// in each total that the equation has. Of the ways through a function the
    /// strongest counts, as in a loop.
    fn made(&self, edges: Edges) -> (Vec<(u32, Made)>, bool) {
        let nodes = self.nodes();
        let mut budget = Budget::new(Ask::default().work);
        let (edges, whole) = collapse(edges, &nodes, &mut budget);
        let into = By::new(nodes.len(), edges.ends().map(|(from, to)| (to, from)));
        let mut totals: Map<u32, Made> = Map::default();
        let shown = (0..nodes.len() as u32).filter(|&p| nodes[p as usize].shown);
        let made = shown.map(|p| (p, made_of(p, &edges, &into, &nodes, &mut totals)));
        (made.filter(|(_, made)| !made.is_empty()).collect(), whole)
    }
}

/// What each variable makes of a place. `totals` has it of the nodes that nobody
/// wrote, which are reductions, once each is known; what one of them adds up is
/// itself part of an equation, so none waits for itself.
fn made_of(
    place: u32,
    edges: &Edges,
    into: &By,
    nodes: &[Node],
    totals: &mut Map<u32, Made>,
) -> Made {
    let mut made = Made::new();
    let mut add = |from: u32, parts: [&mut dyn Iterator<Item = f64>; 2]| {
        let none = || [(); 2].map(|()| vec![0.0; edges.rows]);
        let sums = made.entry(from).or_insert_with(none);
        for (sum, part) in sums.iter_mut().zip(parts) {
            let numbers = sum.iter_mut().zip(part).filter(|(_, v)| !v.is_nan());
            numbers.for_each(|(sum, v)| *sum += v);
        }
    };
    for &e in into.of(place) {
        let (from, score) = (edges.from[e as usize], edges.series(e));
        let node = &nodes[from as usize];
        let (up, down) = (|s: &f64| s.max(0.0), |s: &f64| (-s).max(0.0));
        if from == place {
            continue;
        }
        if node.shown {
            let parts: [&mut dyn Iterator<Item = f64>; 2] =
                [&mut score.iter().map(up), &mut score.iter().map(down)];
            add(node.variable, parts);
            continue;
        }
        if !totals.contains_key(&from) {
            let made = made_of(from, edges, into, nodes, totals);
            totals.insert(from, made);
        }
        for (&variable, [plus, minus]) in &totals[&from] {
            let both = || plus.iter().zip(minus).zip(score);
            let with = both().map(|((p, m), s)| p * up(s) + m * down(s));
            let against = both().map(|((p, m), s)| p * down(s) + m * up(s));
            add(variable, [&mut { with }, &mut { against }]);
        }
    }
    made
}
