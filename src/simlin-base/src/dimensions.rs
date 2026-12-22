// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Dimensions, and which element of one a position on another stands for.
//!
//! [`Dims`] has the rules, over the symbols that a name table gives the names.
//! [`DimensionsContext`] asks them of names as text, for what reads and writes
//! files: a run goes by the same ones, so what a file is written with is what
//! runs.

use crate::common::{CanonicalElementName, canonicalize};
use crate::datamodel::{Dimension, DimensionElements};
use crate::names::{Map, Names, PATH, Sym};

/// A dimension: an index into [`Dims`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct DimId(pub u32);

#[derive(Clone, Debug)]
struct Dim {
    name: Sym,
    len: u32,
    /// The elements' names; empty for a dimension of numbered elements.
    elements: Vec<Sym>,
    /// The dimensions it maps onto, with its element and the target's in each
    /// pair.
    maps: Vec<(DimId, Vec<(Sym, Sym)>)>,
    parent: Option<DimId>,
}

/// For each element of one dimension, the element of another it reads, or
/// [`NONE`]: an index into [`Dims`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MapId(pub u32);

/// In place of an element's position, that there is no element.
pub const NONE: u32 = u32::MAX;

/// Which relations between two dimensions pair an axis over one with an axis
/// over the other, beyond having one name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// A mapping between the two: a reference in an equation.
    Direct,
    /// A mapping onto a dimension the other is a part of, or the same elements,
    /// too: a stock's flows, and an array where one value belongs.
    Full,
}

/// The dimensions of a project, and what is known of how they relate.
#[derive(Clone, Default, Debug)]
pub struct Dims {
    all: Vec<Dim>,
    by_name: Map<Sym, DimId>,
    positions: Map<(DimId, Sym), u32>,
    /// For each dimension, the largest it is a part of.
    wholes: Vec<DimId>,
    maps: Vec<Vec<u32>>,
    /// Of the maps that subscripts were worked out to, whether each position is
    /// before the first element.
    before: Map<u32, Vec<bool>>,
    /// What `read` has answered.
    reads: Map<(DimId, DimId, DimId), Option<MapId>>,
}

impl Dims {
    pub fn new(declared: &[Dimension], names: &mut Names) -> Dims {
        let mut dims = Dims::default();
        for (i, d) in declared.iter().enumerate() {
            let id = DimId(i as u32);
            let name = names.sym(&d.name);
            let (len, elements) = match &d.elements {
                DimensionElements::Indexed(n) => (*n, Vec::new()),
                DimensionElements::Named(v) => (
                    v.len() as u32,
                    v.iter().map(|e| names.sym(e)).collect::<Vec<_>>(),
                ),
            };
            for (at, &e) in elements.iter().enumerate() {
                // An element this dimension has twice is where it is first.
                dims.positions.entry((id, e)).or_insert(at as u32);
            }
            dims.by_name.insert(name, id);
            dims.all.push(Dim {
                name,
                len,
                elements,
                maps: Vec::new(),
                parent: None,
            });
        }
        // A mapping onto a dimension there is not, or a part of one, relates it
        // to nothing: what would need the relation is refused for want of it.
        for (i, d) in declared.iter().enumerate() {
            for m in &d.mappings {
                if let Some(&target) = dims.by_name.get(&names.sym(&m.target)) {
                    let pairs = m
                        .element_map
                        .iter()
                        .map(|(a, b)| (names.sym(a), names.sym(b)))
                        .collect();
                    dims.all[i].maps.push((target, pairs));
                }
            }
            dims.all[i].parent = d
                .parent
                .as_ref()
                .and_then(|p| dims.by_name.get(&names.sym(p)).copied());
        }
        dims.wholes = dims.ids().map(|d| dims.largest(d)).collect();
        dims
    }

    pub fn ids(&self) -> impl DoubleEndedIterator<Item = DimId> + use<> {
        (0..self.all.len() as u32).map(DimId)
    }

    fn get(&self, d: DimId) -> &Dim {
        &self.all[d.0 as usize]
    }

    /// How many elements a dimension has.
    pub fn len(&self, d: DimId) -> u32 {
        self.get(d).len
    }

    pub fn name(&self, d: DimId) -> Sym {
        self.get(d).name
    }

