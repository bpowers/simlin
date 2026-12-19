#!/usr/bin/env node
// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What one edit of an equation costs in the engine, by the calls the web editor
// makes for it and in their order (src/diagram/project-controller.ts: runEdit,
// runSim, rebuildCommitted, serializeForSave, refreshErrors and
// refreshConnectors), on one or more builds of the libsimlin wasm bundle. The
// results are there after the first two.
//
// Usage:
//   node --expose-gc src/engine/bench/edit.mjs [options] NAME=PATH.wasm [NAME=PATH.wasm ...]
//     --iters N        measured edits per bundle (default 20)
//     --warmup N       edits before measuring (default 5)
//     --model PATH     a Vensim .mdl or an XMILE file (default: C-LEARN v77)
//     --var NAME       the variable to edit (default: the middle one, by name,
//                      of the auxiliaries with one equation that is no number)
//
// Each bundle has one instance and one open project for the whole run, as a tab
// of the editor has: an edit is applied to the project that the last one left.
// The edits go back and forth between the variable's own equation and the same
// in parentheses with 1 added, so every one changes what the model computes.
// The bundles take turns, so that a machine that slows down slows both. The
// first run after opening is reported apart: nothing is kept from before it.
//
// What the page does with the answers (its own copy of the project, the
// drawing, the sparklines) is not timed. Results print and are not committed.

import * as fs from 'node:fs';
import * as path from 'node:path';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

import { Project, ready, resetWasm } from '@simlin/engine';
import { getMemory } from '@simlin/engine/internal/wasm';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const DEFAULT_MODEL = path.join(REPO_ROOT, 'test', 'xmutil_test_models', 'C-LEARN v77 for Vensim.mdl');

const { values: opts, positionals } = parseArgs({
  options: {
    iters: { type: 'string', default: '20' },
    warmup: { type: 'string', default: '5' },
    model: { type: 'string', default: DEFAULT_MODEL },
    var: { type: 'string' },
  },
  allowPositionals: true,
});
const iters = Number.parseInt(opts.iters, 10);
const warmup = Number.parseInt(opts.warmup, 10);
if (positionals.length === 0 || !(iters >= 1) || !(warmup >= 0)) {
  console.error('usage: edit.mjs [--iters N] [--warmup N] [--model PATH] [--var NAME] NAME=PATH.wasm ...');
  process.exit(2);
}

/** The auxiliary to edit: the one asked for, or the middle one with a formula. */
function pickVariable(json) {
  const main = json.models.find((m) => m.name === 'main') ?? json.models[0];
  const formulas = main.auxiliaries.filter(
    (a) => !a.arrayedEquation && !a.graphicalFunction && a.equation && Number.isNaN(Number(a.equation)),
  );
  const byName = formulas.sort((a, b) => (a.name < b.name ? -1 : 1));
  const chosen = opts.var ? byName.find((a) => a.name === opts.var) : byName[byName.length >> 1];
  if (chosen === undefined) {
    throw new Error(`no auxiliary with one formula to edit${opts.var ? ` named '${opts.var}'` : ''}`);
  }
  return { model: main.name, variable: chosen };
}

/** One bundle's open project, and the stages of an edit to it. */
async function open(module, modelBytes) {
  const instance = {};
  const text = path.extname(opts.model) === '.mdl';
  await ready(module);
  instance.project = text ? await Project.openVensim(modelBytes) : await Project.open(modelBytes);
  const json = JSON.parse(await instance.project.serializeJson());
  Object.assign(instance, pickVariable(json));
  instance.edits = 0;
  return instance;
}

async function edit(instance) {
  const { project, model, variable } = instance;
  const equation = instance.edits++ % 2 === 0 ? `(${variable.equation}) + 1` : variable.equation;
  const ms = {};
  const stage = async (name, body) => {
    const start = performance.now();
    const out = await body();
    ms[name] = (ms[name] ?? 0) + performance.now() - start;
    return out;
  };
  const ops = [{ type: 'upsertAux', payload: { aux: { ...variable, equation } } }];
  await stage('apply', () => project.applyPatch({ models: [{ name: model, ops }] }, { allowErrors: true }));
  const run = await stage('run', async () => {
    if (!(await project.isSimulatable())) {
      throw new Error('the model does not simulate');
    }
    return (await project.mainModel()).run();
  });
  await stage('read back', async () => {
    await project.serializeProtobuf();
    JSON.parse(await project.serializeJson(undefined, true));
  });
  await stage('save', () => project.serializeProtobuf());
  await stage('errors', async () => {
    await project.getErrors();
    await project.isSimulatable();
  });
  const main = await project.mainModel();
  const names = await main.getVarNames();
  await stage('links', () => main.getIncomingLinksOf(names));
  ms.total = Object.values(ms).reduce((a, b) => a + b, 0);
  return { ms, last: run.getSeries('time').length, series: run.varNames.length };
}

/** Upper-middle element of the sorted samples, matching tests/bench-stats.ts. */
function median(xs) {
  const sorted = [...xs].sort((a, b) => a - b);
  return sorted[sorted.length >> 1];
}

const fmt = (v) => (v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2));

async function main() {
  const modelBytes = new Uint8Array(fs.readFileSync(opts.model));
  const bundles = positionals.map((arg) => {
    const [name, file] = arg.split('=');
    return { name, file: path.resolve(file), samples: [] };
  });
  let about;
  for (const b of bundles) {
    const bytes = fs.readFileSync(b.file);
    b.size = bytes.length;
    // One instance at a time is live in this process, so the bundles take
    // turns by the round and not by the edit.
    b.module = await WebAssembly.compile(bytes);
  }
  const ROUNDS = 3;
  for (let round = 0; round < ROUNDS; round++) {
    for (const b of bundles) {
      globalThis.gc?.();
      const instance = await open(b.module, modelBytes);
      const first = await edit(instance);
      (b.first ??= []).push(first.ms.total);
      for (let i = 0; i < warmup; i++) {
        await edit(instance);
      }
      for (let i = 0; i < Math.ceil(iters / ROUNDS); i++) {
        const sample = await edit(instance);
        b.samples.push(sample.ms);
        about = `${sample.series} series of ${sample.last} rows; edits '${instance.variable.name}'`;
      }
      b.memory = getMemory().buffer.byteLength;
      await instance.project.dispose();
      await resetWasm();
    }
  }
  console.log(
    `\n### ${path.basename(opts.model)}: one edit, median of ${bundles[0].samples.length}, node ${process.version}`,
  );
  console.log(`${about}\n`);
  console.log(`| (ms) | ${bundles.map((b) => b.name).join(' | ')} |`);
  console.log(`| --- |${bundles.map(() => ' --: |').join('')}`);
  for (const name of Object.keys(bundles[0].samples[0])) {
    console.log(`| ${name} | ${bundles.map((b) => fmt(median(b.samples.map((s) => s[name])))).join(' | ')} |`);
  }
  console.log(`| the first after opening | ${bundles.map((b) => fmt(median(b.first))).join(' | ')} |`);
  console.log(`| memory (MiB) | ${bundles.map((b) => (b.memory / 2 ** 20).toFixed(0)).join(' | ')} |`);
  console.log(`| bundle (bytes) | ${bundles.map((b) => b.size).join(' | ')} |`);
}

await main();
