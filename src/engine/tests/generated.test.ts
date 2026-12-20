// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * Generated code for runs: that it gives what the interpreter does, when it is made, and
 * that what is made of it is given back.
 *
 * `GATES=1` runs every model under test/, thousands of random ones, and the ones that
 * simlin-compiler's tests make up, which its test `write_random_models` writes.
 */

import { describe, it, expect, beforeAll, beforeEach, afterEach } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { getExports, getMemory } from '@simlin/engine/internal/wasm';
import type { ModelHandle, ProjectHandle } from '../src/backend';
import { DirectBackend } from '../src/direct-backend';
import { generateWhen, takeBackGenerated } from '../src/internal/generated';
import { bothWays } from './both-ways';
import { everyOperation, randomModel } from './random-models';

const ROOT = path.join(__dirname, '..', '..', '..');
const GATES = process.env.GATES !== undefined;

const backend = new DirectBackend();
beforeAll(() => backend.init());

function openJson(json: string): ProjectHandle {
  return backend.projectOpenJson(new TextEncoder().encode(json), 0);
}

function openFile(file: string): ProjectHandle {
  const data = new Uint8Array(fs.readFileSync(file));
  return /\.mdl$/i.test(file)
    ? backend.projectOpenVensim(data)
    : /\.json$/i.test(file)
      ? backend.projectOpenJson(data, 0)
      : backend.projectOpenXmile(data);
}

/** What a model is called when something is wrong with it, and how it is opened, if it can be. */
type Model = [string, () => ProjectHandle | null];

/** Holds models to the interpreter, and says how many run. */
function hold(models: Iterable<Model>, toTheEnd = false): number {
  const compared = { runs: 0, numbers: 0 };
  let ran = 0;
  for (const [name, open] of models) {
    const found = bothWays(backend, open, compared, toTheEnd);
    if (typeof found === 'string') {
      throw new Error(`${name}: ${found}`);
    }
    ran += found === null ? 0 : 1;
  }
  return ran;
}

describe('generated code gives what the interpreter does', () => {
  function* random(from: number, to: number): Generator<Model> {
    for (let seed = from; seed < to; seed++) {
      const json = randomModel(seed);
      yield [`seed ${seed}\n${json}`, () => openJson(json)];
    }
  }

  function* files(dir: string): Generator<Model> {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        yield* files(file);
      } else if (/\.(mdl|stmx|itmx|xmile|xml|sd\.json)$/i.test(entry.name)) {
        // Some are there because they do not open, or have no model.
        const open = () => {
          try {
            const project = openFile(file);
            return backend.projectGetModelCount(project) > 0 ? project : null;
          } catch {
            return null;
          }
        };
        yield [file, open];
      }
    }
  }

  it('of every operation, on numbers that are odd', () => {
    expect(hold([['operations', () => openJson(everyOperation())]], true)).toBe(1);
  });

  it('of random models', () => {
    expect(hold(random(1, 121))).toBe(120);
  });

  it('of models that people made', () => {
    const some = ['test-models/samples', 'sdeverywhere/models', 'modules_hares_and_foxes', 'metasd/WRLD3-03'];
    const ran = some.map((dir) => hold(files(path.join(ROOT, 'test', dir))));
    expect(Math.min(...ran)).toBeGreaterThan(0);
  });

  it.runIf(GATES)('of every model there is', { timeout: 600_000 }, () => {
    expect(hold(files(path.join(ROOT, 'test')))).toBeGreaterThan(400);
  });

  it.runIf(GATES)('of many random models', { timeout: 1_800_000 }, () => {
    expect(hold(random(1000, 11_000))).toBe(10_000);
  });

  it.runIf(GATES)('of the random models that simlin-compiler is tested by', { timeout: 1_800_000 }, () => {
    const all = fs
      .readFileSync(path.join(ROOT, 'target', 'random-models.jsonl'), 'utf8')
      .trim()
      .split('\n');
    const models = all.map((json): Model => [json, () => openJson(json)]);
    // The rest go round in a circle.
    expect(hold(models)).toBeGreaterThan(all.length / 2);
  });
});

/**
 * A model of `n` equations that read each other, with a table, a selection, and something
 * in the middle that the interpreter does.
 */
function chain(n: number, steps: number): string {
  const auxiliaries = [
    { name: 'rate', equation: '0.1' },
    { name: 'action', equation: '0' },
    {
      name: 'table',
      equation: '',
      graphicalFunction: {
        points: [
          [0, 1],
          [5, 3],
        ],
      },
    },
    { name: 'array', arrayedEquation: { dimensions: ['D'], equation: 'D * stock' } },
    { name: 'selected', equation: 'VECTOR SELECT(array[*], array[*], 0, action, 0)' },
    { name: 'e0', equation: 'LOOKUP(table, stock) + selected' },
  ];
  for (let i = 1; i < n; i++) {
    const before = i === 600 ? 'order[2]' : `e${i - 1}`;
    auxiliaries.push({ name: `e${i}`, equation: `MAX(${before} - rate, stock) / (e${Math.floor(i / 2)} + ${i})` });
  }
  const order = `VECTOR SORT ORDER(e599 * D - array[D], 1)`;
  auxiliaries.push({ name: 'order', arrayedEquation: { dimensions: ['D'], equation: order } });
  return JSON.stringify({
    name: 'chain',
    simSpecs: { startTime: 0, endTime: steps, dt: '1', saveStep: Math.max(1, steps / 10) },
    dimensions: [{ name: 'D', size: 3 }],
    models: [
      {
        name: 'main',
        stocks: [{ name: 'stock', initialEquation: '1', inflows: [`e${n - 1}`], outflows: [] }],
        auxiliaries,
      },
    ],
  });
}

