// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What the page and the worker say to each other after an edit. Each message
// waits for the page's event loop twice, so on a large model a message for each
// variable takes longer than the engine does: C-LEARN has 3,607 series. A real
// WorkerBackend and a real WorkerServer talk here, with every message copied as
// `postMessage` copies it, which also takes the transferred buffers away from
// the side that sent them.

import { describe, it, expect, beforeAll, afterAll } from '@rstest/core';

import { readFileSync } from 'fs';
import { join } from 'path';

import { DirectBackend } from '../src/direct-backend';
import { Model } from '../src/model';
import { Project } from '../src/project';
import { WorkerBackend } from '../src/worker-backend';
import { WorkerServer } from '../src/worker-server';
import type { WorkerRequest, WorkerResponse } from '../src/worker-protocol';

const WASM = join(__dirname, '..', 'core', 'libsimlin.wasm');
const TEACUP = join(__dirname, '..', '..', 'pysimlin', 'tests', 'fixtures', 'teacup.stmx');

interface Sent {
  readonly type: string;
  readonly transferred: readonly Transferable[];
}

/** A backend whose messages are listed in `sent` by the request each is for. */
function overAWorker(): { backend: WorkerBackend; sent: Sent[] } {
  const sent: Sent[] = [];
  const types = new Map<number, string>();
  let answer: (msg: WorkerResponse) => void = () => {};
  const server = new WorkerServer((msg, transfer = []) => {
    sent.push({ type: types.get(msg.requestId) ?? '?', transferred: [...transfer] });
    const copy = structuredClone(msg, { transfer });
    setTimeout(() => answer(copy), 0);
  });
  const backend = new WorkerBackend(
    (msg: WorkerRequest, transfer) => {
      types.set(msg.requestId, msg.type);
      const copy = structuredClone(msg, { transfer: transfer ?? [] });
      setTimeout(() => server.handleMessage(copy), 0);
    },
    (callback) => {
      answer = callback;
    },
  );
  return { backend, sent };
}

describe('what a worker is asked after an edit', () => {
  const { backend, sent } = overAWorker();
  let model: Model;
  let project: Project;
  // The same model on this side of a worker, one call for each thing.
  const direct = new DirectBackend();

  beforeAll(async () => {
    await backend.init(readFileSync(WASM));
    const handle = await backend.projectOpenXmile(readFileSync(TEACUP));
    project = new Project(handle, backend);
    model = await project.mainModel();
    await direct.init();
  });

  afterAll(async () => {
    await project.dispose();
  });

  it('a run comes back in one buffer that is not copied', async () => {
    sent.length = 0;
    const run = await model.run();
    // What a run lets go of afterwards is not waited for.
    const asked = sent.filter((m) => m.type !== 'simDispose');
    expect(asked.map((m) => m.type)).toEqual(['simNew', 'simRunToEnd', 'simGetResults']);
    expect(asked[2].transferred.length).toBe(1);

    const directModel = direct.projectGetModel(direct.projectOpenXmile(readFileSync(TEACUP)), null);
    const sim = direct.simNew(directModel);
    direct.simRunToEnd(sim);
    const names = direct.simGetVarNames(sim);
    expect(run.varNames).toEqual(names);
    expect(names).toContain('time');
    expect(run.stepCount).toBe(direct.simGetStepCount(sim));
    expect(run.stepCount).toBeGreaterThan(1);
    for (const name of names) {
      expect(run.getSeries(name)).toEqual(direct.simGetSeries(sim, name));
    }
    expect(run.time).toEqual(run.getSeries('time'));
  });

  it('a run part of the way has the steps it has taken', async () => {
    const sim = await model.simulate();
    await sim.runTo(5);
    const run = await sim.getRun();
    expect(run.stepCount).toBe(await sim.getStepCount());
    expect(run.stepCount).toBeGreaterThan(1);
    expect(run.time.length).toBe(run.stepCount);
    expect(run.time[run.stepCount - 1]).toBeLessThanOrEqual(5);
    await sim.dispose();
  });

  it('one that has taken no step says that it has none to give', async () => {
    const sim = await model.simulate();
    await expect(sim.getRun()).rejects.toThrow('simulation has no results');
    await sim.dispose();
  });

  it('the loops and links of a run are what they are without a worker', async () => {
    const file = join(__dirname, '..', '..', '..', 'test', 'logistic_growth_ltm', 'logistic_growth.stmx');
    const there = await backend.projectGetModel(await backend.projectOpenXmile(readFileSync(file)), null);
    const here = direct.projectGetModel(direct.projectOpenXmile(readFileSync(file)), null);
    const sims = { there: await backend.simNew(there), here: direct.simNew(here) };
    await backend.simRunToEnd(sims.there);
    direct.simRunToEnd(sims.here);
    const loops = await backend.simGetLoops(sims.there);
    expect(loops.loops.map((l) => l.id)).toEqual(['b2', 'r1']);
    expect(loops).toEqual(direct.simGetLoops(sims.here));
    const links = await backend.simGetLinks(sims.there);
    expect(links.some((l) => l.score !== undefined)).toBe(true);
    expect(links).toEqual(direct.simGetLinks(sims.here));
  });

  it('a scene comes in one buffer that is not copied', async () => {
    sent.length = 0;
    const scene = await project.renderScene('main');
    expect(sent.map(({ type, transferred }) => [type, transferred.length])).toEqual([['projectRenderScene', 1]]);
    const bytes = direct.projectRenderScene(direct.projectOpenXmile(readFileSync(TEACUP)), 'main');
    expect(scene).toEqual(JSON.parse(new TextDecoder().decode(bytes)));
    expect(scene.elements.map(({ kind }) => kind)).toContain('stock');
  });

  it('what each of several variables depends on comes in one message', async () => {
    const names = ['teacup_temperature', 'heat_loss_to_room', 'room_temperature'];
    const oneByOne = [];
    for (const name of names) {
      oneByOne.push([name, await model.getIncomingLinks(name)]);
    }
    sent.length = 0;
    const links = await model.getIncomingLinksOf(names);
    expect(sent.map((m) => m.type).filter((type) => type !== 'simDispose')).toEqual(['modelGetIncomingLinksOf']);
    expect([...links]).toEqual(oneByOne);
    expect(links.get('heat_loss_to_room')).toContain('teacup_temperature');
  });

  it('a variable that the engine has no answer for is left out, and no other is', async () => {
    await expect(model.getIncomingLinks('nothing')).rejects.toThrow();
    const links = await model.getIncomingLinksOf(['heat_loss_to_room', 'nothing', 'room_temperature']);
    expect([...links.keys()]).toEqual(['heat_loss_to_room', 'room_temperature']);
  });
});
