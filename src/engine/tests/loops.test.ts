// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
// The loops and links of a run as a caller of @simlin/engine is given them: when they
// are worked out, what they say of the run, and what becomes of them as it goes on or is
// let go of. What a loop scores is simlin-compiler's, and is tested there.

import { describe, it, expect, beforeAll, afterAll, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { LoopList, Project, configureWasm, ready, resetWasm } from '../src';

const ENGINE = path.join(__dirname, '..', 'core', 'libsimlin.wasm');
// One stock with one loop that has it grow and one that limits it.
const MODEL = path.join(__dirname, '..', '..', '..', 'test', 'logistic_growth_ltm', 'logistic_growth.stmx');

describe('the loops of a run', () => {
  let project: Project;

  beforeAll(async () => {
    await resetWasm();
    configureWasm({ source: fs.readFileSync(ENGINE) });
    await ready();
    project = await Project.open(fs.readFileSync(MODEL));
  });

  afterAll(async () => {
    await project.dispose();
  });

  // The loops of a large model take longer than its run: the editor runs the model
  // on every edit and shows none.
  it('a run works its loops out once, when it is asked for them', async () => {
    const model = await project.mainModel();
    const asked = [rs.spyOn(project.backend, 'simGetLoops'), rs.spyOn(project.backend, 'simGetLinks')];
    const analyzed = await model.run();
    expect(asked.map((spy) => spy.mock.calls.length)).toEqual([0, 0]);
    const [list, again, links] = await Promise.all([analyzed.loops(), analyzed.loops(), analyzed.links()]);
    expect(again).toBe(list);
    expect(await analyzed.links()).toBe(links);
    expect(asked.map((spy) => spy.mock.calls.length)).toEqual([1, 1]);
    asked.forEach((spy) => spy.mockRestore());
    // The model's loops, by the same numbers, with the most important first, the limit
    // ruling longer than the growth. What each is the equations do not settle, so of
    // the model it is told by a run of it.
    const byNumber = ({ loops }: LoopList) =>
      loops.map((l) => [l.id.slice(1), l.variables] as const).sort((a, b) => (a[0] > b[0] ? 1 : -1));
    const structure = await model.loops();
    expect(byNumber(list)).toEqual(byNumber(structure));
    expect(structure.loops.map((l) => [l.id, l.score])).toEqual([
      ['r1', undefined],
      ['b2', undefined],
    ]);
    expect(list.loops.map((l) => l.id)).toEqual(['b2', 'r1']);
    expect([list.complete, list.total, list.scoredEvery]).toEqual([true, 2, 1]);
    for (let step = 1; step < analyzed.stepCount; step++) {
      const shares = list.loops.map((l) => l.relativeScore![step]);
      expect(shares[0]).toBeLessThanOrEqual(0);
      expect(Math.abs(shares[0]) + Math.abs(shares[1])).toBeCloseTo(1, 9);
    }
    expect(list.loops.every((l) => l.score!.length === analyzed.stepCount)).toBe(true);
    expect(links.length).toBeGreaterThan(0);
    expect(links.every((l) => l.scoredEvery === 1)).toBe(true);

    // Let go of, it has what it was asked for, and no more to say.
    await analyzed.dispose();
    expect(await analyzed.loops()).toBe(list);
    expect(analyzed.time.length).toBe(analyzed.stepCount);
    const unasked = await model.run();
    await unasked.dispose();
    await expect(unasked.loops()).rejects.toThrow('disposed');
  });

  // A run that was taken from a simulation has the loops of what it had run by then.
  it('a run taken from a simulation asks it before it goes on', async () => {
    const model = await project.mainModel();
    const sim = await model.simulate();
    await sim.runTo(20);
    const half = await sim.getRun();
    const { loops } = await half.loops();
    expect(loops.map((l) => l.relativeScore!.length)).toEqual([half.stepCount, half.stepCount]);
    await half.dispose();

    const later = await sim.getRun();
    const goOn: ReadonlyArray<() => Promise<void>> = [
      () => sim.setValue('maximum_growth_rate', 0.2),
      () => sim.runToEnd(),
      () => sim.reset(),
    ];
    for (const go of goOn) {
      await sim.reset();
      await sim.runTo(20);
      const run = await sim.getRun();
      await go();
      await expect(run.loops()).rejects.toThrow('went on');
      await expect(run.links()).rejects.toThrow('went on');
    }
    await expect(later.loops()).rejects.toThrow('went on');
    expect(await half.loops()).toEqual(await half.loops());
    await sim.dispose();
  });

  // A model at rest shows nothing of its loops, which is no fault of anyone's.
  it('a run at rest says why its loops have no scores', async () => {
    const notes = [100, 50].map(async (level) => {
      const model = {
        name: 'main',
        stocks: [{ name: 'level', initialEquation: `${level}`, inflows: ['inflow'], outflows: [] }],
        flows: [{ name: 'inflow', equation: '(100 - level) / 5' }],
      };
      const simSpecs = { startTime: 0, endTime: 5, dt: '1' };
      const seeks = await Project.openJson(JSON.stringify({ name: 'seeks', simSpecs, models: [model] }));
      const { loops, note } = await (await (await seeks.mainModel()).run()).loops();
      expect(loops.map((l) => l.id)).toEqual(['b1']);
      await seeks.dispose();
      return note;
    });
    const [rests, moves] = await Promise.all(notes);
    expect([rests?.includes('No loop was active'), moves]).toEqual([true, null]);
  });

  // A loop by what leaks from a conveyor is one that the method has no rule for.
  it('a loop without a score is listed, and has none', async () => {
    const xmile = fs.readFileSync(path.join(__dirname, '../../../test/conveyors/leaky_conveyor.xmile'));
    const leaky = await Project.open(xmile);
    const run = await (await leaky.mainModel()).run();
    const { loops, complete, note } = await run.loops();
    expect(complete).toBe(true);
    const told = loops.map((l) => [l.variables[1], l.score?.length, l.relativeScore?.length, l.notScored]);
    expect(told).toEqual([
      ['departing', run.stepCount, run.stepCount, null],
      ['spillage', undefined, undefined, 'passes a leak'],
      ['seepage', undefined, undefined, 'passes a leak'],
    ]);
    expect(note).toContain('the shares are of what the others did');
    const without = (await run.links()).filter((l) => l.score === undefined);
    expect(without.map((l) => l.to)).toEqual(['seepage', 'spillage']);
    await leaky.dispose();
  });

  // The loops that an array's elements have alike are one, with each in it; and of
  // more loops than are listed it is said how many there are.
  it('a run lists families of loops, and says how many it leaves out', async () => {
    const flow = (i: number) => {
      const terms = [...Array(9).keys()].filter((j) => j !== i);
      return terms.map((j) => `s${j} * ${j % 2 ? '-' : ''}0.0${2 + ((i + 2 * j) % 3)}`).join(' + ');
    };
    const all = [...Array(9).keys()];
    const dense = await Project.openJson(
      JSON.stringify({
        name: 'dense',
        simSpecs: { startTime: 0, endTime: 5, dt: '1' },
        dimensions: [{ name: 'region', elements: ['north', 'south'] }],
        models: [
          {
            name: 'main',
            stocks: [
              ...all.map((i) => ({ name: `s${i}`, initialEquation: '10', inflows: [`f${i}`], outflows: [] })),
              {
                name: 'people',
                inflows: ['births'],
                outflows: [],
                arrayedEquation: { dimensions: ['region'], equation: '10' },
              },
            ],
            flows: [
              ...all.map((i) => ({ name: `f${i}`, equation: flow(i) })),
              { name: 'births', arrayedEquation: { dimensions: ['region'], equation: 'people * 0.1' } },
            ],
          },
        ],
      }),
    );
    const sim = await (await dense.mainModel()).simulate();
    await sim.runToEnd();
    const list = await sim.getLoops();
    expect([list.loops.length, list.complete]).toEqual([200, false]);
    expect(list.total).toBeGreaterThan(200);
    const births = list.loops.find((l) => l.variables.includes('births'))!;
    expect([births.variables, births.loopCount]).toEqual([['births', 'people'], 2]);
    expect(births.elements.map((l) => [l.id, l.variables, l.elements])).toEqual(
      ['north', 'south'].map((e) => [`${births.id}[${e}]`, [`births[${e}]`, `people[${e}]`], []]),
    );
    expect(births.elements.every((l) => l.relativeScore!.length === 6 && l.relativeScore![5] === 1)).toBe(true);
    await dense.dispose();
  });

  // Of a simulation that has not run to the end there is what it has run, and nothing
  // of the steps to come.
  it('the links of a run part of the way are the first of those of the whole', async () => {
    const model = await project.mainModel();
    const sim = await model.simulate();
    await sim.runTo(50);
    const steps = await sim.getStepCount();
    expect(steps).toBe(51);
    const part = await sim.getLinks();
    await sim.runToEnd();
    const whole = await sim.getLinks();
    expect(whole.map((l) => [l.from, l.to, l.polarity])).toEqual(part.map((l) => [l.from, l.to, l.polarity]));
    const scored = whole.filter((l) => l.score !== undefined);
    expect(scored.length).toBeGreaterThan(0);
    for (const [i, link] of whole.entries()) {
      expect(part[i].score).toEqual(link.score?.subarray(0, steps));
      expect(link.score?.length).toBe(link.score && 101);
      // How large a part of what moves its target a link is, with its sign.
      expect(link.relativeScore?.length).toBe(link.score?.length);
      expect(link.relativeScore?.every((v) => Math.abs(v) <= 1 + 1e-9)).not.toBe(false);
    }
    await sim.dispose();
  });
});