describe('code for a model', () => {
  const Module = WebAssembly.Module;
  let made = 0;
  beforeEach(() => {
    made = 0;
    WebAssembly.Module = new Proxy(Module, {
      construct(target, args: [BufferSource]) {
        made++;
        return new target(...args);
      },
    });
  });
  afterEach(() => {
    WebAssembly.Module = Module;
    generateWhen('worth it');
  });

  function run(model: ModelHandle): Float64Array {
    const sim = backend.simNew(model);
    try {
      backend.simRunToEnd(sim);
      return backend.simGetResults(sim).values;
    } finally {
      backend.simDispose(sim);
    }
  }

  function edit(project: ProjectHandle, ident: string, equation: string): void {
    const patch = { models: [{ name: 'main', ops: [{ type: 'setEquation' as const, payload: { ident, equation } }] }] };
    expect(backend.projectApplyPatch(project, patch, false, false)).toEqual([]);
  }

  /** What another project with the same contents gives, by the interpreter. */
  function interpreted(project: ProjectHandle): Float64Array {
    const copy = backend.projectOpenJson(backend.projectSerializeJson(project, 0), 0);
    generateWhen('never');
    const values = run(backend.projectGetModel(copy, null));
    generateWhen('worth it');
    backend.projectDispose(copy);
    return values;
  }

  it('is made where the run is long, and kept for the next', () => {
    const short = openJson(chain(1000, 50));
    run(backend.projectGetModel(short, null));
    expect(made).toBe(0);
    backend.projectDispose(short);

    const long = openJson(chain(1000, 2000));
    const model = backend.projectGetModel(long, null);
    const values = run(model);
    expect(made).toBeGreaterThan(5);
    made = 0;
    expect(run(model)).toEqual(values);
    expect(made).toBe(0);
    expect(values).toEqual(interpreted(long));
    backend.projectDispose(long);
  });

  it('is that of the model as an edit leaves it', () => {
    const project = openJson(chain(1000, 2000));
    const model = backend.projectGetModel(project, null);
    run(model);
    const edits: [string, string, number, number][] = [
      // A number of the model is no part of the code, but for what a selection does.
      ['rate', '0.3', 0, 0],
      ['action', '3', 1, 2],
      ['rate', '0.2', 0, 0],
      ['action', '4', 1, 2],
      // An equation is a module, and maybe the next one's end moves for it. So is a number
      // that is written in one.
      ['e500', 'e499 * 3 + rate', 1, 2],
      ['e500', 'e499 * 4 + rate', 1, 2],
      ['e500', 'e499 * 4 - rate', 1, 2],
      ['e700', 'IF stock > 3 THEN e699 ELSE SQRT(e698 + 1) * 1.25', 1, 2],
      ['e700', 'IF stock > 2 THEN e699 ELSE SQRT(e698 + 1) * 1.25', 1, 2],
      // What becomes a number, or no number any more, leaves its place among what changes
      // from step to step, and all that are after it move.
      ['e2', '0.25', 1, Infinity],
      ['e2', 'e1 + 1', 1, Infinity],
    ];
    for (const [ident, equation, least, most] of edits) {
      edit(project, ident, equation);
      made = 0;
      expect(run(model), `${ident} = ${equation}`).toEqual(interpreted(project));
      expect(made, `${ident} = ${equation}`).toBeGreaterThanOrEqual(least);
      expect(made, `${ident} = ${equation}`).toBeLessThanOrEqual(most);
    }
    backend.projectDispose(project);
  });

  it('leaves the loops of a run as they are', () => {
    const project = openJson(chain(700, 60));
    const model = backend.projectGetModel(project, null);
    const loops = (['never', 'always'] as const).map((how) => {
      generateWhen(how);
      const sim = backend.simNew(model);
      backend.simRunToEnd(sim);
      const all = [backend.simGetLoops(sim), backend.simGetLinks(sim)];
      backend.simDispose(sim);
      return all;
    });
    expect(made).toBeGreaterThan(0);
    expect(loops[1]).toEqual(loops[0]);
    backend.projectDispose(project);
  });

  it('is given back with its project, and as edits make other code', () => {
    const table = getExports().__indirect_function_table as WebAssembly.Table;
    const project = openJson(chain(1000, 2000));
    const model = backend.projectGetModel(project, null);
    run(model);
    edit(project, 'e500', 'e499 * 3');
    run(model);
    const [places, memory] = [table.length, getMemory().buffer.byteLength];
    for (let i = 0; i < 60; i++) {
      edit(project, `e${(i * 37) % 900}`, `stock * 0.${i + 1}`);
      run(model);
    }
    expect(made).toBeGreaterThan(60);
    expect(table.length - places).toBeLessThan(10);
    expect(getMemory().buffer.byteLength - memory).toBeLessThan(4 << 20);
    // A run that is still there has its functions, and lets go of them.
    const sim = backend.simNew(model);
    backend.simRunTo(sim, 1000);
    backend.projectDispose(project);
    const free = takeBackGenerated();
    expect(free.length).toBeGreaterThan(5);
    expect(free.map((place) => table.get(place)).every((f) => f === null)).toBe(true);
  });

  it('is done without where it cannot be made', () => {
    WebAssembly.Module = new Proxy(Module, {
      construct(): never {
        made++;
        throw new WebAssembly.CompileError('blocked by the policy of the page');
      },
    });
    const project = openJson(chain(1000, 2000));
    const model = backend.projectGetModel(project, null);
    const values = run(model);
    expect(run(model)).toEqual(values);
    // It is not tried for each run.
    expect(made).toBe(1);
    WebAssembly.Module = Module;
    expect(values).toEqual(interpreted(project));
    backend.projectDispose(project);
  });
});
