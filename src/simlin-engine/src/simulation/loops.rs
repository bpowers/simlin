// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The feedback loops of a run and of a model, as the products show them.
//!
//! [`simlin_compiler::loops`] finds and scores loops. What is added here is what
//! a person calls them, and which of them are listed as one:
//!
//! - **Names.** A loop has an id, `r1`, `b2` or `u3`, and with it the name that the
//!   model gives it. The number is the loop's own: the loops of the model's
//!   structure are numbered, and a run's loops have the numbers they have there,
//!   so a number is one loop in every run. The letter is what the loop was in this
//!   run: reinforcing, balancing, or neither for long enough to say. Where a model
//!   has more loops than its structure can list, a run's are numbered by how much
//!   they matter in it, which says nothing of another run, and those of the
//!   structure are `s1`, `s2`, ...
//! - **Lists.** The loops that the elements of an array have alike are one entry
//!   ([`LoopAnalysis::by_family`]), and `r1[north]` is the one of an element. A
//!   caller that wants each element's loop on its own has
//!   [`LoopAnalysis::by_element`], which still gives one entry for the elements
//!   that meet in a total, where none of them is said to lead.
//!
//! A model with a conveyor or a queue has no scores
//! ([`super::runs_on_bytecode`]): its loops are those of its structure that pass
//! none.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::result::Result as Told;
use std::sync::Arc;
use std::time::{Duration, Instant};

use simlin_base::common::{Canonical, Ident, Result};
use simlin_base::results::{Results, TIME_OFF};
use simlin_base::{canonicalize, datamodel};
pub use simlin_compiler::History;
use simlin_compiler::loops::{self as found, Family, Group, LoopSearch, Loops, Sign};

pub use simlin_compiler::loops::{Sign as StepSign, Step};

pub use crate::ltm::{LinkPolarity, LoopPolarity};
pub use crate::ltm_dominance::DominantPeriod;

use super::{Arrays, Compilation, Program, Run, Simulation, in_words};
use crate::db::SimlinDb;

/// A loop, or all of those that the elements of an array have alike.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopSummary {
    pub id: String,
    /// The name the model gives it.
    pub name: Option<String>,
    pub polarity: LoopPolarity,
    /// How much of what it did was of one sign, from 0 to 1. Of a structure, one
    /// where the sign is known and zero where it is not.
    pub polarity_confidence: f64,
    /// The variables around it, with the element of each if it is one loop.
    pub chain: Vec<Step>,
    /// How many loops it is.
    pub loops: usize,
    /// Its place in [`LoopList::partitions`]. A loop that passes no stock of the
    /// model may have none.
    pub partition: Option<usize>,
    /// Its score at each saved row, and its share of all that the loops of its
    /// partition did then, from -1 to 1: zero where it did nothing, and empty
    /// where nothing was scored.
    pub score: Vec<f64>,
    pub share: Vec<f64>,
    /// The mean of its share's size over the rows at which its partition acts.
    pub mean: f64,
}

impl LoopSummary {
    pub fn variables(&self) -> Vec<String> {
        self.chain.iter().map(|s| s.name.clone()).collect()
    }

    /// The variables of the model itself that it goes through, a module as one of
    /// them: what a file knows a loop by.
    pub fn own_variables(&self) -> BTreeSet<String> {
        own_variables(&self.chain)
    }
}

fn own_variables(chain: &[Step]) -> BTreeSet<String> {
    let own = |s: &Step| s.name.split(['\u{b7}', '[']).next().map(str::to_string);
    chain.iter().filter_map(own).collect()
}

/// Stocks that feed each other, whose loops compete, and copies of them for the
/// elements of an array where those are listed as one.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopPartition {
    /// By name, each element of an array by itself.
    pub stocks: Vec<String>,
    /// How many entries of the list are in it.
    pub loop_count: usize,
    /// Whether elements of an array meet in a total here, and then no loop is
    /// said to lead.
    pub meets: bool,
}

/// Loops as they are shown together: which compete with which, and when each
/// led.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoopList {
    /// The most important first, and last those that never acted.
    pub loops: Vec<LoopSummary>,
    /// In the order the loops first come to them.
    pub partitions: Vec<LoopPartition>,
    /// Partition by partition.
    pub periods: Vec<DominantPeriod>,
    /// How many entries there would be with every loop that says anything, of which
    /// at most some two hundred are here. None where that is not known.
    pub total: Option<usize>,
}

impl LoopList {
    /// Whether none was left out.
    pub fn is_whole(&self) -> bool {
        self.total == Some(self.loops.len())
    }
}

/// The loops of a run, or of a model that was not run.
#[derive(Debug)]
pub struct LoopAnalysis {
    /// Why there are none: the model does not compile, or does not run. Only
    /// [`analyze`] sets it.
    pub error: Option<String>,
    /// The time of each saved row of the run, if there was one.
    pub time: Vec<f64>,
    /// Which of those rows were scored: the first and every so many after it, where
    /// each would have been too much. At the others a score and a share are those of
    /// the last row that was. One where there is nothing to say of it.
    pub every: usize,
    /// The loops that acted, if any did.
    acted: Option<Named>,
    /// The loops that the model's equations make. Of a run they are there if
    /// they are all of them, or if none of them acted.
    model: Option<Arc<Named>>,
}

