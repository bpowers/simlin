// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Analysis functions (loops, links and their scores)

import { getExports, getMemory } from '@simlin/engine/internal/wasm';
import { free, wasmToString, allocOutPtr, readOutPtr, readFloat64Array, copyToWasm } from './memory';
import {
  SimlinModelPtr,
  SimlinSimPtr,
  SimlinLoopsPtr,
  SimlinLinksPtr,
  SimlinLinkPolarity,
  SimlinLoopPolarity,
  Link,
  Links,
  Loop,
  Loops,
} from './types';
import {
  simlin_error_free,
  simlin_error_get_code,
  simlin_error_get_message,
  readAllErrorDetails,
  SimlinError,
} from './error';

/** Calls a function that gives a structure, or an error through its last argument. */
function callForPtr(name: string, ...args: number[]): number {
  const fn = getExports()[name] as (...args: number[]) => number;
  const outErrPtr = allocOutPtr();
  try {
    const result = fn(...args, outErrPtr);
    const errPtr = readOutPtr(outErrPtr);

    if (errPtr !== 0) {
      const code = simlin_error_get_code(errPtr);
      const message = simlin_error_get_message(errPtr) ?? 'Unknown error';
      const details = readAllErrorDetails(errPtr);
      simlin_error_free(errPtr);
      throw new SimlinError(message, code, details);
    }

    return result;
  } finally {
    free(outErrPtr);
  }
}

/**
 * Get the feedback loops that a model's equations make.
 * @param model Model pointer
 * @returns Loops pointer
 */
export function simlin_analyze_get_loops(model: SimlinModelPtr): SimlinLoopsPtr {
  return callForPtr('simlin_analyze_get_loops', model);
}

/**
 * Get the feedback loops of what a simulation has run so far, the most important
 * first, with the sign and the scores of each.
 * @param sim Simulation pointer
 * @returns Loops pointer
 */
export function simlin_analyze_get_loops_runtime(sim: SimlinSimPtr): SimlinLoopsPtr {
  const noBudget = 0;
  return callForPtr('simlin_analyze_get_loops_runtime', sim, noBudget);
}

/**
 * Get the feedback loops of a run that a per-model wasm module made, as
 * `simlin_analyze_get_loops_runtime` does of a simulation; the arguments are those
 * of `simlin_analyze_links_from_wasm_results`.
 * @returns Loops pointer (caller frees with `simlin_free_loops`)
 */
export function simlin_analyze_loops_from_wasm_results(
  model: SimlinModelPtr,
  slab: Uint8Array,
  layoutBytes: Uint8Array,
): SimlinLoopsPtr {
  const slabPtr = copyToWasm(slab);
  const layoutPtr = copyToWasm(layoutBytes);
  try {
    const name = 'simlin_analyze_loops_from_wasm_results';
    return callForPtr(name, model, slabPtr, slab.length, layoutPtr, layoutBytes.length);
  } finally {
    free(slabPtr);
    free(layoutPtr);
  }
}

/**
 * Free loops structure.
 * @param loops Loops pointer
 */
export function simlin_free_loops(loops: SimlinLoopsPtr): void {
  if (loops === 0) return;
  const exports = getExports();
  const fn = exports.simlin_free_loops as (ptr: number) => void;
  fn(loops);
}

/**
 * Get the links between the variables of a simulation, with their scores.
 *
 * @param sim Simulation pointer
 * @returns Links pointer
 */
export function simlin_analyze_get_links(sim: SimlinSimPtr): SimlinLinksPtr {
  return callForPtr('simlin_analyze_get_links', sim);
}

/**
 * Get the links of a run that a per-model wasm module made, with their scores, as
 * `simlin_analyze_get_links` does of a simulation. libsimlin makes the run again
 * from the numbers in the module's result slab, so the module knows nothing of
 * loops and the two have one way of scoring.
 *
 * The caller-owned `slab` and `layoutBytes` are copied into the libsimlin
 * singleton's linear memory for the FFI call (libsimlin reads but does not
 * retain them); the copies are freed on success and on error.
 *
 * @param model Model pointer (caller-retained for the lifetime of the call).
 * @param slab The blob's complete result slab (step-major f64, exactly
 *   `nSlots * nChunks * 8` bytes).
 * @param layoutBytes The serialized WasmLayout returned from
 *   `simlin_model_compile_to_wasm` -- libsimlin deserializes it to recover the
 *   variable-name -> slot-offset map needed to map slab columns to the model.
 * @returns A `SimlinLinks` pointer (caller frees with `simlin_free_links`).
 */