    /// The dimension a name is of.
    pub fn named(&self, s: Sym) -> Option<DimId> {
        self.by_name.get(&s).copied()
    }

    /// Each dimension's name and how many elements it has.
    pub fn sizes(&self) -> impl Iterator<Item = (Sym, u32)> + '_ {
        self.all.iter().map(|d| (d.name, d.len))
    }

    /// Where the element `e` is on `d`. A numbered dimension's elements are
    /// named by their numbers, with or without the dimension's name before.
    pub fn position(&self, d: DimId, e: Sym, names: &Names) -> Option<u32> {
        if !self.is_numbered(d) {
            return self.positions.get(&(d, e)).copied();
        }
        self.numbered(d, names.str(e), names)
    }

    /// Where the element that `text` names is on `d`, which has numbered ones.
    fn numbered(&self, d: DimId, text: &str, names: &Names) -> Option<u32> {
        let number = text
            .strip_prefix(names.str(self.name(d)))
            .and_then(|t| t.strip_prefix(PATH))
            .unwrap_or(text);
        let n: u32 = number.parse().ok()?;
        (1..=self.len(d)).contains(&n).then(|| n - 1)
    }

    /// The position that `name`, a canonical `dimension·element`, is of, which
    /// means that number wherever it is written.
    pub fn qualified(&self, name: &str, names: &Names) -> Option<u32> {
        let (dim, element) = name.split_once(PATH)?;
        let d = self.named(names.get(dim)?)?;
        self.positions.get(&(d, names.get(element)?)).copied()
    }

    /// Where a named element is on a dimension, by its name alone.
    pub fn has(&self, d: DimId, element: Sym) -> Option<u32> {
        self.positions.get(&(d, element)).copied()
    }

    /// Whether a name is that of an element of any dimension.
    pub fn is_element(&self, name: Sym) -> bool {
        self.ids().any(|d| self.has(d, name).is_some())
    }

    /// Whether two positions on two dimensions are the same element.
    pub fn is_same_element(&self, (a, i): (DimId, u32), (b, j): (DimId, u32)) -> bool {
        match (
            self.get(a).elements.get(i as usize),
            self.get(b).elements.get(j as usize),
        ) {
            (None, None) => i == j,
            (x, y) => x == y,
        }
    }

    /// The name of the element at a position on a dimension.
    pub fn element_name(&self, d: DimId, at: u32, names: &Names) -> String {
        match self.get(d).elements.get(at as usize) {
            Some(&e) => names.str(e).to_string(),
            None => (at + 1).to_string(),
        }
    }

    /// Whether its elements have numbers and no names.
    pub fn is_numbered(&self, d: DimId) -> bool {
        self.get(d).elements.is_empty()
    }

    fn mapping(&self, from: DimId, to: DimId) -> Option<&[(Sym, Sym)]> {
        self.get(from)
            .maps
            .iter()
            .find(|m| m.0 == to)
            .map(|m| &m.1[..])
    }

    /// Whether the first is mapped onto the second.
    pub fn maps_onto(&self, from: DimId, to: DimId) -> bool {
        self.mapping(from, to).is_some()
    }

    /// Whether every element of `child` is on `parent`, or for numbered ones
    /// whether they are declared so.
    pub fn is_within(&self, child: DimId, parent: DimId) -> bool {
        child == parent
            || match (self.is_numbered(child), self.is_numbered(parent)) {
                (false, false) => self
                    .get(child)
                    .elements
                    .iter()
                    .all(|&e| self.positions.contains_key(&(parent, e))),
                (true, true) => {
                    self.get(child).parent == Some(parent) && self.len(child) <= self.len(parent)
                }
                _ => false,
            }
    }

    /// Where each element of `child` is on `parent`, when every one of them is
    /// there.
    pub fn within(&mut self, child: DimId, parent: DimId) -> Option<MapId> {
        let position = |at: u32| match self.get(child).elements.get(at as usize) {
            Some(&e) if child != parent => self.positions[&(parent, e)],
            _ => at,
        };
        let map: Option<Vec<u32>> = self
            .is_within(child, parent)
            .then(|| (0..self.len(child)).map(position).collect());
        map.map(|m| self.intern(m))
    }

    /// The dimension that the elements of `d` have their numbers in, where that
    /// is not `d`: the one it is declared to be a part of.
    pub fn numbers_of(&self, d: DimId) -> Option<DimId> {
        let of = self.get(d).parent.filter(|_| !self.is_numbered(d))?;
        (of != d && self.is_within(d, of)).then_some(of)
    }

    /// The dimension that `d` by its name gives the numbers of: its own, or those
    /// of the one it is declared to be a part of. In a subscript for `on` that
    /// one is counted along `on`, where that has its elements.
    pub fn counted_on(&self, d: DimId, on: Option<DimId>) -> DimId {
        self.numbers_of(d)
            .map_or(d, |of| on.filter(|&on| self.is_within(d, on)).unwrap_or(of))
    }

    /// The largest dimension that `d` is a part of, the first declared of one
    /// size; `d` where there is none, and for a numbered one.
    pub fn whole(&self, d: DimId) -> DimId {
        self.wholes[d.0 as usize]
    }

    fn largest(&self, d: DimId) -> DimId {
        let mut found = d;
        if !self.is_numbered(d) {
            for p in self.ids().filter(|&p| !self.is_numbered(p)) {
                let larger =
                    self.len(p) > self.len(found) || self.len(p) == self.len(found) && p < found;
                if larger && self.is_within(d, p) {
                    found = p;
                }
            }
        }
        found
    }

    /// The target of one of `from`'s mappings that `of` is a part of.
    fn mapped_parent(&self, from: DimId, of: DimId) -> Option<DimId> {
        self.get(from)
            .maps
            .iter()
            .map(|m| m.0)
            .find(|&p| self.is_within(of, p))
    }

    /// The element of `source` that goes with the one of `target` at `at`, by a
    /// mapping between the two in either direction. Of a mapping that lists no
    /// pairs, elements go together in order, if there are as many.
    pub fn translate(&self, source: DimId, target: DimId, at: u32) -> Option<u32> {
        let element = *self.get(target).elements.get(at as usize)?;
        let in_order =
            || (self.len(source) == self.len(target) && !self.is_numbered(source)).then_some(at);
        let onto = self.mapping(source, target).and_then(|pairs| match pairs {
            [] => in_order(),
            _ => pairs
                .iter()
                .find(|p| p.1 == element)
                .and_then(|p| self.positions.get(&(source, p.0)).copied()),
        });
        onto.or_else(|| match self.mapping(target, source)? {
            [] => in_order(),
            pairs => pairs
                .iter()
                .find(|p| p.0 == element)
                .and_then(|p| self.positions.get(&(source, p.1)).copied()),
        })
    }

    fn is_mapped(&self, a: DimId, b: DimId) -> bool {
        self.maps_onto(a, b) || self.maps_onto(b, a)
    }

    /// The element of `source` read from `active`'s at `at`: by a mapping, else
    /// by its name, else by its name on a dimension that `source` maps onto.
    fn read_across(&self, source: DimId, active: DimId, at: u32, names: &Names) -> Option<u32> {
        self.translate(source, active, at)
            .or_else(|| self.same_name(source, active, at, names))
            .or_else(|| {
                let parent = self.mapped_parent(source, active)?;
                self.translate(source, parent, self.same_name(parent, active, at, names)?)
            })
    }

    /// The element of `source` with the name of `active`'s at `at`, or its
    /// number where neither has names.
    fn same_name(&self, source: DimId, active: DimId, at: u32, names: &Names) -> Option<u32> {
        match self.get(active).elements.get(at as usize) {
            Some(&e) => self.position(source, e, names),
            None if self.is_numbered(source) => (at < self.len(source)).then_some(at),
            None => None,
        }
    }

    /// Whether `source` has all that `active` does: every element by its name,
    /// or as many where both are numbered.
    pub fn has_all_of(&self, source: DimId, active: DimId) -> bool {
        let numbered = self.is_numbered(source) && self.is_numbered(active);
        numbered && self.len(active) <= self.len(source) || self.is_within(active, source)
    }

    /// The element of `source` that a subscript naming `spelled` reads at the
    /// one of `active` at `at`: the dimension of the equation it is paired with.
    ///
    /// Vensim's page on mappings (vensim.com/documentation/ref_subscript_mapping.html)
    /// says when one applies: it "is an indication to Vensim that a Subscript that
    /// appears on the right but not the left of an equation has a valid
    /// interpretation". So one that names the equation's own dimension reads each
    /// element by its name, whatever else the two are mapped to, where `source` has
    /// them all: that is asked of the dimension and never of one element after
    /// another. Any other reads by a mapping where there is one, and by a name where
    /// there is none. So where `Younger = [Young, Adult]` is mapped onto
    /// `Older = [Adult, Old]`, both of the older read the one before, as in
    /// test/test-models/tests/subscript_mapping_vensim.
    pub fn read_one(
        &self,
        source: DimId,
        spelled: DimId,
        active: DimId,
        at: u32,
        names: &Names,
    ) -> Option<u32> {
        if spelled != active {
            let at = self.read_across(spelled, active, at, names)?;
            self.same_name(source, spelled, at, names)
        } else if self.has_all_of(source, active) {
            self.same_name(source, active, at, names)
        } else {
            self.read_across(source, active, at, names)
        }
    }

    /// What [`Self::read_one`] gives at each element of `active`. `None` where it
    /// reads none at all.
    pub fn read(
        &mut self,
        source: DimId,
        spelled: DimId,
        active: DimId,
        names: &Names,
    ) -> Option<MapId> {
        if let Some(&m) = self.reads.get(&(source, spelled, active)) {
            return m;
        }
        let one = |at| self.read_one(source, spelled, active, at, names);
        let map: Vec<u32> = (0..self.len(active))
            .map(|at| one(at).unwrap_or(NONE))
            .collect();
        let id = map.iter().any(|&m| m != NONE).then(|| self.intern(map));
        self.reads.insert((source, spelled, active), id);
        id
    }

    /// The id of a map, one for all that are alike.
    pub fn intern(&mut self, map: Vec<u32>) -> MapId {
        self.intern_with(map, None)
    }

    /// The id of what a subscript is worked out to, with whether it is before
    /// the first element at each position: one that reads none is that or past
    /// the last.
    pub fn intern_worked_out(&mut self, map: Vec<u32>, before: Vec<bool>) -> MapId {
        let before = map.contains(&NONE).then_some(before);
        self.intern_with(map, before)
    }

    fn intern_with(&mut self, map: Vec<u32>, before: Option<Vec<bool>>) -> MapId {
        let alike = |(i, m): (usize, &Vec<u32>)| {
            *m == map && self.before.get(&(i as u32)) == before.as_ref()
        };
        let at = self.maps.iter().enumerate().position(alike);
        let at = at.unwrap_or_else(|| {
            let at = self.maps.len();
            self.maps.push(map);
            self.before.extend(before.map(|b| (at as u32, b)));
            at
        });
        MapId(at as u32)
    }

    /// Whether the element that a map gives at a position, where it gives none,
    /// would be before the first one or past the last, if it is known.
    pub fn is_before(&self, m: MapId, at: u32) -> Option<bool> {
        self.before.get(&m.0).map(|before| before[at as usize])
    }

    pub fn map(&self, m: MapId) -> &[u32] {
        &self.maps[m.0 as usize]
    }

    /// Pairs each source axis with a target axis, one to one: first those over
    /// one dimension, then those a mapping relates, then those over numbered
    /// dimensions of one length, then, where any relation will do, those with
    /// the same elements, by name (test/test-models/tests/subscript_switching).
    /// Each rule runs over every axis before the next runs, so that the
    /// stronger relation has the first pick.
    pub fn pair(&self, source: &[DimId], target: &[DimId], how: Pairing) -> Vec<Option<usize>> {
        let mut pairs = vec![None; source.len()];
        let full = how == Pairing::Full;
        for rule in 0..if full { 4 } else { 3 } {
            for (i, &s) in source.iter().enumerate() {
                if pairs[i].is_some() {
                    continue;
                }
                let fits = |t: DimId| match rule {
                    0 => s == t,
                    1 => self.is_mapped(s, t) || full && self.mapped_parent(s, t).is_some(),
                    2 => self.is_numbered(s) && self.is_numbered(t) && self.len(s) == self.len(t),
                    _ => !self.is_numbered(s) && self.len(s) == self.len(t) && self.is_within(t, s),
                };
                pairs[i] =
                    (0..target.len()).find(|&j| !pairs.contains(&Some(j)) && fits(target[j]));
            }
        }
        pairs
    }
}