impl Default for LoopAnalysis {
    fn default() -> LoopAnalysis {
        LoopAnalysis {
            error: None,
            time: Vec::new(),
            every: 1,
            acted: None,
            model: None,
        }
    }
}

/// Loops, and what a person calls them.
#[derive(Debug)]
pub(super) struct Named {
    loops: Loops,
    /// By family: its number, and the name the model gives it.
    numbers: Vec<usize>,
    names: Vec<Option<String>>,
    /// How many loops each family has in the model, of which a run may have
    /// fewer; where the model's are not known, in the run.
    sizes: Vec<usize>,
    /// Whether every loop there is belongs to one of the families.
    whole: bool,
}

/// The names that a model gives loops, each with the variables that its loop goes
/// through.
pub(super) type GivenNames = Vec<(BTreeSet<String>, String)>;

/// How much a search does between two looks at whether to go on
/// ([`LoopSearch::advance`]): some milliseconds.
const SLICE: u64 = 2_000_000;

/// The first letter of the ids of a structure that has more loops than can be
/// listed: they are of no run's.
const STRUCTURE: char = 's';

impl Named {
    /// Gives loops their names. A family that `known` has keeps the number it has
    /// there.
    pub(super) fn new(loops: Loops, known: Option<&Named>, given: &GivenNames) -> Named {
        let known: HashMap<u64, (usize, usize)> = known.map_or_else(HashMap::new, |k| {
            let families = k.loops.families.iter().map(|f| f.id);
            let what = k.numbers.iter().copied().zip(k.sizes.iter().copied());
            families.zip(what).collect()
        });
        let whole =
            loops.complete && loops.families.iter().map(|f| f.loops).sum::<usize>() == loops.found;
        // Past any number that is known.
        let mut last = known.len();
        let mut number = |f: &Family| {
            known.get(&f.id).map_or_else(
                || {
                    last += 1;
                    last
                },
                |k| k.0,
            )
        };
        let numbers = loops.families.iter().map(&mut number).collect();
        let name = |f: &Family| {
            let variables = own_variables(&f.chain);
            let given = given.iter().find(|g| g.0 == variables);
            given.map(|g| g.1.clone())
        };
        let size = |f: &Family| known.get(&f.id).map_or(f.loops, |k| k.1);
        Named {
            numbers,
            names: loops.families.iter().map(name).collect(),
            sizes: loops.families.iter().map(size).collect(),
            whole,
            loops,
        }
    }

    /// What tells a loop from the others of its family: its element, or the
    /// elements it passes where they are not all one.
    fn element(&self, l: usize, all: bool) -> String {
        let element = |s: &Step| {
            let at = s.name.find('[')?;
            Some(s.name[at + 1..].trim_end_matches(']').to_string())
        };
        let chain = &self.loops.loops[l].chain;
        let mut elements: Vec<String> = chain.iter().filter_map(element).collect();
        if !all {
            elements.dedup();
            if elements.len() > 1 && elements.first() == elements.last() {
                elements.pop();
            }
        }
        elements.join(" > ")
    }

    /// The id of a family, or of one of its loops as if it were all of it.
    fn id(&self, family: usize, sign: Sign) -> String {
        let letter = match sign {
            _ if self.loops.structure && !self.whole => STRUCTURE,
            Sign::Plus | Sign::MostlyPlus => 'r',
            Sign::Minus | Sign::MostlyMinus => 'b',
            Sign::Mixed | Sign::None => 'u',
        };
        format!("{letter}{}", self.numbers[family])
    }

    /// The family that an id is of, whatever letter it had where it was read: a
    /// loop can be balancing in one run and reinforcing in another.
    fn of_id(&self, id: &str) -> Option<usize> {
        let mut rest = id.chars();
        let is_ours = match rest.next()? {
            STRUCTURE => self.loops.structure && !self.whole,
            'r' | 'b' | 'u' => !self.loops.structure || self.whole,
            _ => false,
        };
        let number: usize = rest.as_str().parse().ok().filter(|_| is_ours)?;
        self.numbers.iter().position(|&n| n == number)
    }

    /// The id of one of the loops, `r1` or `r1[north]`.
    fn id_of(&self, l: usize) -> String {
        let (family, sign) = (self.loops.loops[l].family, self.loops.loops[l].sign);
        let id = self.id(family, sign);
        if self.sizes[family] == 1 {
            return id;
        }
        let short = self.element(l, false);
        let told = &self.loops.families[family].told;
        let mut others = told.iter().filter(|&&o| o != l);
        let element = if others.any(|&o| self.element(o, false) == short) {
            self.element(l, true)
        } else {
            short
        };
        format!("{id}[{element}]")
    }

    /// The loop of a family that has an element, as a caller writes it.
    fn of_element(&self, family: usize, element: &str) -> Option<usize> {
        let same = |name: String| {
            let part = |s: &str| canonicalize(s.trim()).into_owned();
            name == element || name.split(',').map(part).eq(element.split(',').map(part))
        };
        let is_it = |&&l: &&usize| same(self.element(l, false)) || same(self.element(l, true));
        self.loops.families[family].told.iter().find(is_it).copied()
    }
}

