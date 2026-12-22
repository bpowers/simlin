// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The subscripts a name stands for where an equation leaves them out.
//!
//! A stock lists its flows by name alone, and XMILE prefers an equation whose
//! arrays name no subscripts where they would all be the equation's own
//! dimensions (XMILE 1.0 section 3.7.1). Vensim's files always write
//! them: every one in the corpus names the subscripts of every arrayed
//! variable it reads (`subscript_rule::arrayed_names_without_subscripts`). So
//! the writer writes the ones the name stands for, and the reader takes a
//! flow written with them for the stock's own.
//!
//! Only where a subscript says what the engine reads is one written. A
//! subscript that says anything else changes what the model computes, and a name
//! left as it was does not.

use simlin_base::common::{CanonicalDimensionName, CanonicalElementName};
use simlin_base::dimensions::{DimId, DimensionsContext, Pairing};
use simlin_base::function::ArgKind;

/// One subscript of a left-hand side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LhsSubscript {
    /// A dimension: the variable's own on this axis, or a subrange of it.
    Range(CanonicalDimensionName),
    Element(CanonicalElementName),
}

/// How one axis of a name is written under a left-hand side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Implied {
    /// As the left-hand side writes this axis of its own.
    AsOnTheLeft(usize),
    /// The name's own dimension on the axis, which is mapped onto the left's.
    OwnDimension,
    /// The element of that dimension mapped onto the left's element.
    Element(CanonicalElementName),
    /// Every element of the axis, `Dim!`.
    Whole,
}

/// How each axis of a name over `source` is written in an equation of a
/// variable over `over` whose left-hand side is `lhs`, one subscript for each of
/// `over`.
///
/// The axes are paired as the engine pairs them. One is written only where the
/// left's own dimension or element is in the name's, or the name's dimension is
/// mapped onto the left's (which is then on the right alone, as Vensim reads it:
/// vensim.com/documentation/ref_subscript_mapping.html). An axis that pairs with
/// none is read whole by a call that takes an array (`argument`), and elsewhere
/// is not read at all. The engine reads a name by a mapping declared the other way
/// too, and no subscript says that. None is for the name as a whole.
pub(super) fn implied_subscripts(
    source: &[DimId],
    over: &[DimId],
    lhs: &[LhsSubscript],
    argument: ArgKind,
    dims: &DimensionsContext,
) -> Option<Vec<Implied>> {
    // An array where one value belongs goes with the equation's dimensions by any
    // relation there is, and one that a call goes through by the plain ones.
    let of_one_value = argument == ArgKind::Scalar;
    let how = match of_one_value {
        true => Pairing::Full,
        false => Pairing::Direct,
    };
    dims.pair(source, over, how)
        .iter()
        .zip(source)
        .map(|(pair, &axis)| {
            let Some(at) = *pair else {
                return (!of_one_value).then_some(Implied::Whole);
            };
            if dims.has_all_of(axis, over[at]) {
                return Some(Implied::AsOnTheLeft(at));
            }
            // Its own name stands for one axis of the left, so for one of its.
            let is_the_only =
                |all: &[DimId], times| all.iter().filter(|dim| **dim == axis).count() == times;
            let maps = dims.maps_onto(axis, over[at]);
            if !maps || !is_the_only(source, 1) || !is_the_only(over, 0) {
                return None;
            }
            match lhs.get(at)? {
                LhsSubscript::Element(element) => dims
                    .read(axis, over[at], element.as_str())
                    .map(Implied::Element),
                // A part of the left's dimension is not what the mapping is onto.
                LhsSubscript::Range(range) => {
                    (range.as_str() == dims.name(over[at])).then_some(Implied::OwnDimension)
                }
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "implied_subscripts_tests.rs"]
mod implied_subscripts_tests;
