#!/usr/bin/env node
// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// When generated code pays: the runs of a model that was just opened, interpreted and
// by generated code, for a number of steps. `pays` in simlin-compiler's wasm/mod.rs is
// the rule that rests on it.
//
// Usage:
//   node src/engine/bench/pays.mjs [--runs N] (MODEL | EQUATIONS) STEPS
//     MODEL is a Vensim .mdl or an XMILE file, and EQUATIONS a number of them that read
//     each other
//
// One number of steps for each process: V8 keeps what it compiled a module to, so a
// second project of the same model starts with code that is fast already. Try it with
// all processors and with one (`taskset -c 0 node ...`), where V8 compiles in the time of
// the runs. Results print and are not committed.

import * as fs from 'node:fs';
import * as path from 'node:path';
import { parseArgs } from 'node:util';

import { DirectBackend } from '../lib/direct-backend.js';
import { generateWhen } from '../lib/internal/generated.js';

const { values: opts, positionals } = parseArgs({
  options: { runs: { type: 'string', default: '60' } },
  allowPositionals: true,
});
const runs = Number.parseInt(opts.runs, 10);
const [what, length] = positionals;
const steps = Number(length);
if (!(steps >= 1 && runs >= 10)) {
  console.error('usage: pays.mjs [--runs N] (MODEL | EQUATIONS) STEPS');
  process.exit(2);
}

const backend = new DirectBackend();
await backend.init();

function chain(count) {
  const auxiliaries = [
    { name: 'rate', equation: '0.1' },
    { name: 'e0', equation: 'stock * rate + 1' },
  ];
  for (let i = 1; i < count; i++) {
    auxiliaries.push({ name: `e${i}`, equation: `MAX(e${i - 1} - rate, stock) / (e${i >> 1} + ${i})` });
  }
  const stocks = [{ name: 'stock', initialEquation: '1', inflows: [`e${count - 1}`], outflows: [] }];
  const simSpecs = { startTime: 0, endTime: 1, dt: '1' };
  return JSON.stringify({ name: 'chain', simSpecs, models: [{ name: 'main', stocks, auxiliaries }] });
}

function open() {
  if (/^\d+$/.test(what)) {
    return backend.projectOpenJson(new TextEncoder().encode(chain(Number(what))), 0);
  }
  const bytes = new Uint8Array(fs.readFileSync(what));
  return /\.mdl$/i.test(what) ? backend.projectOpenVensim(bytes) : backend.projectOpenXmile(bytes);
}

/** How long each run takes after the model is opened. */
function times(how) {
  generateWhen(how);
  const project = open();
  const model = backend.projectGetModel(project, null);
  const specs = JSON.parse(new TextDecoder().decode(backend.modelGetSimSpecsJson(model)));
  const [over, under = 1] = (specs.dt ?? '1').split('/').map(Number);
  const dt = over / under;
  const { startTime = 0 } = specs;
  const simSpecs = { ...specs, startTime, endTime: startTime + steps * dt, saveStep: Math.max(dt, (steps * dt) / 50) };
  backend.projectApplyPatch(
    project,
    { projectOps: [{ type: 'setSimSpecs', payload: { simSpecs } }], models: [] },
    false,
    true,
  );
  const all = [];
  for (let i = 0; i < runs; i++) {
    const start = performance.now();
    const sim = backend.simNew(model);
    backend.simRunToEnd(sim);
    all.push(performance.now() - start);
    backend.simDispose(sim);
  }
  backend.projectDispose(project);
  return all;
}

// The interpreter is libsimlin, which V8 has to make fast too.
times('never');
const interpreted = times('never');
const generated = times('always');
const total = (all, count) => all.slice(0, count).reduce((sum, ms) => sum + ms, 0);
console.log(
  `${path.basename(what)}, ${steps} steps, interpreted in ${(total(interpreted, runs) / runs).toFixed(2)} ms`,
);
for (const count of [1, 3, 10, runs]) {
  const [least, most] = [total(generated, count), total(interpreted, count)];
  console.log(
    `  the first ${count} by generated code: ${least.toFixed(1)} ms, ${(least / most).toFixed(2)} of interpreting`,
  );
}