/// One line of a list before it has its place in it.
#[derive(Clone, Copy)]
struct Entry<'a> {
    of: &'a Named,
    family: usize,
    /// The one loop of the family that it is, if it is not all of them.
    only: Option<usize>,
    acted: bool,
}

impl<'a> Entry<'a> {
    fn family(&self) -> &'a Family {
        &self.of.loops.families[self.family]
    }

    /// One of the groups that the family is in.
    fn group(&self) -> Option<u32> {
        let group = self.family().groups.first()?;
        Some(self.of.loops.groups[*group].id)
    }

    /// Whether any other loop is measured against it, and the mean of its share:
    /// what lists are ordered by.
    fn rank(&self) -> (bool, f64) {
        let of = &self.of.loops;
        if let Some(l) = self.only {
            return (of.loops[l].competes, of.loops[l].mean);
        }
        let family = self.family();
        let all = family.groups.iter().map(|&g| of.groups[g].loops);
        (all.sum::<usize>() > family.loops, family.mean)
    }
}

/// What a partition of a list is of.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    /// One group of variables that feed each other, by its number.
    Group(u32),
    /// Every group that loops of the same families are in, by one of them.
    Copies(u32),
}

/// Groups that have families in common, which a list by family shows as one: the
/// copies of a model that the elements of an array are.
struct Copies<'a> {
    groups: BTreeMap<u32, &'a Group>,
    /// One of the groups that each is shown with.
    with: HashMap<u32, u32>,
}

impl<'a> Copies<'a> {
    fn new(entries: &[Entry<'a>]) -> Copies<'a> {
        let mut copies = Copies {
            groups: BTreeMap::new(),
            with: HashMap::new(),
        };
        for entry in entries {
            let of = &entry.of.loops;
            let mut first = None;
            for &g in &of.families[entry.family].groups {
                let group = &of.groups[g];
                copies.groups.entry(group.id).or_insert(group);
                let root = copies.root(group.id);
                let first = *first.get_or_insert(root);
                copies.with.insert(root, first);
            }
        }
        copies
    }

    fn root(&self, group: u32) -> u32 {
        match self.with.get(&group) {
            Some(&with) if with != group => self.root(with),
            _ => group,
        }
    }

    /// The groups that are shown with one.
    fn of(&self, root: u32) -> impl Iterator<Item = &'a Group> {
        let all = self.groups.iter();
        all.filter(move |(id, _)| self.root(**id) == root)
            .map(|(_, group)| *group)
    }

    /// Whether elements of an array meet in a total in any that is shown with a
    /// group.
    fn meets(&self, group: Option<u32>) -> bool {
        group.is_some_and(|g| self.of(self.root(g)).any(|g| g.meets))
    }
}

impl LoopAnalysis {
    /// Whether there are scores to say which loops led: not where nothing was
    /// run, nothing moved, or a conveyor or a queue keeps a run from being
    /// scored.
    pub fn has_scores(&self) -> bool {
        self.acted.is_some()
    }

    /// Whether the loops are all there are: that acted in the run, or that the
    /// model has. Where they are not the search was cut short, and what is here
    /// is the strongest that were found of a run or the shortest of a structure.
    pub fn is_complete(&self) -> bool {
        match (&self.acted, &self.model) {
            (Some(acted), _) => acted.loops.complete,
            (None, Some(model)) => model.whole,
            (None, None) => false,
        }
    }

