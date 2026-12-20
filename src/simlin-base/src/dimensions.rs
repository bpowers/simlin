// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the dimensions of a project have to do with each other, for what reads and
//! writes equations as text: which subscripts a name without any stands for, and which
//! element of a variable one of them reads.
//!
//! A run is by simlin-compiler's own rules (`dims.rs` there), and these say the same: a
//! file that is written by others holds another model.

use crate::common::{CanonicalDimensionName, CanonicalElementName, IdentMap, canonicalize};
use crate::datamodel;

/// A dimension with its names in canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dimension {
    name: CanonicalDimensionName,
    len: usize,
    /// The place of each element, from 0 on; None for a dimension of numbered ones.
    places: Option<IdentMap<CanonicalElementName, usize>>,
    /// The elements by their places, none for numbered ones.
    elements: Vec<CanonicalElementName>,
    /// The dimensions it is mapped to, each with which of its elements goes with which
    /// of the other's; none listed where they go together in order. Numbered elements
    /// have no names to map.
    maps: Vec<(CanonicalDimensionName, Vec<ElementPair>)>,
    /// The dimension it is declared to be a part of.
    parent: Option<CanonicalDimensionName>,
}

type ElementPair = (CanonicalElementName, CanonicalElementName);

impl Dimension {
    /// The canonical dimension name
    pub fn canonical_name(&self) -> &CanonicalDimensionName {
        &self.name
    }

    fn is_numbered(&self) -> bool {
        self.places.is_none()
    }

    /// The place of an element, from 0 on: by its name, or by its number where they are
    /// numbered.
    pub fn get_offset(&self, element: &CanonicalElementName) -> Option<usize> {
        match &self.places {
            Some(places) => places.get(element).copied(),
            None => {
                let number: usize = element.as_str().parse().ok()?;
                (1..=self.len).contains(&number).then(|| number - 1)
            }
        }
    }

    fn mapping(&self, to: &Dimension) -> Option<&[ElementPair]> {
        let found = self.maps.iter().find(|(target, _)| *target == to.name);
        found.map(|(_, pairs)| &pairs[..])
    }
}

impl From<&datamodel::Dimension> for Dimension {
    fn from(dim: &datamodel::Dimension) -> Dimension {
        let element = |name: &String| CanonicalElementName::from_raw(name);
        let name = CanonicalDimensionName::from_raw(&dim.name);
        let parent = dim.parent.as_ref();
        let parent = parent.map(|parent| CanonicalDimensionName::from_raw(parent));
        match &dim.elements {
            datamodel::DimensionElements::Indexed(size) => Dimension {
                name,
                len: *size as usize,
                places: None,
                elements: Vec::new(),
                maps: Vec::new(),
                parent,
            },
            datamodel::DimensionElements::Named(names) => {
                let elements: Vec<_> = names.iter().map(element).collect();
                let places = elements.iter().enumerate().map(|(at, e)| (e.clone(), at));
                let maps = dim.mappings.iter().map(|m| {
                    let pairs = m.element_map.iter().map(|(a, b)| (element(a), element(b)));
                    (CanonicalDimensionName::from_raw(&m.target), pairs.collect())
                });
                Dimension {
                    name,
                    len: elements.len(),
                    places: Some(places.collect()),
                    maps: maps.collect(),
                    elements,
                    parent,
                }
            }
        }
    }
}

/// What reads a variable without subscripts, which decides which of its dimensions go
/// with which of the equation's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// An equation.
    Reference,
    /// A stock, which lists its flows by their names: also a dimension that is mapped
    /// to one that the stock's is a part of.
    Flow,
}

/// A project's dimensions.
#[derive(Debug, Clone, Default)]
pub struct DimensionsContext {
    dimensions: IdentMap<CanonicalDimensionName, Dimension>,
}

impl DimensionsContext {
    pub fn from(dimensions: &[datamodel::Dimension]) -> DimensionsContext {
        let dimensions = dimensions.iter().map(Dimension::from);
        DimensionsContext {
            dimensions: dimensions.map(|dim| (dim.name.clone(), dim)).collect(),
        }
    }

