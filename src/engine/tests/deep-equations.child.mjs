// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Asks everything a host asks of a project with one deep equation, for each form
// that has something inside something, on whatever stack the Node that runs it
// has (deep-equations.test.ts). Prints a line for each form and depth.

import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { Project, configureWasm, ready, resetWasm } = require('../lib/index.js');
const { generateWhen } = require('../lib/internal/generated.js');
// What makes code of an equation goes as deep as what compiles it.
generateWhen('always');

const FORMS = {
  brackets: ['(', ')'],
  calls: ['MAX(0, ', ')'],
  signs: ['-', ''],
  powers: ['1 ^ ', ''],
  'else ifs': ['IF TIME < 0 THEN 1 ELSE ', ''],
  smooths: ['SMTH1(', ', 2)'],
  subscripts: ['a[INT(1 + 0 * ', ')]'],
  sums: ['s + ', ''],
  conditions: ['s > 1 AND ', ''],
};

/** A project with an equation that is on a loop. */
function contents(equation) {
  const variable = (name, equation) => ({ name, equation });
  const model = {
    name: 'main',
    stocks: [{ name: 's', initialEquation: '1', inflows: ['f'], outflows: [] }],
    flows: [variable('f', 's / 10 + 0 * x')],
    auxiliaries: [variable('x', equation), { name: 'a', arrayedEquation: { dimensions: ['D'], equation: '1' } }],
  };
  const dimensions = [{ name: 'D', elements: ['p', 'q'] }];
  const simSpecs = { startTime: 0, endTime: 3, dt: '1' };
  return JSON.stringify({ name: 'deep', simSpecs, dimensions, models: [model] });
}

/** Whether it has no error; whatever else is asked may be refused, and only that. */
async function ask(equation) {
  const project = await Project.openJson(contents(equation));
  const model = await project.mainModel();
  const isRefused = (error) => {
    if (error instanceof RangeError || error instanceof WebAssembly.RuntimeError) {
      throw error;
    }
  };
  for (const options of [{}, { engine: 'wasm' }]) {
    const all = async () => {
      const run = await model.run({}, options);
      await run.loops();
      await run.links();
      await run.dispose();
    };
    await all().catch(isRefused);
  }
  await model.loops().catch(isRefused);
  await model.getLinks().catch(isRefused);
  await model.getLatexEquation('x').catch(isRefused);
  const errors = await project.getErrors();
  await project.dispose();
  return errors.length === 0;
}

for (const name of ['libsimlin.wasm', 'libsimlin-browser.wasm']) {
  await resetWasm();
  configureWasm({ source: new Uint8Array(readFileSync(new URL(`../core/${name}`, import.meta.url))) });
  await ready();
  for (const [form, [open, close]] of Object.entries(FORMS)) {
    const at = (depth) => ask(`${open.repeat(depth)}s${close.repeat(depth)}`);
    // The deepest that there can be of it, which the parsers decide.
    let deepest = 1000;
    while (!(await at(deepest))) {
      deepest -= deepest > 200 ? 800 : 5;
    }
    const isBeyond = await at(20000);
    // And the module is as good as it was.
    const isWell = await ask('1');
    console.log([name, form, deepest, isBeyond ? 'fine' : 'refused', isWell ? 'well' : 'broken'].join(' '));
  }
}