export function simlin_analyze_links_from_wasm_results(
  model: SimlinModelPtr,
  slab: Uint8Array,
  layoutBytes: Uint8Array,
): SimlinLinksPtr {
  const slabPtr = copyToWasm(slab);
  const layoutPtr = copyToWasm(layoutBytes);
  try {
    const name = 'simlin_analyze_links_from_wasm_results';
    return callForPtr(name, model, slabPtr, slab.length, layoutPtr, layoutBytes.length);
  } finally {
    free(slabPtr);
    free(layoutPtr);
  }
}

/**
 * Free links structure.
 * @param links Links pointer
 */
export function simlin_free_links(links: SimlinLinksPtr): void {
  if (links === 0) return;
  const exports = getExports();
  const fn = exports.simlin_free_links as (ptr: number) => void;
  fn(links);
}

// Struct sizes for wasm32 target (expected values)
// SimlinLoop: id: ptr(4), variables: ptr(4), var_count: usize(4), polarity: u32(4),
// name: ptr(4), then a 4-byte pad so polarity_confidence: f64(8) lands 8-byte
// aligned at offset 24, then partition: i32(4) at offset 32, score: ptr(4),
// score_len: usize(4), relative_score: ptr(4), relative_score_len: usize(4),
// loop_count: usize(4), first_element: usize(4) at offset 56, element_count: usize(4),
// not_scored: ptr(4) at offset 64, and a 4-byte pad to the f64's alignment
// = 72 bytes total. validateStructSizes asserts this against simlin_sizeof_loop()
// so any miscalculation fails loudly.
const LOOP_SIZE = 72;
// SimlinLink: from: ptr(4), to: ptr(4), polarity: u32(4), score: ptr(4),
// score_len: usize(4), relative_score: ptr(4), relative_score_len: usize(4),
// scored_input_count: usize(4) (GH #998) = 32 bytes
const LINK_SIZE = 32;
// Pointer size for wasm32
const PTR_SIZE = 4;
let structSizesValidated = false;

function ensureStructSizesValidated(): void {
  if (!structSizesValidated) {
    validateStructSizes();
    structSizesValidated = true;
  }
}

/**
 * Get the actual struct sizes from the Rust/WASM module.
 * Returns an object with sizes of Loop, Link, ErrorDetail, and pointer.
 */
export function getRustStructSizes(): {
  loopSize: number;
  linkSize: number;
  errorDetailSize: number;
  ptrSize: number;
} {
  const exports = getExports();
  const sizeofLoop = exports.simlin_sizeof_loop as () => number;
  const sizeofLink = exports.simlin_sizeof_link as () => number;
  const sizeofErrorDetail = exports.simlin_sizeof_error_detail as () => number;
  const sizeofPtr = exports.simlin_sizeof_ptr as () => number;

  return {
    loopSize: sizeofLoop(),
    linkSize: sizeofLink(),
    errorDetailSize: sizeofErrorDetail(),
    ptrSize: sizeofPtr(),
  };
}

/**
 * Validate struct sizes match expected wasm32 layout by comparing
 * TypeScript hardcoded values against actual Rust-exported sizes.
 * This catches ABI drift between Rust struct changes and TypeScript code.
 * @throws Error if struct sizes don't match expected values
 */
export function validateStructSizes(): void {
  const rustSizes = getRustStructSizes();

  // Validate pointer size - must be 4 for wasm32
  if (rustSizes.ptrSize !== PTR_SIZE) {
    throw new Error(`Pointer size mismatch: Rust reports ${rustSizes.ptrSize}, TypeScript expects ${PTR_SIZE}`);
  }

  // Validate SimlinLoop size
  if (rustSizes.loopSize !== LOOP_SIZE) {
    throw new Error(`SimlinLoop size mismatch: Rust reports ${rustSizes.loopSize}, TypeScript expects ${LOOP_SIZE}`);
  }

  // Validate SimlinLink size
  if (rustSizes.linkSize !== LINK_SIZE) {
    throw new Error(`SimlinLink size mismatch: Rust reports ${rustSizes.linkSize}, TypeScript expects ${LINK_SIZE}`);
  }
}

/** The list that a structure begins with: where it is, and how many are in it. */
function listAt(view: DataView, ptr: number): readonly [ptr: number, count: number] {
  return [view.getUint32(ptr, true), view.getUint32(ptr + 4, true)];
}

