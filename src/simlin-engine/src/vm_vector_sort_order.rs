// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Genuine-Vensim VECTOR SORT ORDER and VECTOR RANK opcode evaluation.
//!
//! Extracted from `vm.rs` (a sibling module purely for the per-file line
//! cap, like `vm_vector_elm_map`). The hot interpreter loop dispatches
//! `Opcode::VectorSortOrder` and `Opcode::Rank` straight here.

use smallvec::SmallVec;

use crate::bytecode::{ByteCodeContext, RuntimeView, TempId};
use crate::vm::{ChunkRegions, Vm, increment_indices};

/// Genuine-Vensim VECTOR SORT ORDER.
///
/// Ranks WITHIN each currently-iterated source slice (per-row), 0-based:
/// the last-declared (innermost) dimension is the axis being sorted, and
/// every assignment of the outer dimensions selects an independent row.
/// For each row, result position `j` holds the 0-based source index --
/// *within that row* (`[0, inner)`, `inner = |last dim|`) -- of the row's
/// `j`-th element in sorted order. `direction == 1` sorts ascending,
/// otherwise descending. Ties keep stable source order (Rust's stable
/// `sort_by`); genuine Vensim leaves tie-breaking unspecified, so this does
/// not contradict it. The per-row result is therefore a valid index
/// permutation of `[0, inner)` -- a downstream `VECTOR ELM MAP` cannot read
/// out of bounds on a well-formed model.
///
/// Results are written to `temp_storage` in the view's row-major logical
/// order (the last dim varies fastest), so a contiguous block of `inner`
/// slots is exactly one row; reads use `flat_offset` so physically strided
/// or sparse source views are handled correctly.
///
/// A 1-D (effectively single-row) view is the degenerate case where the
/// row IS the whole view, so its in-row ranks equal the whole-view ranks --
/// byte-identical to the AC5 / Phase 4 single-row 0-based output it
/// generalizes. (GH #585: the prior implementation ranked over the whole
/// flattened view and emitted absolute flat indices, so for a multi-row
/// `[COP,Target]` source the non-first rows got global offsets like
/// `[18,19,20]` instead of the in-row ranks `[0,1,2]`, which then indexed a
/// single-column ELM MAP source out of bounds.)
///
/// Ground truth for the 0-based (not 1-based) convention: real Vensim DSS
/// 7.3.4 reference output `test/test-models/tests/vector_order/output.tab`
/// (`SORT ORDER[*]` ranges over `0..n-1` and contains `0`, impossible for a
/// 1-based permutation) and Ventana's official VECTOR SORT ORDER reference.
/// (RANK is a distinct, correctly 1-based opcode, per the same file.)
pub fn vector_sort_order(
    input_view: &RuntimeView,
    direction: i32,
    write_temp_id: TempId,
    regions: ChunkRegions<'_>,
    temp_storage: &mut [f64],
    context: &ByteCodeContext,
) {
    let out = context.temp_offsets[write_temp_id as usize];
    let done = each_sorted_row(
        input_view,
        direction == 1,
        regions,
        temp_storage,
        context,
        |temps, row, place, element| temps[out + row + place] = element as f64,
    );
    if !done {
        Vm::fill_temp_nan(temp_storage, context, write_temp_id);
    }
}

/// `RANK`, which is Vensim's `VECTOR RANK`: where each element stands, from 1,
/// among its row -- the last dimension, once for each element of the others.
/// Its run in `test/test-models/tests/vector_order` ranks `revenue2B[Region,
/// company]` over the companies of each region, and `revenue2A[company, Region]`
/// over the regions of each company.
///
/// Any direction above 0 is ascending, by Vensim's documentation of the
/// function (GH #1026); the run has 1 and 0. Ties keep the order of the source,
/// as in [`vector_sort_order`]. XMILE's own `RANK(A, n)` is another function.
pub fn vector_rank(
    input_view: &RuntimeView,
    direction: f64,
    write_temp_id: TempId,
    regions: ChunkRegions<'_>,
    temp_storage: &mut [f64],
    context: &ByteCodeContext,
) {
    let out = context.temp_offsets[write_temp_id as usize];
    let done = each_sorted_row(
        input_view,
        direction > 0.0,
        regions,
        temp_storage,
        context,
        |temps, row, place, element| temps[out + row + element] = (place + 1) as f64,
    );
    if !done {
        Vm::fill_temp_nan(temp_storage, context, write_temp_id);
    }
}

/// Sort each row of `input_view` and give `write` what it found: the temps, the
/// row's first slot, and each place in sorted order with the element of the row
/// that has it, both from 0. `false`, and nothing written, for a view of no
/// element.
fn each_sorted_row(
    input_view: &RuntimeView,
    ascending: bool,
    regions: ChunkRegions<'_>,
    temp_storage: &mut [f64],
    context: &ByteCodeContext,
    write: impl Fn(&mut [f64], usize, usize, usize),
) -> bool {
    if !input_view.is_valid {
        return false;
    }
    let size = input_view.size();
    let n_dims = input_view.dims.len();
    // The innermost (last-declared) dimension is the sorted axis; outer dims
    // select independent rows. A scalar view (n_dims == 0) has no axis to sort
    // and is one row.
    let inner = if n_dims == 0 {
        size
    } else {
        input_view.dims[n_dims - 1] as usize
    };

    // Iterate in row-major logical order (last dim fastest). Each contiguous
    // block of `inner` iterations is one row.
    let mut indices: SmallVec<[u16; 4]> = smallvec::smallvec![0; n_dims];
    let mut row: SmallVec<[(f64, usize); 32]> = SmallVec::with_capacity(inner.max(1));
    let mut first = 0usize;
    while first < size {
        row.clear();
        for element in 0..inner {
            let flat_off = input_view.flat_offset(&indices);
            let val = Vm::read_view_element(input_view, flat_off, regions, temp_storage, context);
            row.push((val, element));
            increment_indices(&mut indices, &input_view.dims);
        }

        if ascending {
            row.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            row.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        }

        for (place, &(_, element)) in row.iter().enumerate() {
            write(temp_storage, first, place, element);
        }
        first += inner;
    }
    true
}