    /// Whether the model's loops are all known, each element's by itself, those
    /// that never acted too.
    pub fn has_every_loop_of_the_model(&self) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|m| m.whole && m.loops.loops.len() == m.loops.found)
    }

    /// How many loops acted, each element's by itself, and how many of them ever
    /// were a thousandth of what went on in their partition.
    pub fn counts(&self) -> (usize, usize) {
        let acted = self.acted.as_ref().map(|a| (a.loops.found, a.loops.worth));
        acted.unwrap_or_default()
    }

    /// The loops, those that the elements of an array have alike as one, and
    /// after them the loops of the model that never acted.
    pub fn by_family(&self) -> LoopList {
        let families = Self::families(&self.acted, true);
        let idle = Self::families(self.model.as_deref(), false);
        let is_idle = |e: &Entry| self.acted_family(e.family().id).is_none();
        let idle: Vec<Entry> = idle.filter(is_idle).collect();
        let total = match (&self.acted, &self.model) {
            (Some(acted), _) => acted.loops.lines.map(|lines| lines + idle.len()),
            (None, Some(model)) => model.loops.lines.filter(|_| model.whole),
            (None, None) => None,
        };
        let mut list = self.list(families.chain(idle).collect());
        list.total = total;
        list
    }

    /// The loops that acted, each element's by itself. Only where elements meet
    /// in a total are they one: each is then a small part of what limits them
    /// all, and none of them says more than that.
    pub fn by_element(&self) -> LoopList {
        self.list(self.elements(Self::families(&self.acted, true)))
    }

    /// The loops of the model that never acted, in the same way: of a model that
    /// was not run, or in which nothing moved, all of them.
    pub fn never_acted(&self) -> LoopList {
        let model = Self::families(self.model.as_deref(), false);
        let mut idle = self.elements(model);
        idle.retain(|e| match (self.acted_family(e.family().id), e.only) {
            (Some((acted, f)), Some(l)) => {
                let element = e.of.element(l, true);
                let told = &acted.loops.families[f].told;
                told.iter().all(|&l| acted.element(l, true) != element)
            }
            (acted, _) => acted.is_none(),
        });
        self.list(idle)
    }

    /// One loop, by its id.
    pub fn find(&self, id: &str) -> Told<LoopSummary, String> {
        let asked = id.trim();
        let (family, element) = match asked.split_once('[') {
            None => (asked, None),
            Some((family, rest)) => {
                let element = rest.strip_suffix(']').map(str::trim);
                let element = element.filter(|e| !e.is_empty() && !e.contains(['[', ']']));
                let not_an_id =
                    || format!("'{id}' is not the id of a loop, which is like r1 or r1[north]");
                (family.trim(), Some(element.ok_or_else(not_an_id)?))
            }
        };
        let acted = Self::families(&self.acted, true);
        let mut all = acted.chain(Self::families(self.model.as_deref(), false));
        let mut entry = all
            .find(|e| e.of.of_id(family) == Some(e.family))
            .ok_or_else(|| format!("there is no loop '{family}'"))?;
        let Some(element) = element else {
            return Ok(self.summary(&entry, None));
        };
        if entry.of.sizes[entry.family] == 1 {
            return Err(format!(
                "the loop '{family}' is one loop, and has no elements"
            ));
        }
        entry.only = entry.of.of_element(entry.family, element);
        // One that never acted is among the model's, if all that did are told.
        let of = entry.family();
        if entry.only.is_none()
            && entry.acted
            && of.told.len() == of.loops
            && let Some(idle) = all.find(|e| e.of.of_id(family) == Some(e.family))
        {
            entry = Entry {
                only: idle.of.of_element(idle.family, element),
                ..idle
            };
        }
        if entry.only.is_none() {
            let told = entry.family().told.iter();
            let mut has: Vec<String> = told.map(|&l| entry.of.element(l, false)).collect();
            has.sort();
            let more = has.len().saturating_sub(8);
            has.truncate(8);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            return Err(format!(
                "the loop '{family}' has no element '{element}' among those that are listed: {}{more}",
                has.join("; ")
            ));
        }
        Ok(self.summary(&entry, None))
    }

    fn families<'a>(
        of: impl Into<Option<&'a Named>>,
        acted: bool,
    ) -> impl Iterator<Item = Entry<'a>> {
        let of = of.into().into_iter();
        of.flat_map(move |of| {
            (0..of.numbers.len()).map(move |family| Entry {
                of,
                family,
                only: None,
                acted,
            })
        })
    }

    /// The family of a number among those that acted.
    fn acted_family(&self, id: u64) -> Option<(&Named, usize)> {
        let acted = self.acted.as_ref()?;
        let family = acted.loops.families.iter().position(|f| f.id == id);
        Some((acted, family?))
    }

    /// Families as the loops of each element, but for those whose elements meet in
    /// a total: the most important first.
    fn elements<'a>(&self, families: impl Iterator<Item = Entry<'a>>) -> Vec<Entry<'a>> {
        let families: Vec<Entry> = families.collect();
        let copies = Copies::new(&families);
        let mut entries: Vec<Entry> = Vec::new();
        for entry in families {
            let told = &entry.family().told;
            if copies.meets(entry.group()) || told.is_empty() {
                entries.push(entry);
                continue;
            }
            entries.extend(told.iter().map(|&l| Entry {
                only: Some(l),
                ..entry
            }));
        }
        // The compiler has loops in order, by more than what is looked at here.
        entries.sort_by_key(|e| e.only);
        entries.sort_by(|a, b| {
            let ((a_competes, a_mean), (b_competes, b_mean)) = (a.rank(), b.rank());
            let competes = b_competes.cmp(&a_competes);
            competes.then(b_mean.total_cmp(&a_mean))
        });
        entries
    }

    fn summary(&self, entry: &Entry, partition: Option<usize>) -> LoopSummary {
        let (of, family) = (entry.of, entry.family());
        let size = of.sizes[entry.family];
        // One loop is shown by its elements, and so is a family that is one.
        let only = entry.only.or(match family.told[..] {
            [one] if size == 1 => Some(one),
            _ => None,
        });
        let one = only.map(|l| &of.loops.loops[l]);
        let (chain, sign, confidence) = match one {
            Some(l) => (&l.chain, l.sign, l.confidence),
            None => (&family.chain, family.sign, family.confidence),
        };
        let (score, share, mean) = match one {
            Some(l) => (&l.score, &l.share, l.mean),
            None => (&family.score, &family.share, family.mean),
        };
        let none = || vec![0.0; self.time.len()];
        let finite = |v: &f64| if v.is_finite() { *v } else { 0.0 };
        let polarity = match sign {
            Sign::Plus => LoopPolarity::Reinforcing,
            Sign::MostlyPlus => LoopPolarity::MostlyReinforcing,
            Sign::MostlyMinus => LoopPolarity::MostlyBalancing,
            Sign::Minus => LoopPolarity::Balancing,
            Sign::Mixed | Sign::None => LoopPolarity::Undetermined,
        };
        LoopSummary {
            id: match entry.only {
                Some(l) => of.id_of(l),
                None => of.id(entry.family, sign),
            },
            name: of.names[entry.family].clone(),
            polarity_confidence: match polarity {
                LoopPolarity::Undetermined if !entry.acted => 0.0,
                _ => confidence,
            },
            polarity,
            chain: chain.clone(),
            loops: if entry.only.is_some() { 1 } else { size },
            partition,
            score: if entry.acted { score.clone() } else { none() },
            share: if entry.acted {
                share.iter().map(finite).collect()
            } else {
                none()
            },
            mean: if entry.acted { mean } else { 0.0 },
        }
    }

    /// Puts entries, in the order they have, with what each competes with.
    fn list(&self, entries: Vec<Entry>) -> LoopList {
        let copies = Copies::new(&entries);
        let mut list = LoopList::default();
        let mut parts: Vec<Part> = Vec::new();
        let mut known: HashMap<Part, usize> = HashMap::new();
        // The entry that each loop told of a run is.
        let mut entry_of: HashMap<usize, usize> = HashMap::new();
        for entry in &entries {
            let of = &entry.of.loops;
            let part = match entry.only {
                Some(l) => Some(Part::Group(of.groups[of.loops[l].group].id)),
                None => entry.group().map(|g| Part::Copies(copies.root(g))),
            };
            let partition = part.map(|part| {
                *known.entry(part).or_insert_with(|| {
                    parts.push(part);
                    parts.len() - 1
                })
            });
            if let Some(l) = entry.only.filter(|_| entry.acted) {
                entry_of.insert(l, list.loops.len());
            }
            list.loops.push(self.summary(entry, partition));
        }
        for (p, &part) in parts.iter().enumerate() {
            let within: Vec<&LoopSummary> = list
                .loops
                .iter()
                .filter(|l| l.partition == Some(p))
                .collect();
            let (mut stocks, meets): (Vec<String>, bool) = match part {
                Part::Group(id) => (copies.groups[&id].stocks.clone(), false),
                Part::Copies(root) => {
                    let stocks = copies.of(root).flat_map(|g| g.stocks.iter().cloned());
                    (stocks.collect(), copies.meets(Some(root)))
                }
            };
            stocks.sort();
            let periods = match part {
                _ if meets || !self.has_scores() => Vec::new(),
                Part::Group(id) => {
                    let periods = copies.groups[&id].periods.iter();
                    let own = |p: &found::Period| found::Period {
                        loops: p.loops.iter().map(|l| entry_of[l]).collect(),
                        ..p.clone()
                    };
                    periods.map(own).collect()
                }
                Part::Copies(_) => {
                    let of = list.loops.iter().enumerate();
                    let of = of.filter(|(_, l)| l.partition == Some(p));
                    let shares: Vec<(usize, &[f64])> = of.map(|(i, l)| (i, &l.share[..])).collect();
                    found::periods(&shares)
                }
            };
            let loop_count = within.len();
            list.periods.extend(periods.iter().map(|period| {
                DominantPeriod {
                    start: self.time[period.first],
                    end: self.time[period.last],
                    dominant_loops: period
                        .loops
                        .iter()
                        .map(|&l| list.loops[l].id.clone())
                        .collect(),
                    combined_score: period.share,
                    partition: Some(p),
                }
            }));
            list.partitions.push(LoopPartition {
                stocks,
                loop_count,
                meets,
            });
        }
        list
    }
}