    /// Get a dimension by its canonical name
    pub fn get(&self, name: &CanonicalDimensionName) -> Option<&Dimension> {
        self.dimensions.get(name)
    }

    /// The dimension of a name that may not be in canonical form.
    pub fn get_by_raw_name(&self, name: &str) -> Option<&Dimension> {
        self.dimensions.get(canonicalize(name).as_ref())
    }

    pub fn is_dimension_name(&self, name: &str) -> bool {
        self.get_by_raw_name(name).is_some()
    }

    /// The number, from 1 on, of an element that is written with its dimension,
    /// `dimension·element`: what that means wherever it is written.
    pub fn lookup(&self, element: &str) -> Option<u32> {
        let (dimension, element) = element.split_once('·')?;
        let places = self.get_by_raw_name(dimension)?.places.as_ref()?;
        let at = places.get(canonicalize(element).as_ref())?;
        Some(*at as u32 + 1)
    }

    /// Whether the first is mapped to the second.
    pub fn has_mapping_to(
        &self,
        dim_name: &CanonicalDimensionName,
        target: &CanonicalDimensionName,
    ) -> bool {
        let (from, to) = (self.get(dim_name), self.get(target));
        from.zip(to).is_some_and(|(a, b)| a.mapping(b).is_some())
    }

    /// The element of `source` that goes with one of `target` by a mapping between the
    /// two, in either direction. Of a mapping that lists no pairs, elements go together
    /// in order, if there are as many.
    pub fn translate_via_mapping(
        &self,
        source: &CanonicalDimensionName,
        target: &CanonicalDimensionName,
        element: &CanonicalElementName,
    ) -> Option<CanonicalElementName> {
        translate(self.get(source)?, self.get(target)?, element)
    }

    /// The element of `source_axis` that an equation reads at `active_element` of its
    /// dimension `active_dim`, by a subscript that names that dimension or by none.
    ///
    /// Vensim's page on mappings (vensim.com/documentation/ref_subscript_mapping.html)
    /// says when one applies: it "is an indication to Vensim that a Subscript that
    /// appears on the right but not the left of an equation has a valid
    /// interpretation". A name that is on both sides reads each element by its own name,
    /// whatever else the two are mapped to.
    ///
    /// The name decides only where `source_axis` has every element of `active_dim`, for
    /// the dimension and never one element after another. Where some element is missing
    /// each reads across the two: by a mapping, else by its name, else by its name on a
    /// dimension that `source_axis` is mapped to. So where `Younger = [Young, Adult]`
    /// is mapped to `Older = [Adult, Old]`, both of the older read the one before, as in
    /// test/test-models/tests/subscript_mapping_vensim.
    pub fn resolve_mapped_read(
        &self,
        source_axis: &Dimension,
        active_dim: &Dimension,
        active_element: &CanonicalElementName,
    ) -> Option<CanonicalElementName> {
        let by_name = |on: &Dimension| {
            let is_there = on.get_offset(active_element).is_some();
            is_there.then(|| active_element.clone())
        };
        if self.declares_every_element_of(source_axis, active_dim) {
            return by_name(source_axis);
        }
        translate(source_axis, active_dim, active_element)
            .or_else(|| by_name(source_axis))
            .or_else(|| {
                let parent = self.mapped_parent(source_axis, active_dim)?;
                translate(source_axis, parent, &by_name(parent)?)
            })
    }

    /// Whether `source_axis` has every element of `active_dim`: by their names, or as
    /// many where both are numbered.
    pub fn declares_every_element_of(
        &self,
        source_axis: &Dimension,
        active_dim: &Dimension,
    ) -> bool {
        source_axis.name == active_dim.name
            || match (source_axis.is_numbered(), active_dim.is_numbered()) {
                (true, true) => active_dim.len <= source_axis.len,
                _ => is_within(active_dim, source_axis),
            }
    }