/// The dimensions of a project with the names of what they have, for what asks of
/// names as text. A name can be in any spelling.
#[derive(Clone, Debug, Default)]
pub struct DimensionsContext {
    names: Names,
    dims: Dims,
}

impl DimensionsContext {
    pub fn from(declared: &[Dimension]) -> DimensionsContext {
        let mut names = Names::default();
        let dims = Dims::new(declared, &mut names);
        DimensionsContext { names, dims }
    }

    /// The dimension of a name.
    pub fn named(&self, name: &str) -> Option<DimId> {
        self.dims.named(self.names.get(name)?)
    }

    /// The canonical name of a dimension.
    pub fn name(&self, d: DimId) -> &str {
        self.names.str(self.dims.name(d))
    }

    /// The place of an element, from 0 on: by its name, or by its number where they
    /// are numbered.
    pub fn position(&self, d: DimId, element: &str) -> Option<u32> {
        if self.dims.is_numbered(d) {
            return self.dims.numbered(d, &canonicalize(element), &self.names);
        }
        self.dims.has(d, self.names.get(element)?)
    }

    /// Whether `name` is an element that is written with its dimension,
    /// `dimension·element`, which means its number wherever it is written.
    pub fn is_qualified_element(&self, name: &str) -> bool {
        self.dims
            .qualified(&canonicalize(name), &self.names)
            .is_some()
    }