/// The names that the model `main` of a project gives its loops. A file has a
/// loop by the numbers of its variables, in no order.
pub(super) fn given_names(project: &datamodel::Project, main: &str) -> GivenNames {
    let main = datamodel::canonical_model_name(main);
    let of_name = |m: &&datamodel::Model| datamodel::canonical_model_name(&m.name) == main;
    let Some(model) = project.models.iter().rfind(of_name) else {
        return Vec::new();
    };
    let given = model.loop_metadata.iter();
    let given = given.filter(|l| !l.deleted && !l.name.is_empty());
    let variables = |l: &datamodel::LoopMetadata| {
        let of = |uid: &i32| {
            let named = |v: &&datamodel::Variable| v.get_uid() == Some(*uid);
            let variable = model.variables.iter().find(named)?;
            Some(canonicalize(variable.get_ident()).into_owned())
        };
        l.uids.iter().map(of).collect::<Option<BTreeSet<String>>>()
    };
    given
        .filter_map(|l| Some((variables(l)?, l.name.clone())))
        .collect()
}

impl Arrays {
    /// The loops of the model's structure, if they can all be listed: what a run's
    /// loops are numbered by. It is worked out once.
    fn structure(&self, history: &History) -> Result<Option<Arc<Named>>> {
        if let Some(known) = self.structure.get() {
            return Ok(known.clone());
        }
        let mut search = LoopSearch::of_structure(history).map_err(|f| in_words(&f))?;
        while search.sees_all().is_none() {
            search.advance(SLICE);
        }
        let is_whole = search.sees_all() == Some(true);
        let named = is_whole.then(|| Named::new(search.finish(&[]), None, &self.given_names));
        let named = named.filter(|n| n.whole).map(Arc::new);
        Ok(self.structure.get_or_init(|| named).clone())
    }