    /// A dimension that `from` is mapped to and that `of` is a part of.
    fn mapped_parent(&self, from: &Dimension, of: &Dimension) -> Option<&Dimension> {
        let mut targets = from.maps.iter().filter_map(|(target, _)| self.get(target));
        targets.find(|target| is_within(of, target))
    }

    /// The number, from 1 on, that the name of `dim` stands for as a value, where
    /// `element` is the one that is computed.
    ///
    /// It is the element's in `dim`, which is XMILE's rule (1.0, section 3.7.1: a
    /// dimension's name is "bound to (replaced by) their index in that dimension"),
    /// unless `dim` is a part of a dimension of a Vensim model: its elements have the
    /// numbers that they have in the whole (`datamodel::Dimension::parent`), or in an
    /// index of an axis over `indexing` along that one, so that `x[Later - 1]` is the
    /// element before whether `x` is over the part or the whole.
    pub fn position_as_a_value(
        &self,
        dim: &Dimension,
        element: &CanonicalElementName,
        indexing: Option<&CanonicalDimensionName>,
    ) -> Option<usize> {
        let along = |name| self.get(name).and_then(|dim| dim.get_offset(element));
        let whole = dim.parent.as_ref().filter(|_| !dim.is_numbered());
        let in_whole = whole.and_then(|whole| indexing.and_then(along).or_else(|| along(whole)));
        let at = in_whole.or_else(|| dim.get_offset(element));
        at.map(|at| at + 1)
    }

    /// Which of the dimensions that an equation is `over` each of a variable's goes with
    /// where it is read without subscripts, one to one: first those that are one
    /// dimension, then those that a mapping relates, then numbered ones of one length.
    /// Each rule is asked of every dimension before the next one is, so that the
    /// stronger relation has the first pick.
    pub fn pair(
        &self,
        source: &[Dimension],
        over: &[Dimension],
        how: Pairing,
    ) -> Vec<Option<usize>> {
        let is_mapped = |s: &Dimension, t: &Dimension| {
            let by_a_part = || how == Pairing::Flow && self.mapped_parent(s, t).is_some();
            s.mapping(t).is_some() || t.mapping(s).is_some() || by_a_part()
        };
        let as_many =
            |s: &Dimension, t: &Dimension| s.is_numbered() && t.is_numbered() && s.len == t.len;
        let fits = |rule: u32, s: &Dimension, t: &Dimension| match rule {
            0 => s.name == t.name,
            1 => is_mapped(s, t),
            _ => as_many(s, t),
        };
        let mut pairs: Vec<Option<usize>> = vec![None; source.len()];
        for rule in 0..3 {
            for (k, s) in source.iter().enumerate() {
                if pairs[k].is_none() {
                    let free =
                        |at: &usize| !pairs.contains(&Some(*at)) && fits(rule, s, &over[*at]);
                    pairs[k] = (0..over.len()).find(free);
                }
            }
        }
        pairs
    }
}

/// Whether every element of `part` is in `whole` by its name, or for numbered ones
/// whether it is declared to be a part of it.
fn is_within(part: &Dimension, whole: &Dimension) -> bool {
    match &whole.places {
        Some(places) => !part.is_numbered() && part.elements.iter().all(|e| places.contains_key(e)),
        None => {
            part.is_numbered() && part.parent.as_ref() == Some(&whole.name) && part.len <= whole.len
        }
    }
}

