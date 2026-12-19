// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Dimensions, and which element of one a position on another stands for.

use crate::ir::AxisSet;
use crate::names::{Map, Names, PATH, Sym};
use crate::project::{Dimension, Elements};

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
    /// Where each element is on the largest dimension it is on, the first
    /// declared of one size.
    on_largest: Map<Sym, (DimId, u32)>,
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
                Elements::Count(n) => (*n, Vec::new()),
                Elements::Names(v) => (
                    v.len() as u32,
                    v.iter().map(|e| names.sym(e)).collect::<Vec<_>>(),
                ),
            };
            for (at, &e) in elements.iter().enumerate() {
                dims.positions.entry((id, e)).or_insert(at as u32);
                // An element this dimension has twice is where it is first.
                if dims
                    .on_largest
                    .get(&e)
                    .is_none_or(|p| p.0 != id && dims.len(p.0) < len)
                {
                    dims.on_largest.insert(e, (id, at as u32));
                }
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
            for m in &d.maps {
                if let Some(&target) = dims.by_name.get(&names.sym(&m.target)) {
                    let pairs = m
                        .pairs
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
        let text = names.str(e);
        let number = text
            .strip_prefix(names.str(self.name(d)))
            .and_then(|t| t.strip_prefix(PATH))
            .unwrap_or(text);
        let n: u32 = number.parse().ok()?;
        (1..=self.len(d)).contains(&n).then(|| n - 1)
    }

    /// The position `dimension·element` names, which means that number wherever
    /// it is written.
    pub fn qualified(&self, name: Sym, names: &Names) -> Option<u32> {
        let (dim, element) = names.str(name).split_once(PATH)?;
        let d = self.named(names.get(dim)?)?;
        self.positions.get(&(d, names.get(element)?)).copied()
    }

    /// Where a named element is on a dimension, by its name alone.
    pub fn has(&self, d: DimId, element: Sym) -> Option<u32> {
        self.positions.get(&(d, element)).copied()
    }

    /// The position an element's bare name means in a subscript, as a part of
    /// what is worked out there: where it is on the largest dimension that has
    /// it.
    pub fn element(&self, name: Sym) -> Option<u32> {
        self.on_largest.get(&name).map(|p| p.1)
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
    fn translate(&self, source: DimId, target: DimId, at: u32) -> Option<u32> {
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
        self.mapping(a, b).is_some() || self.mapping(b, a).is_some()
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

    /// The element of `source` that a subscript naming `spelled` reads at each
    /// element of `active`, the dimension of the equation it is paired with.
    /// `None` where it reads none at all.
    ///
    /// A subscript that names the equation's own dimension reads each element
    /// by its name where `source` has them all. Any other reads by a mapping
    /// where there is one. Where there is neither, there is nothing to read.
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
        let numbered = self.is_numbered(source)
            && self.is_numbered(active)
            && self.len(active) <= self.len(source);
        let by_name = spelled == active && (numbered || self.is_within(active, source));
        let one = |at: u32| {
            if by_name {
                self.same_name(source, active, at, names)
            } else if spelled == active {
                self.read_across(source, active, at, names)
            } else {
                self.same_name(
                    source,
                    spelled,
                    self.read_across(spelled, active, at, names)?,
                    names,
                )
            }
        };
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
        // The targets are an equation's dimensions, of which a set has room for
        // the most there can be.
        let mut used: AxisSet = 0;
        let full = how == Pairing::Full;
        for rule in 0..if full { 4 } else { 3 } {
            for (pair, &s) in pairs.iter_mut().zip(source).filter(|p| p.0.is_none()) {
                let fits = |t: DimId| match rule {
                    0 => s == t,
                    1 => self.is_mapped(s, t) || full && self.mapped_parent(s, t).is_some(),
                    2 => self.is_numbered(s) && self.is_numbered(t) && self.len(s) == self.len(t),
                    _ => !self.is_numbered(s) && self.len(s) == self.len(t) && self.is_within(t, s),
                };
                if let Some(j) = (0..target.len()).find(|&j| used >> j & 1 == 0 && fits(target[j]))
                {
                    *pair = Some(j);
                    used |= 1 << j;
                }
            }
        }
        pairs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Mapping;

    /// `D = a b c`, `E = x y z`, or `N = 4`.
    fn dims(text: &str) -> (Dims, Names) {
        let of = |line: &str| {
            let (name, rest) = line.split_once(" = ").unwrap();
            let (elements, maps) = rest
                .split_once(" -> ")
                .map_or((rest, Vec::new()), |(e, m)| {
                    let (target, pairs) = m.split_once(':').unwrap_or((m, ""));
                    let pairs = pairs.split_whitespace().map(|p| p.split_once('=').unwrap());
                    let pairs = pairs.map(|(a, b)| (a.to_string(), b.to_string())).collect();
                    (
                        e,
                        vec![Mapping {
                            target: target.to_string(),
                            pairs,
                        }],
                    )
                });
            let elements = match elements.parse() {
                Ok(n) => Elements::Count(n),
                Err(_) => {
                    Elements::Names(elements.split_whitespace().map(str::to_string).collect())
                }
            };
            Dimension {
                name: name.to_string(),
                elements,
                maps,
                parent: None,
            }
        };
        let mut names = Names::default();
        let declared: Vec<Dimension> = text.lines().map(|l| of(l.trim())).collect();
        (Dims::new(&declared, &mut names), names)
    }

    /// What an equation over `active` reads by the subscript `spelled` of an
    /// array over `source`, from 1 on.
    fn read(text: &str, source: &str, spelled: &str, active: &str) -> Vec<Option<u32>> {
        let (mut d, mut names) = dims(text);
        let [s, p, a] = [source, spelled, active].map(|n| d.named(names.sym(n)).unwrap());
        let len = d.len(a) as usize;
        let map = d.read(s, p, a, &names);
        map.map_or(vec![None; len], |m| {
            d.map(m)
                .iter()
                .map(|&e| (e != NONE).then(|| e + 1))
                .collect()
        })
    }

    #[test]
    fn a_part_reads_by_name_and_a_mapping_by_its_pairs() {
        let of = |v: [u32; 3]| v.map(|n| (n > 0).then_some(n)).to_vec();
        assert_eq!(read("D = a b c\nS = c a b", "D", "S", "S"), of([3, 1, 2]));
        assert_eq!(
            read("D = a b c\nE = x y z -> D: x=c y=a z=b", "D", "E", "E"),
            of([3, 1, 2])
        );
        assert_eq!(
            read("D = a b c\nE = x y z -> D: x=c y=a z=b", "E", "E", "D"),
            of([2, 3, 1])
        );
        assert_eq!(
            read("D = a b c\nE = x y z -> D", "D", "E", "E"),
            of([1, 2, 3])
        );
        assert_eq!(read("D = a b c\nE = x y z", "D", "E", "E"), of([0, 0, 0]));
        assert_eq!(read("M = 5\nN = 3", "M", "N", "N"), of([1, 2, 3]));
        // Of some it has the name, and a mapping says what the others are.
        assert_eq!(
            read("D = a b c\nS = b c q -> D: q=a", "D", "S", "S"),
            of([2, 3, 1])
        );
        // By way of what it maps onto: S is a part of D, which E maps onto.
        assert_eq!(
            read("D = a b c d\nS = b c d\nE = x y z w -> D", "E", "S", "S"),
            of([2, 3, 4])
        );
        // Another dimension's name, which is that one's element at each of the
        // equation's.
        assert_eq!(
            read("Y = p q r\nL = q r p\nB = p q r -> L", "Y", "B", "L"),
            of([1, 2, 3])
        );
    }

    #[test]
    fn the_whole_of_a_part_is_the_largest() {
        let (d, mut names) = dims("S = b c\nT = b c d\nD = a b c d\nO = d c b a\nN = 4");
        let mut whole = |n: &str| {
            names
                .str(d.name(d.whole(d.named(names.get(n).unwrap()).unwrap())))
                .to_string()
        };
        assert_eq!(
            ["S", "T", "D", "O", "N"].map(&mut whole),
            ["d", "d", "d", "d", "n"]
        );
        let c = names.sym("c");
        assert_eq!(d.element(c), Some(2));
        let qualified = names.sym("t.c");
        assert_eq!(d.qualified(qualified, &names), Some(1));
    }

    #[test]
    fn numbered_elements_are_named_by_their_numbers() {
        let (d, mut names) = dims("N = 4");
        let n = d.named(names.sym("N")).unwrap();
        for (name, at) in [
            ("1", Some(0)),
            ("4", Some(3)),
            ("n.2", Some(1)),
            ("0", None),
            ("5", None),
            ("x", None),
        ] {
            let e = names.sym(name);
            assert_eq!(d.position(n, e, &names), at, "{name}");
        }
        assert_eq!(d.element_name(n, 2, &names), "3");
    }

    #[test]
    fn the_stronger_relation_picks_first() {
        let (d, mut names) = dims("D = a b\nE = x y -> D\nF = a b\nG = u v\nM = 3\nN = 3");
        let mut pair = |source: &str, target: &str, how| {
            let mut ids = |s: &str| {
                s.chars()
                    .map(|c| d.named(names.sym(&c.to_string())).unwrap())
                    .collect::<Vec<_>>()
            };
            let (s, t) = (ids(source), ids(target));
            d.pair(&s, &t, how)
                .iter()
                .map(|p| p.map_or('-', |p| char::from(b'0' + p as u8)))
                .collect::<String>()
        };
        for (source, target, direct, full) in [
            ("ED", "DE", "10", "10"),
            ("E", "GD", "1", "1"),
            ("DD", "DD", "01", "01"),
            ("DD", "D", "0-", "0-"),
            ("M", "GN", "1", "1"),
            ("F", "D", "-", "0"),
            ("G", "D", "-", "-"),
            ("DF", "FD", "10", "10"),
        ] {
            assert_eq!(
                pair(source, target, Pairing::Direct),
                direct,
                "{source} {target}"
            );
            assert_eq!(
                pair(source, target, Pairing::Full),
                full,
                "{source} {target}"
            );
        }
    }
}
