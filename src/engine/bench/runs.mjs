#!/usr/bin/env node
// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// How long the runs of a model take, interpreted and by generated code: the first
// after an edit of an equation or of a number, and two more with other numbers.
//
// Usage:
//   node src/engine/bench/runs.mjs [--iters N] [--wasm PATH.wasm] MODEL...
//     MODEL is a Vensim .mdl or an XMILE file (default: C-LEARN v77 and World3)
//
// The edits go from one variable to the next, so that most of the generated code is
// left as it was, as it is for a person. V8 compiles what an edit makes anew on the
// processors that are free, so what one of them takes (`taskset -c 0 node ...`) is
// another question than what a person waits. Results print and are not committed.

import * as fs from 'node:fs';
import * as path from 'node:path';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

import { DirectBackend } from '../lib/direct-backend.js';
import { generateWhen } from '../lib/internal/generated.js';

const TEST = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..', 'test');
const DEFAULT_MODELS = ['xmutil_test_models/C-LEARN v77 for Vensim.mdl', 'metasd/WRLD3-03/wrld3-03.mdl'];

const { values: opts, positionals } = parseArgs({
  options: { iters: { type: 'string', default: '40' }, wasm: { type: 'string' } },
  allowPositionals: true,
});
const iters = Number.parseInt(opts.iters, 10);
const WARMUP = 10;

const backend = new DirectBackend();
await backend.init(opts.wasm && fs.readFileSync(opts.wasm));

const median = (xs) => xs.toSorted((a, b) => a - b)[xs.length >> 1];

/** The time of each of the runs after an edit, a list for each. */
function measure(bytes, isMdl, how, what) {
  generateWhen(how);
  const project = isMdl ? backend.projectOpenVensim(bytes) : backend.projectOpenXmile(bytes);
  const model = backend.projectGetModel(project, null);
  const [name] = backend.projectGetModelNames(project);
  const { auxiliaries } = JSON.parse(new TextDecoder().decode(backend.projectSerializeJson(project, 0))).models[0];
  const plain = auxiliaries.filter((a) => a.equation && !a.arrayedEquation && !a.graphicalFunction);
  const numbers = plain.filter((a) => /^\s*[0-9.]+\s*$/.test(a.equation));
  const equations = plain.filter((a) => /[a-z]/i.test(a.equation) && !/lookup|gf/i.test(a.equation));
  const times = [[], [], []];
  for (let i = 0; i < WARMUP + iters; i++) {
    const { name: ident, equation } = what === 'a number' ? numbers[0] : equations[(i * 7) % equations.length];
    const payload = { ident, equation: `(${equation}) * 1.0${i + 1}` };
    if (what === 'a number') {
      payload.equation = String(Number(equation) * (1 + i / 1000));
    }
    backend.projectApplyPatch(project, { models: [{ name, ops: [{ type: 'setEquation', payload }] }] }, false, true);
    const sim = backend.simNew(model);
    times.forEach((all, run) => {
      if (run > 0) {
        backend.simReset(sim);
        backend.simSetValue(sim, numbers[1].name, Number(numbers[1].equation) * (1 + run / 100));
      }
      const start = performance.now();
      backend.simRunToEnd(sim);
      if (i >= WARMUP) {
        all.push(performance.now() - start);
      }
    });
    backend.simDispose(sim);
  }
  backend.projectDispose(project);
  return times.map(median);
}

for (const file of positionals.length > 0 ? positionals : DEFAULT_MODELS.map((f) => path.join(TEST, f))) {
  const bytes = new Uint8Array(fs.readFileSync(file));
  console.log(`${path.basename(file)}, median ms of ${iters}`);
  for (const what of ['an equation', 'a number']) {
    for (const [how, called] of [
      ['never', 'interpreted'],
      ['always', 'generated'],
    ]) {
      const [first, second, third] = measure(bytes, /\.mdl$/i.test(file), how, what).map((ms) => ms.toFixed(2));
      console.log(`  after an edit of ${what}, ${called}: ${first}, then ${second} and ${third}`);
    }
  }
}