/// [`DimensionsContext::translate_via_mapping`].
fn translate(
    source: &Dimension,
    target: &Dimension,
    element: &CanonicalElementName,
) -> Option<CanonicalElementName> {
    let in_order = || {
        let at = *target.places.as_ref()?.get(element)?;
        source.elements.get(at).filter(|_| source.len == target.len)
    };
    let onto = source.mapping(target).and_then(|pairs| match pairs {
        [] => in_order(),
        _ => pairs.iter().find(|(_, t)| t == element).map(|(s, _)| s),
    });
    let from = || match target.mapping(source)? {
        [] => in_order(),
        pairs => pairs.iter().find(|(t, _)| t == element).map(|(_, s)| s),
    };
    onto.or_else(from).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
                Ok(n) => datamodel::DimensionElements::Indexed(n),
                Err(_) => datamodel::DimensionElements::Named(names()),
            };
            let mapping = |m: &str| {
                let (target, pairs) = m.split_once(": ").unwrap_or((m, ""));
                let pair = |p: &str| {
                    let (a, b) = p.split_once('=').unwrap();
                    (a.to_string(), b.to_string())
                };
                datamodel::DimensionMapping {
                    target: target.to_string(),
                    element_map: pairs.split_whitespace().map(pair).collect(),
                }
            };
            datamodel::Dimension {
                name: name.to_string(),
                elements,
                mappings: parts.map(mapping).collect(),
                parent,
            }
        };
        let all: Vec<datamodel::Dimension> = text.split(';').map(one).collect();
        DimensionsContext::from(&all)
    }

    fn named<'a>(all: &'a DimensionsContext, name: &str) -> &'a Dimension {
        all.get_by_raw_name(name).unwrap()
    }

    /// What an equation over `E` reads of a variable over `D`, element by element.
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
            let all = of(text);
            let (source, active) = (named(&all, "D"), named(&all, "E"));
            let element = |at: usize| match active.elements.get(at) {
                Some(e) => e.clone(),
                None => CanonicalElementName::from_raw(&(at + 1).to_string()),
            };
            let read = |at| all.resolve_mapped_read(source, active, &element(at));
            let got = (0..active.len).map(read);
            let got = got.map(|e| e.map_or("-".to_string(), |e| e.as_str().to_string()));
            assert_eq!(got.collect::<Vec<_>>().join(" "), want, "{text}");
        }
    }

    #[test]
    fn dimensions_go_together_by_the_strongest_that_relates_them() {
        for (text, source, over, reference, flow) in [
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
            // Of the same names, in part or in another order, is not enough.
            ("D = a b c; E = b c", "D", "E", "-", "-"),
            ("D = a b; E = b a", "D", "E", "-", "-"),
            ("D = x y z -> P; P = p q r; E = q r", "D", "E", "-", "0"),
            // Nor is a third that both are mapped to.
            ("D = a b -> P; E = x y -> P; P = p q", "D", "E", "-", "-"),
        ] {
            let all = of(text);
            let dims = |names: &str| -> Vec<Dimension> {
                let names = names.split(' ');
                names.map(|n| named(&all, n).clone()).collect()
            };
            for (how, want) in [(Pairing::Reference, reference), (Pairing::Flow, flow)] {
                let pairs = all.pair(&dims(source), &dims(over), how);
                let pairs = pairs
                    .iter()
                    .map(|p| p.map_or("-".into(), |at| at.to_string()));
                assert_eq!(
                    pairs.collect::<Vec<String>>().join(" "),
                    want,
                    "{text}: {source}"
                );
            }
        }
    }

    #[test]
    fn an_elements_number_is_in_its_dimension_or_in_the_whole() {
        let all = of("Whole = a b c; Part = b c of Whole; Alone = b c; N = 3");
        assert_eq!(all.lookup("Part·C"), Some(2));
        for name in ["part·a", "nowhere·a", "c", "n·1"] {
            assert_eq!(all.lookup(name), None, "{name}");
        }
        let c = CanonicalElementName::from_raw("C");
        for (dim, number) in [("Part", 3), ("Alone", 2), ("Whole", 3)] {
            let dim = named(&all, dim);
            assert_eq!(all.position_as_a_value(dim, &c, None), Some(number));
        }
        // Along the axis that it is an index of, where that has the element.
        for (on, number) in [("Alone", 2), ("Whole", 3), ("N", 3)] {
            let on = CanonicalDimensionName::from_raw(on);
            let counted = all.position_as_a_value(named(&all, "Part"), &c, Some(&on));
            assert_eq!(counted, Some(number));
        }
        assert!(all.is_dimension_name("WHOLE") && !all.is_dimension_name("a"));
    }
}