    /// [`Dims::maps_onto`].
    pub fn maps_onto(&self, from: DimId, to: DimId) -> bool {
        self.dims.maps_onto(from, to)
    }

    /// [`Dims::has_all_of`].
    pub fn has_all_of(&self, source: DimId, active: DimId) -> bool {
        self.dims.has_all_of(source, active)
    }

    /// [`Dims::pair`].
    pub fn pair(&self, source: &[DimId], target: &[DimId], how: Pairing) -> Vec<Option<usize>> {
        self.dims.pair(source, target, how)
    }

    /// The element of `source` that goes with one of `target` by a mapping between
    /// the two, in either direction ([`Dims::translate`]).
    pub fn translate(
        &self,
        source: DimId,
        target: DimId,
        element: &str,
    ) -> Option<CanonicalElementName> {
        let at = self.position(target, element)?;
        let at = self.dims.translate(source, target, at)?;
        Some(self.element(source, at))
    }

    /// The element of `source` that an equation reads at `element` of its dimension
    /// `active`, by a subscript that names that dimension or by none
    /// ([`Dims::read_one`]).
    pub fn read(
        &self,
        source: DimId,
        active: DimId,
        element: &str,
    ) -> Option<CanonicalElementName> {
        let at = self.position(active, element)?;
        let at = self
            .dims
            .read_one(source, active, active, at, &self.names)?;
        Some(self.element(source, at))
    }

