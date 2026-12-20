// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Generated code for runs: the host's half of src/libsimlin/src/generated.rs.
 *
 * libsimlin decides whether a run is long enough for its equations to be worth
 * WebAssembly of their own, and writes the bytes of the modules. Only JavaScript can
 * make modules of them, so this does, and puts the function that each gives in
 * libsimlin's own function table, for the run to call. Nothing here changes what a run
 * gives, and one whose modules cannot be made does without them.
 */

import { getExports, getMemory } from '@simlin/engine/internal/wasm';
import { allocOutUsize, free, readOutUsize } from './memory';
import { SimlinSimPtr } from './types';

interface GeneratedExports {
  __indirect_function_table: WebAssembly.Table;
  simlin_generated_begin(sim: number, always: boolean): number;
  simlin_generated_next(sim: number, outLen: number): number;
  simlin_generated_made(place: number): void;
  simlin_generated_unused(): number;
}

type When = 'worth it' | 'always' | 'never';

let when: When = 'worth it';

/** For tests, which hold runs with and without generated code to each other. */
export function generateWhen(how: When): void {
  when = how;
}

/** The places in a function table that are free to use again. */
const freePlaces = new WeakMap<WebAssembly.Table, number[]>();

/**
 * Takes the functions that no run uses any longer out of the table. The engine that
 * compiled them keeps their code for as long as they are in it.
 */
export function takeBackGenerated(): number[] {
  const exports = getExports() as unknown as GeneratedExports;
  const table = exports.__indirect_function_table;
  let free = freePlaces.get(table);
  if (free === undefined) {
    freePlaces.set(table, (free = []));
  }
  let place: number;
  while ((place = exports.simlin_generated_unused()) !== 0) {
    table.set(place, null);
    free.push(place);
  }
  return free;
}

/**
 * The function of a module, or null where the host will not make it: the policy of a
 * page can forbid that, and an engine has limits of its own. A main thread need not wait
 * for it: Chrome refuses there only what is over 8 MB, and a module is one function of
 * some kilobytes.
 */
function make(bytes: Uint8Array<ArrayBuffer>): WebAssembly.ExportValue | null {
  try {
    const module = new WebAssembly.Module(bytes);
    const engine = getExports() as unknown as WebAssembly.ModuleImports;
    return new WebAssembly.Instance(module, { engine }).exports.run;
  } catch {
    return null;
  }
}

/** Has generated code work out the steps of a simulation, where that takes less time. */
export function generateFor(sim: SimlinSimPtr): void {
  const exports = getExports() as unknown as GeneratedExports;
  if (when === 'never' || !exports.simlin_generated_begin(sim, when === 'always')) {
    return;
  }
  const table = exports.__indirect_function_table;
  const places = takeBackGenerated();
  const outLen = allocOutUsize();
  try {
    let bytes: number;
    while ((bytes = exports.simlin_generated_next(sim, outLen)) !== 0) {
      const run = make(new Uint8Array(getMemory().buffer, bytes, readOutUsize(outLen)) as Uint8Array<ArrayBuffer>);
      if (run === null) {
        // What stopped this one stops the next too, so none is tried again.
        when = 'never';
        exports.simlin_generated_made(0);
        break;
      }
      const place = places.pop() ?? table.grow(1);
      table.set(place, run);
      exports.simlin_generated_made(place);
    }
  } finally {
    free(outLen);
  }
  takeBackGenerated();
}