    /// The names of variables of the loops that are always told.
    fn kept(&self) -> Vec<Vec<String>> {
        let variables = self.given_names.iter().map(|g| &g.0);
        variables.map(|v| v.iter().cloned().collect()).collect()
    }
}

/// Goes on with a search until it is done or `go_on` says no, which it is asked
/// every few milliseconds.
fn search(mut search: LoopSearch, kept: &[Vec<String>], go_on: &mut dyn FnMut() -> bool) -> Loops {
    while !search.advance(SLICE) && go_on() {}
    search.finish(kept)
}

impl Simulation {
    /// The loops that the model's equations make, with the sign that those settle of
    /// each, and undetermined where they settle none. None where the bytecode VM
    /// runs the model ([`Compilation::loops`]).
    pub fn loops(&self) -> Result<LoopAnalysis> {
        let Program::Arrays(arrays) = &self.program else {
            return Ok(LoopAnalysis::default());
        };
        let Some(history) = self.run()?.history() else {
            return Ok(LoopAnalysis::default());
        };
        let model = match arrays.structure(&history)? {
            Some(whole) => whole,
            None => {
                let of = LoopSearch::of_structure(&history).map_err(|f| in_words(&f))?;
                let loops = search(of, &arrays.kept(), &mut || true);
                Arc::new(Named::new(loops, None, &arrays.given_names))
            }
        };
        Ok(LoopAnalysis {
            model: Some(model),
            ..LoopAnalysis::default()
        })
    }

    /// The loops of a run of it. Where `go_on` stops the search the loops are the
    /// strongest of those it saw, and it says that they are not all.
    pub fn loops_of(
        &self,
        history: &History,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<LoopAnalysis> {
        let Program::Arrays(arrays) = &self.program else {
            return Ok(LoopAnalysis::default());
        };
        let of = LoopSearch::of_run(history).map_err(|f| in_words(&f))?;
        let mut loops = search(of, &arrays.kept(), go_on);
        let whole = match self.run()?.history() {
            Some(history) => arrays.structure(&history)?,
            None => None,
        };
        let (time, every) = (std::mem::take(&mut loops.times), loops.every);
        if !loops.structure && loops.complete && loops.found == 0 {
            // Its stocks move, and by no loop.
            let of = LoopSearch::of_structure(history).map_err(|f| in_words(&f))?;
            loops = search(of, &arrays.kept(), go_on);
        }
        if loops.structure {
            // Its signs are of this run, which may have been given other numbers.
            let named = Named::new(loops, whole.as_deref(), &arrays.given_names);
            return Ok(LoopAnalysis {
                time,
                every,
                model: Some(Arc::new(named)),
                ..LoopAnalysis::default()
            });
        }
        Ok(LoopAnalysis {
            error: None,
            time,
            every,
            acted: Some(Named::new(loops, whole.as_deref(), &arrays.given_names)),
            model: whole,
        })
    }

    /// The links between the model's variables, with the sign that the equations
    /// settle of each. None where the bytecode VM runs the model.
    pub fn links(&self) -> Result<Vec<ModelLink>> {
        match self.run()?.history() {
            Some(history) => {
                let mut links = links_of(&history)?.links;
                for link in &mut links {
                    (link.score, link.relative_score, link.scored_input_count) = (None, None, 0);
                }
                Ok(links)
            }
            None => Ok(Vec::new()),
        }
    }

    /// A run that saved `results`, to ask for its loops: one that another machine
    /// made of the same model. It is made again from the numbers in them, and is
    /// not to be had where it then comes to anything else. Nor is one that was
    /// given a number between two saved rows a step or more apart, since nothing
    /// says when.
    pub fn made_again(&self, results: &Results) -> Result<Run> {
        // A number that is another in the first row was given before the start, and
        // the stocks started by it, or after.
        for is_before in [true, false] {
            let run = self.replayed(results, is_before)?;
            if is_run_of(&run, results) {
                return Ok(run);
            }
        }
        simlin_base::sim_err!(
            NotSimulatable,
            "the results are not what a run of the model as it is saves".to_string()
        )
    }

    /// A run that is given every number that `results` have as they come to it,
    /// those of the first row before the start or after it.
    fn replayed(&self, results: &Results, is_before: bool) -> Result<Run> {
        let settable = results.offsets.iter().filter_map(|(name, &offset)| {
            let column = self.column(name).filter(|&c| self.is_settable(c))?;
            Some((column, offset))
        });
        let settable: Vec<(usize, usize)> = settable.collect();
        let mut own = self.run()?;
        own.run_initials()?;
        let mut last: Vec<f64> = settable.iter().map(|&(c, _)| own.value(c)).collect();
        let mut run = if is_before { self.run()? } else { own };
        let mut step_before = -1.0;
        for (row, saved) in results.iter().enumerate() {
            let step = run.specs().saved_row_step(row as u64);
            for (&(column, offset), last) in settable.iter().zip(&mut last) {
                let now = saved[offset];
                if now.to_bits() == last.to_bits() {
                    continue;
                }
                if row > 0 && step > step_before + 1.0 {
                    return simlin_base::sim_err!(
                        BadOverride,
                        format!(
                            "a number was changed between the times {} and {}, and the results do \
                             not say when",
                            results.data[(row - 1) * results.step_size + TIME_OFF],
                            saved[TIME_OFF]
                        )
                    );
                }
                run.set_column(column, now)?;
                *last = now;
            }
            run.run_until_step(step + 1.0)?;
            step_before = step;
        }
        Ok(run)
    }
}

/// Whether a run saved the rows of some results, as far as they go: the same
/// numbers but for a last few bits, in which two machines differ.
fn is_run_of(run: &Run, results: &Results) -> bool {
    let is_same = |(name, &offset): (&Ident<Canonical>, &usize)| {
        let Some(ours) = run.series(name) else {
            return true;
        };
        let theirs = || results.iter().map(|row| row[offset]);
        let size = theirs().filter(|v| v.is_finite()).map(f64::abs);
        let near = 1e-6 * size.fold(0.0, f64::max);
        let is_same =
            |(a, b): (&f64, f64)| *a == b || a.is_nan() && b.is_nan() || (a - b).abs() <= near;
        ours.len() >= results.step_count && ours.iter().zip(theirs()).all(is_same)
    };
    results.offsets.iter().all(is_same)
}

impl Run {
    /// The loops of the run so far, as [`Simulation::loops_of`] has them.
    pub fn loops(&self, simulation: &Simulation) -> Result<LoopAnalysis> {
        match self.history() {
            Some(history) => simulation.loops_of(&history, &mut || true),
            None => Ok(LoopAnalysis::default()),
        }
    }
}

/// What a variable has on another.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelLink {
    pub from: String,
    pub to: String,
    /// The sign that the run showed. Of a link by which it moved nothing it is the
    /// one that the equation has with the values that there were, and without a run
    /// the one that the equation settles whatever they come to be. Unknown where
    /// there is none of these, and where it goes both ways.
    pub polarity: LinkPolarity,
    /// How much of the target's change it made at each saved row, if there is a
    /// run.
    pub score: Option<Vec<f64>>,
    /// That over what all the links to the target made, from -1 to 1.
    pub relative_score: Option<Vec<f64>>,
    /// How many of the links to the target ever acted: a share of one says
    /// nothing where there is one.
    pub scored_input_count: usize,
}