    fn element(&self, d: DimId, at: u32) -> CanonicalElementName {
        CanonicalElementName::from_canonical(&self.dims.element_name(d, at, &self.names))
    }

    /// The number, from 1 on, that the name of `d` stands for as a value, where
    /// `element` is the one that is computed.
    ///
    /// It is the element's in `d`, which is XMILE's rule (1.0, section 3.7.1: a
    /// dimension's name is "bound to (replaced by) their index in that dimension"),
    /// unless `d` is a part of a dimension of a Vensim model: its elements have the
    /// numbers that they have in the whole ([`Dimension::parent`]), or in an index
    /// of an axis over `indexing` along that one, so that `x[Later - 1]` is the
    /// element before whether `x` is over the part or the whole.
    pub fn position_as_a_value(
        &self,
        d: DimId,
        element: &str,
        indexing: Option<DimId>,
    ) -> Option<u32> {
        let along = self.dims.counted_on(d, indexing);
        self.position(along, element).map(|at| at + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::DimensionMapping;

    /// `D = a b c` or `N = 3`, with `of P` for what it is a part of, `-> E` for what it
    /// is mapped to in order, and `-> E: a=x b=y` for by which elements.
    fn of(text: &str) -> DimensionsContext {
        let one = |line: &str| {
            let (name, rest) = line.trim().split_once(" = ").unwrap();
            let mut parts = rest.split(" -> ");
            let first = parts.next().unwrap();
            let (elements, parent) = match first.split_once(" of ") {
                Some((elements, parent)) => (elements, Some(parent.to_string())),
                None => (first, None),
            };
            let names = || elements.split(' ').map(str::to_string).collect();
            let elements = match elements.parse() {
                Ok(n) => DimensionElements::Indexed(n),
                Err(_) => DimensionElements::Named(names()),
            };
            let mapping = |m: &str| {
                let (target, pairs) = m.split_once(": ").unwrap_or((m, ""));
                let pair = |p: &str| {
                    let (a, b) = p.split_once('=').unwrap();
                    (a.to_string(), b.to_string())
                };
                DimensionMapping {
                    target: target.to_string(),
                    element_map: pairs.split_whitespace().map(pair).collect(),
                }
            };
            Dimension {
                name: name.to_string(),
                elements,
                mappings: parts.map(mapping).collect(),
                parent,
            }
        };
        let all: Vec<Dimension> = text.split(';').map(one).collect();
        DimensionsContext::from(&all)
    }

    /// What an equation over `active` reads by the subscript `spelled` of an array
    /// over `source`, element by element.
    fn reads(text: &str, source: &str, spelled: &str, active: &str) -> String {
        let mut all = of(text);
        let [s, p, a] = [source, spelled, active].map(|name| all.named(name).unwrap());
        let name = |all: &DimensionsContext, d, at| all.dims.element_name(d, at, &all.names);
        let map = all.dims.read(s, p, a, &all.names);
        let said = (0..all.dims.len(a)).map(|at| {
            let to = map.map_or(NONE, |map| all.dims.map(map)[at as usize]);
            let to = (to != NONE).then(|| name(&all, s, to));
            // One at a time and by its name, the same.
            if spelled == active {
                let read = all.read(s, a, &name(&all, a, at));
                assert_eq!(read.as_ref().map(|e| e.as_str()), to.as_deref(), "{text}");
            }
            to.unwrap_or("-".to_string())
        });
        said.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn an_element_is_read_by_name_or_across_a_mapping() {
        for (text, want) in [
            // One of the same name, where the source has them all.
            ("D = a b c; E = c a", "c a"),
            ("D = a b c; E = c a b -> D", "c a b"),
            ("D = 5; E = 3", "1 2 3"),
            // By the mapping, whichever of the two has it, and by the pairs it lists.
            ("D = a b; E = x y -> D", "a b"),
            ("D = a b -> E; E = x y", "a b"),
            ("D = a b; E = x y -> D: x=b y=a", "b a"),
            ("D = a b -> E: a=y b=x; E = x y", "b a"),
            ("D = a b; E = x y z -> D: x=a y=a z=b", "a a b"),
            // Both of the older read the one before, though one's name is there.
            ("D = young adult -> E; E = adult old", "young adult"),
            // Before a name that is there too goes the pair, and after it.
            ("D = a both b; E = both x b -> D: both=a x=both", "a both b"),
            // By a dimension that the source is mapped to and this is a part of.
            ("D = x y z -> P; P = p q r; E = q r", "y z"),
            // By nothing: none of the names, a mapping of others or of too few, and one
            // by way of a third dimension.
            ("D = a b; E = x y", "- -"),
            ("D = a b; E = x y -> D: x=a", "a -"),
            ("D = a b; E = x y z -> D", "- - -"),
            ("D = a b; F = f g -> D; E = x y -> F", "- -"),
            ("D = 2; E = x y", "- -"),
            ("D = 2; E = 3", "1 2 -"),
        ] {
            assert_eq!(reads(text, "D", "E", "E"), want, "{text}");
        }
        // By another dimension's name, which is that one's element at each of the
        // equation's.
        let text = "Y = p q r; L = q r p; B = p q r -> L";
        assert_eq!(reads(text, "Y", "B", "L"), "p q r");
        assert_eq!(reads(text, "Y", "L", "L"), "q r p");
    }

    #[test]
    fn dimensions_go_together_by_the_strongest_that_relates_them() {
        for (text, source, over, direct, full) in [
            ("D = a b; E = x y", "D E", "E D", "1 0", "1 0"),
            ("D = a b; E = x y", "D", "E", "-", "-"),
            ("D = a b; E = x y -> D", "D", "E", "0", "0"),
            ("D = a b -> E; E = x y", "D", "E", "0", "0"),
            // The name goes before the mapping, and that before the length.
            ("D = a b -> E; E = x y", "D E", "E", "- 0", "- 0"),
            ("M = 2; N = 2", "M N", "N", "- 0", "- 0"),
            ("M = 2; N = 2; O = 3", "M O", "N", "0 -", "0 -"),
            // One dimension twice is each of it once.
            ("D = a b", "D D", "D D", "0 1", "0 1"),
            ("D = a b", "D D", "D", "0 -", "0 -"),
            // Of the same names in part is not enough, and in another order is for a
            // stock.
            ("D = a b c; E = b c", "D", "E", "-", "-"),
            ("D = a b; E = b a", "D", "E", "-", "0"),
            ("D = a b; E = a b", "D E", "E D", "1 0", "1 0"),
            ("D = x y z -> P; P = p q r; E = q r", "D", "E", "-", "0"),
            // Nor is a third that both are mapped to.
            ("D = a b -> P; E = x y -> P; P = p q", "D", "E", "-", "-"),
        ] {
            let all = of(text);
            let dims = |names: &str| -> Vec<DimId> {
                names.split(' ').map(|n| all.named(n).unwrap()).collect()
            };
            for (how, want) in [(Pairing::Direct, direct), (Pairing::Full, full)] {
                let pairs = all.pair(&dims(source), &dims(over), how);
                let pairs = pairs
                    .iter()
                    .map(|p| p.map_or("-".into(), |at| at.to_string()));
                let pairs = pairs.collect::<Vec<String>>().join(" ");
                assert_eq!(pairs, want, "{text}: {source}");
            }
        }
    }

    #[test]
    fn the_whole_of_a_part_is_the_largest() {
        let all = of("S = b c; T = b c d; D = a b c d; O = d c b a; N = 4");
        for (part, whole) in [("S", "d"), ("T", "d"), ("D", "d"), ("O", "d"), ("N", "n")] {
            assert_eq!(all.name(all.dims.whole(all.named(part).unwrap())), whole);
        }
    }

    #[test]
    fn numbered_elements_are_named_by_their_numbers() {
        let all = of("N = 4; D = a b");
        let n = all.named("N").unwrap();
        for (name, at) in [
            ("1", Some(0)),
            ("4", Some(3)),
            ("n.2", Some(1)),
            ("0", None),
            ("5", None),
            ("x", None),
            ("a", None),
        ] {
            assert_eq!(all.position(n, name), at, "{name}");
        }
        assert_eq!(all.element(n, 2).as_str(), "3");
        assert_eq!(all.position(all.named("d").unwrap(), "B"), Some(1));
    }

    #[test]
    fn an_elements_number_is_in_its_dimension_or_in_the_whole() {
        let all = of("Whole = a b c; Part = b c of Whole; Alone = b c; N = 3");
        for (name, is_one) in [
            ("Part·C", true),
            ("part.b", true),
            ("part·a", false),
            ("nowhere·a", false),
            ("c", false),
            ("n·1", false),
        ] {
            assert_eq!(all.is_qualified_element(name), is_one, "{name}");
        }
        let number = |dim, on: Option<&str>| {
            let on = on.map(|on| all.named(on).unwrap());
            all.position_as_a_value(all.named(dim).unwrap(), "C", on)
        };
        for (dim, want) in [("Part", 3), ("Alone", 2), ("Whole", 3)] {
            assert_eq!(number(dim, None), Some(want), "{dim}");
        }
        // Along the axis that it is an index of, where that has the elements.
        for (on, want) in [("Alone", 2), ("Whole", 3), ("N", 3)] {
            assert_eq!(number("Part", Some(on)), Some(want), "{on}");
        }
        assert!(all.named("WHOLE").is_some() && all.named("a").is_none());
    }
}
