// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Guards the dual-artifact WASM build contract (see build.sh):
 *
 * - `core/libsimlin.wasm` is the full build Node loads (the server's PNG
 *   preview rendering depends on `simlin_project_render_png`).
 * - `core/libsimlin-browser.wasm` is the slim build bundlers ship to the
 *   browser; it must NOT carry the PNG render stack (resvg + text shaping
 *   + an embedded font, ~17% of the full binary).
 *
 * A regression here is silent: the browser bundle still works, it just
 * ships megabytes of dead rasterization code to every visitor.
 */

import { describe, it, expect } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

const CORE_DIR = path.join(__dirname, '..', 'core');

async function exportNames(wasmPath: string): Promise<Set<string>> {
  const buf = fs.readFileSync(wasmPath);
  const module = await WebAssembly.compile(
    buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.byteLength) as ArrayBuffer,
  );
  return new Set(WebAssembly.Module.exports(module).map((e) => e.name));
}

describe('wasm build artifacts', () => {
  it('full (node) artifact exports PNG rendering', async () => {
    const exports = await exportNames(path.join(CORE_DIR, 'libsimlin.wasm'));
    expect(exports.has('simlin_project_render_png')).toBe(true);
    expect(exports.has('simlin_project_render_svg')).toBe(true);
    expect(exports.has('simlin_sim_new')).toBe(true);
  });

  it('browser artifact omits PNG rendering but keeps the rest of the API', async () => {
    const browserWasm = path.join(CORE_DIR, 'libsimlin-browser.wasm');
    expect(fs.existsSync(browserWasm)).toBe(true);

    const exports = await exportNames(browserWasm);
    expect(exports.has('simlin_project_render_png')).toBe(false);
    // SVG rendering is pure string generation (no resvg) and stays available.
    expect(exports.has('simlin_project_render_svg')).toBe(true);
    expect(exports.has('simlin_sim_new')).toBe(true);
    expect(exports.has('simlin_project_open_protobuf')).toBe(true);
  });

  // Generated code for runs is put in the module's own function table (build.sh has the
  // linker leave it open), and a run would do without and say nothing.
  it.each(['libsimlin.wasm', 'libsimlin-browser.wasm'])('%s has a function table that can grow', async (name) => {
    const module = await WebAssembly.compile(fs.readFileSync(path.join(CORE_DIR, name)));
    const memory = new WebAssembly.Memory({ initial: 1 });
    const { exports } = await WebAssembly.instantiate(module, { env: { memory } });
    const table = exports.__indirect_function_table as WebAssembly.Table;
    const length = table.length;
    expect(table.grow(1)).toBe(length);
  });

  it('browser artifact is meaningfully smaller than the full artifact', () => {
    const full = fs.statSync(path.join(CORE_DIR, 'libsimlin.wasm')).size;
    const slim = fs.statSync(path.join(CORE_DIR, 'libsimlin-browser.wasm')).size;
    // The PNG render stack is ~17% of the full binary under the shipping
    // build configuration (opt-level 3, LTO), so the slim artifact is ~0.83
    // of the full one. The limit sits halfway between that and the ~1.0 of
    // the failure this guards against ("both artifacts accidentally built
    // identically"), leaving room for unrelated size drift on either side.
    expect(slim).toBeLessThan(full * 0.9);
  });
});