/// The links of a run, and which of its saved rows their scores are of
/// ([`LoopAnalysis::every`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RunLinks {
    pub links: Vec<ModelLink>,
    pub every: usize,
}

/// The links between the variables of a run, in the order of their names.
pub fn links_of(history: &History) -> Result<RunLinks> {
    let found = found::links(history).map_err(|f| in_words(&f))?;
    let mut acting: HashMap<String, usize> = HashMap::new();
    for link in &found.links {
        if link.share.iter().any(|&s| s != 0.0) {
            *acting.entry(link.to.clone()).or_default() += 1;
        }
    }
    let link = |l: found::Link| ModelLink {
        scored_input_count: acting.get(&l.to).copied().unwrap_or(0),
        polarity: match l.sign {
            Sign::Plus | Sign::MostlyPlus => LinkPolarity::Positive,
            Sign::Minus | Sign::MostlyMinus => LinkPolarity::Negative,
            Sign::Mixed | Sign::None => LinkPolarity::Unknown,
        },
        from: l.from,
        to: l.to,
        score: Some(l.score),
        relative_score: Some(l.share),
    };
    Ok(RunLinks {
        links: found.links.into_iter().map(link).collect(),
        every: found.every,
    })
}

/// The model of a project that is analyzed for `name`, or the reason that there is
/// none. "main" is the first one where no model has that name.
pub fn analyzed_model<'a>(
    project: &'a datamodel::Project,
    name: &str,
) -> Told<&'a datamodel::Model, String> {
    let first = || project.models.first().filter(|_| name == "main");
    let model = project.get_model(name).or_else(first);
    model.ok_or_else(|| format!("model '{name}' not found in project"))
}

/// Runs a model as it is and finds the loops of the run, for as long as `budget`
/// allows. Where the model does not run the analysis says why.
pub fn analyze(compilation: &Compilation, budget: Option<Duration>) -> LoopAnalysis {
    let begun = Instant::now();
    let run = || {
        let simulation = compilation.simulation()?;
        let mut run = simulation.run()?;
        run.run_to_end()?;
        match run.history() {
            Some(history) => {
                let mut go_on = || budget.is_none_or(|b| begun.elapsed() < b);
                simulation.loops_of(&history, &mut go_on)
            }
            None => Ok(LoopAnalysis {
                time: run.into_results().iter().map(|row| row[TIME_OFF]).collect(),
                ..LoopAnalysis::default()
            }),
        }
    };
    run().unwrap_or_else(|e| LoopAnalysis {
        error: Some(e.details.unwrap_or_else(|| e.code.to_string())),
        ..LoopAnalysis::default()
    })
}

