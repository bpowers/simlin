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
//! Which axis of the equation supplies each axis of the name is the engine's
//! pairing (`dimensions::match_axes_partial`), and which element it reads is
//! the engine's too (`DimensionsContext::resolve_mapped_read`), so the text
//! says what the run computes.

use simlin_base::common::{CanonicalDimensionName, CanonicalElementName};
use simlin_base::dimensions::{
    Dimension, DimensionsContext, DirectMappingsOnly, axes_of, match_axes_partial,
};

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
    /// The element of the name's dimension that the left's element reads.
    Element(CanonicalElementName),
}

/// How each axis of a name over `source` is written in an equation of a
/// variable over `over` whose left-hand side is `lhs` (one subscript for each
/// of `over`); `None` for an axis that nothing in `over` pairs with, which the
/// engine reads whole.
pub(super) fn implied_subscripts(
    source: &[Dimension],
    over: &[Dimension],
    lhs: &[LhsSubscript],
    dims: &DimensionsContext,
) -> Vec<Option<Implied>> {
    match_axes_partial(&axes_of(source), &axes_of(over), &DirectMappingsOnly(dims))
        .into_iter()
        .zip(source)
        .map(|(pair, source)| {
            pair.and_then(|(at, _)| Some(implied_at(source, at, &over[at], lhs.get(at)?, dims)))
        })
        .collect()
}

/// How the axis `source` of a name is written where axis `at` of the
/// left-hand side, `subscript` over the dimension `over`, supplies it.
///
/// A dimension of the left that is `source` or a part of it is named as the
/// left names it. Otherwise a mapping pairs the two, and the name's own
/// dimension stands on the right alone, which Vensim reads where that
/// dimension is mapped onto the left's
/// (vensim.com/documentation/ref_subscript_mapping.html). For a mapping
/// declared only the other way Vensim documents no reading; the left's name is
/// written, which this reader and the engine read through the mapping.
pub(super) fn implied_at(
    source: &Dimension,
    at: usize,
    over: &Dimension,
    subscript: &LhsSubscript,
    dims: &DimensionsContext,
) -> Implied {
    match subscript {
        LhsSubscript::Element(element) => dims
            .resolve_mapped_read(source, over, element)
            .map_or(Implied::AsOnTheLeft(at), Implied::Element),
        LhsSubscript::Range(range) => {
            let is_part_of_source = dims
                .get(range)
                .is_some_and(|range| dims.declares_every_element_of(source, range));
            if !is_part_of_source && dims.has_mapping_to(source.canonical_name(), range) {
                Implied::OwnDimension
            } else {
                Implied::AsOnTheLeft(at)
            }
        }
    }
}

#[cfg(test)]
#[path = "implied_subscripts_tests.rs"]
mod implied_subscripts_tests;
