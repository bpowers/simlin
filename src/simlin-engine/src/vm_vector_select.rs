// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What Vensim's VECTOR SELECT makes of the elements it selects.

use smallvec::SmallVec;

use crate::vm::is_truthy;

/// Combine the `(selection, value)` pairs whose selection is not zero by
/// `action`, or `missing` when there is none.
///
/// The selection is a weight, not only a flag. Actions 0 to 4 combine
/// selection times value: their sum, product, least, greatest and mean. 5 is
/// the product of the values raised to their selections, and 6 to 10 combine
/// the values alone as 0 to 4 combine the weighted ones. The rule is read off
/// a Vensim DSS 9.2.4 run, `test/test-models/tests/vector_select/output.tab`,
/// and gives all 1,840 of its values. An action Vensim's run does not use is
/// not a number.
///
/// The caller has laid both arrays out over the same elements, every
/// combination of the dimensions either ranges over
/// (`compiler::array_operand`).
pub fn vector_select(pairs: impl Iterator<Item = (f64, f64)>, action: i32, missing: f64) -> f64 {
    let picked: SmallVec<[f64; 32]> = pairs
        .filter(|(selection, _)| is_truthy(*selection))
        .map(|(selection, value)| match action {
            0..=4 => selection * value,
            5 => value.powf(selection),
            _ => value,
        })
        .collect();
    if picked.is_empty() {
        return missing;
    }
    let values = picked.iter().copied();
    match action {
        0 | 6 => values.sum(),
        1 | 5 | 7 => values.product(),
        2 | 8 => values.fold(f64::INFINITY, f64::min),
        3 | 9 => values.fold(f64::NEG_INFINITY, f64::max),
        4 | 10 => values.sum::<f64>() / picked.len() as f64,
        _ => f64::NAN,
    }
}