impl Compilation {
    /// The loops that the model's equations make, whichever engine runs it.
    /// `project` is the one it is of.
    pub fn loops(&self, project: &datamodel::Project) -> Result<LoopAnalysis> {
        if let Some(refusal) = self.refusal() {
            return Err(refusal);
        }
        let simulation = self.simulation()?;
        if simulation.has_loop_scores() {
            return simulation.loops();
        }
        let db = &mut SimlinDb::default();
        let source = db.sync(project);
        let model = source
            .models(db)
            .get(datamodel::canonical_model_name(&self.main).as_ref());
        Ok(model.map_or_else(LoopAnalysis::default, |&model| {
            of_structure(&crate::db::model_detected_loops(db, model, source))
        }))
    }

    /// The links between the model's variables, with the sign that the equations
    /// settle of each. One that does not compile has them too, as far as its
    /// equations can be read, and their signs are not known. `project` is the one
    /// it is of.
    pub fn links(&self, project: &datamodel::Project) -> Vec<ModelLink> {
        if let Ok(simulation) = self.simulation() {
            if simulation.has_loop_scores() {
                // A clock that no run can be made by has no start to try them at.
                if let Ok(links) = simulation.links() {
                    return links;
                }
            } else {
                return of_equations(project, &self.main);
            }
        }
        let reads = super::reads(project, &self.main).unwrap_or_default();
        let link = |(to, from): (&String, String)| ModelLink {
            from,
            to: to.clone(),
            polarity: LinkPolarity::Unknown,
            score: None,
            relative_score: None,
            scored_input_count: 0,
        };
        let ends = reads.iter().flat_map(|(to, of)| {
            let from: BTreeSet<String> = of
                .reads
                .iter()
                .filter(|r| !r.at_start && !r.is_table && r.name != *to)
                .map(|r| r.path())
                .collect();
            from.into_iter().map(move |from| (to, from))
        });
        let mut links: Vec<ModelLink> = ends.map(link).collect();
        links.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
        links
    }
}

impl Compilation {
    /// The same links as a run of the model as it is has them ([`links_of`]), or
    /// where there is none to be had as [`Compilation::links`] does.
    pub fn links_in_a_run(&self, project: &datamodel::Project) -> Vec<ModelLink> {
        let run = || {
            let mut run = self.simulation()?.run()?;
            run.run_to_end()?;
            run.history().map(|history| links_of(&history)).transpose()
        };
        let links = run().unwrap_or(None);
        links.map_or_else(|| self.links(project), |of| of.links)
    }
}

/// The links between the variables of a model with a conveyor or a queue.
fn of_equations(project: &datamodel::Project, main: &str) -> Vec<ModelLink> {
    let db = &mut SimlinDb::default();
    let source = db.sync(project);
    let Some(&model) = source
        .models(db)
        .get(datamodel::canonical_model_name(main).as_ref())
    else {
        return Vec::new();
    };
    let links = crate::analysis::model_links(db, model, source, None, false);
    let link = |l: crate::analysis::ModelLink| ModelLink {
        from: l.from,
        to: l.to,
        polarity: l.polarity,
        score: None,
        relative_score: None,
        scored_input_count: 0,
    };
    links.into_iter().map(link).collect()
}

/// The loops of a model with a conveyor or a queue, as the bytecode compiler has
/// them. Those that one of these is on are not among them.
fn of_structure(detected: &crate::db::DetectedLoopsResult) -> LoopAnalysis {
    let polarity = |p: LoopPolarity| match p {
        LoopPolarity::Reinforcing => Sign::Plus,
        LoopPolarity::MostlyReinforcing => Sign::MostlyPlus,
        LoopPolarity::MostlyBalancing => Sign::MostlyMinus,
        LoopPolarity::Balancing => Sign::Minus,
        LoopPolarity::Undetermined => Sign::Mixed,
    };
    let stocks: HashSet<&String> = detected.partitions.iter().flat_map(|p| &p.stocks).collect();
    let family = |(i, l): (usize, &crate::db::DetectedLoop)| {
        let step = |name: &String| Step {
            name: name.clone(),
            stock: stocks.contains(name),
            via: Vec::new(),
            sign: Sign::Mixed,
        };
        Family {
            id: i as u64,
            chain: l.variables.iter().map(step).collect(),
            groups: l.partition.into_iter().collect(),
            loops: 1,
            told: Vec::new(),
            sign: polarity(l.polarity),
            confidence: l.polarity_confidence,
            share: Vec::new(),
            mean: 0.0,
            score: Vec::new(),
        }
    };
    let group = |(i, p): (usize, &crate::ltm_finding::DiscoveredPartition)| Group {
        id: i as u32,
        stocks: p.stocks.clone(),
        loops: p.loop_count,
        meets: false,
        periods: Vec::new(),
    };
    let named = Named {
        numbers: (1..=detected.loops.len()).collect(),
        names: detected.loops.iter().map(|l| l.name.clone()).collect(),
        sizes: vec![1; detected.loops.len()],
        whole: false,
        loops: Loops {
            structure: true,
            times: Vec::new(),
            loops: Vec::new(),
            families: detected.loops.iter().enumerate().map(family).collect(),
            groups: detected.partitions.iter().enumerate().map(group).collect(),
            every: 1,
            found: detected.loops.len(),
            worth: detected.loops.len(),
            lines: None,
            complete: false,
        },
    };
    LoopAnalysis {
        model: Some(Arc::new(named)),
        ..LoopAnalysis::default()
    }
}

#[cfg(test)]
#[path = "loops_tests.rs"]
mod tests;