/** The numbers of a list, or null for one that there is none of. */
function seriesAt(view: DataView, ptr: number): Float64Array | null {
  const [at, count] = listAt(view, ptr);
  // Use readFloat64Array to avoid alignment issues with Float64Array
  return at !== 0 && count > 0 ? readFloat64Array(at, count) : null;
}

/** Loops of a list, whose elements' are given by where they are among `elements`. */
function readLoopArray(
  view: DataView,
  [arrayPtr, count]: readonly [ptr: number, count: number],
  elements: readonly Loop[],
): Loop[] {
  const loops: Loop[] = [];
  for (let i = 0; i < count; i++) {
    const ptr = arrayPtr + i * LOOP_SIZE;
    const [varsPtr, varCount] = listAt(view, ptr + 4);
    const variables: string[] = [];
    for (let j = 0; j < varCount; j++) {
      const name = wasmToString(view.getUint32(varsPtr + j * PTR_SIZE, true));
      if (name !== null) variables.push(name);
    }
    const namePtr = view.getUint32(ptr + 16, true);
    const partition = view.getInt32(ptr + 32, true);
    const [firstElement, elementCount] = listAt(view, ptr + 56);
    loops.push({
      id: wasmToString(view.getUint32(ptr, true)) ?? '',
      variables,
      polarity: view.getUint32(ptr + 12, true) as SimlinLoopPolarity,
      // NULL (0) for a loop with no modeler-assigned name.
      name: namePtr !== 0 ? wasmToString(namePtr) : null,
      // A 4-byte pad at ptr + 20 aligns the f64 to offset 24.
      polarityConfidence: view.getFloat64(ptr + 24, true),
      // -1 for a loop that is in no partition.
      partition: partition < 0 ? null : partition,
      score: seriesAt(view, ptr + 36),
      relativeScore: seriesAt(view, ptr + 44),
      loopCount: view.getUint32(ptr + 52, true),
      elements: elements.slice(firstElement, firstElement + elementCount),
      notScored: wasmToString(view.getUint32(ptr + 64, true)),
    });
  }
  return loops;
}

/**
 * Read loops from a SimlinLoops pointer.
 *
 * The partitions and the periods over which each loop led are left unread: no
 * consumer in TypeScript needs them yet, and the C ABI and pysimlin have them.
 * @param loopsPtr Loops pointer
 * @returns The loops, and whether and of how many they are all
 */
export function readLoops(loopsPtr: SimlinLoopsPtr): Loops {
  if (loopsPtr === 0) return { loops: [], complete: false, total: null, scoredEvery: 1, note: null };
  ensureStructSizesValidated();

  const view = new DataView(getMemory().buffer);
  // SimlinLoops: loops, partitions and periods, each a pointer and a count, then
  // complete: bool(1) at offset 24, total: i32(4) at 28, scored_every: usize(4), and
  // elements as a pointer and a count, and note as a pointer.
  const total = view.getInt32(loopsPtr + 28, true);
  return {
    loops: readLoopArray(view, listAt(view, loopsPtr), readLoopArray(view, listAt(view, loopsPtr + 36), [])),
    complete: view.getUint8(loopsPtr + 24) !== 0,
    total: total < 0 ? null : total,
    scoredEvery: view.getUint32(loopsPtr + 32, true),
    note: wasmToString(view.getUint32(loopsPtr + 44, true)),
  };
}

/**
 * Read links from a SimlinLinks pointer.
 * @param linksPtr Links pointer
 * @returns The links, and which steps their scores are of
 */
export function readLinks(linksPtr: SimlinLinksPtr): Links {
  if (linksPtr === 0) return { links: [], scoredEvery: 1 };
  ensureStructSizesValidated();

  const view = new DataView(getMemory().buffer);
  const [arrayPtr, count] = listAt(view, linksPtr);
  const links: Link[] = [];
  for (let i = 0; i < count; i++) {
    const ptr = arrayPtr + i * LINK_SIZE;
    links.push({
      from: wasmToString(view.getUint32(ptr, true)) ?? '',
      to: wasmToString(view.getUint32(ptr + 4, true)) ?? '',
      polarity: view.getUint32(ptr + 8, true) as SimlinLinkPolarity,
      score: seriesAt(view, ptr + 12),
      relativeScore: seriesAt(view, ptr + 20),
      scoredInputCount: view.getUint32(ptr + 28, true),
    });
  }
  return { links, scoredEvery: view.getUint32(linksPtr + 8, true) };
}
