// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
// Public-API parity tests for LTM analysis on the wasm engine. The bytecode
// VM is the correctness oracle: a wasm-engine LTM run is compared against the
// VM-engine result for the same model within a tight tolerance, both at the
// Sim.getLinks() level and at the Run.links facade. The logistic_growth_ltm
// fixture is a small, well-known feedback model (one stock, one flow, three
// auxes) where the LTM analysis surfaces nontrivial per-link scores.

import { describe, it, expect, beforeAll, afterAll, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { LoopList, Project, Run, configureWasm, ready, resetWasm } from '../src';
import { expectScoresClose, linksByKey } from './ltm-test-helpers';

async function loadWasm(): Promise<void> {
  const wasmPath = path.join(__dirname, '..', 'core', 'libsimlin.wasm');
  const wasmBuffer = fs.readFileSync(wasmPath);
  await resetWasm();
  configureWasm({ source: wasmBuffer });
  await ready();
}

// A small, scalar feedback model with an LTM fixture committed in-tree.
// Variables: stock `population`, flow `net birth rate`, auxes
// `maximum growth rate`, `carrying capacity`, `fractional growth rate`,
// `fraction of carrying capacity used`. The wasm backend supports every
// equation in this model, so the wasm compile must succeed.
function loadLogisticGrowthLtmXmile(): Uint8Array {
  const xmilePath = path.join(__dirname, '..', '..', '..', 'test', 'logistic_growth_ltm', 'logistic_growth.stmx');
  if (!fs.existsSync(xmilePath)) {
    throw new Error('Required test XMILE model not found: ' + xmilePath);
  }
  return fs.readFileSync(xmilePath);
}

describe('LTM on the wasm engine (public API)', () => {
  let project: Project;

  beforeAll(async () => {
    await loadWasm();
    project = await Project.open(loadLogisticGrowthLtmXmile());
  });

  afterAll(async () => {
    await project.dispose();
  });

  it('wasm getLinks returns scored links', async () => {
    const model = await project.mainModel();
    const sim = await model.simulate({}, { engine: 'wasm' });
    await sim.runToEnd();

    const links = await sim.getLinks();
    expect(links.length).toBeGreaterThan(0);

    // The fixture has a feedback structure, so the analysis must produce at
    // least one link with a defined per-step score whose length matches the
    // completed-step count. (Self-loops carry no score, so we look for any
    // link that did receive one rather than asserting all links score.)
    const stepCount = await sim.getStepCount();
    expect(stepCount).toBeGreaterThan(0);
    const scored = links.filter((l) => l.score !== undefined);
    expect(scored.length).toBeGreaterThan(0);
    for (const link of scored) {
      expect(link.score).toBeInstanceOf(Float64Array);
      expect(link.score!.length).toBe(stepCount);
    }

    await sim.dispose();
  });

  // The loops of a large model take longer than its run: the editor runs the model
  // on every edit and shows none.
  it.each(['vm', 'wasm'] as const)('a %s run works its loops out once, when it is asked for them', async (engine) => {
    const model = await project.mainModel();
    const asked = [rs.spyOn(project.backend, 'simGetLoops'), rs.spyOn(project.backend, 'simGetLinks')];
    const analyzed = await model.run({}, { engine });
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
    const unasked = await model.run({}, { engine });
    await unasked.dispose();
    await expect(unasked.loops()).rejects.toThrow('disposed');
  });

  // A run that was taken from a simulation has the loops of what it had run by then.
  it.each(['vm', 'wasm'] as const)('a run taken from a %s simulation asks it before it goes on', async (engine) => {
    const model = await project.mainModel();
    const sim = await model.simulate({}, { engine });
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
  it.each(['vm', 'wasm'] as const)('a %s run at rest says why its loops have no scores', async (engine) => {
    const notes = [100, 50].map(async (level) => {
      const model = {
        name: 'main',
        stocks: [{ name: 'level', initialEquation: `${level}`, inflows: ['inflow'], outflows: [] }],
        flows: [{ name: 'inflow', equation: '(100 - level) / 5' }],
      };
      const simSpecs = { startTime: 0, endTime: 5, dt: '1' };
      const seeks = await Project.openJson(JSON.stringify({ name: 'seeks', simSpecs, models: [model] }));
      const { loops, note } = await (await (await seeks.mainModel()).run({}, { engine })).loops();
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
  it.each(['vm', 'wasm'] as const)(
    'a %s run lists families of loops, and says how many it leaves out',
    async (engine) => {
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
      const sim = await (await dense.mainModel()).simulate({}, { engine });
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
    },
  );

  it('wasm getLinks scores match VM', async () => {
    const model = await project.mainModel();
    const vmSim = await model.simulate({}, { engine: 'vm' });
    const wasmSim = await model.simulate({}, { engine: 'wasm' });
    await vmSim.runToEnd();
    await wasmSim.runToEnd();

    const vmLinks = await vmSim.getLinks();
    const wasmLinks = await wasmSim.getLinks();

    // Same set of (from,to) edges with the same polarities on both engines.
    const vmByKey = linksByKey(vmLinks);
    const wasmByKey = linksByKey(wasmLinks);
    expect(wasmByKey.size).toBe(vmByKey.size);
    expect([...wasmByKey.keys()].sort()).toEqual([...vmByKey.keys()].sort());

    // Every per-edge score matches within tolerance; polarities are exact.
    // The relative score (GH #652) is produced by the same shared analytic
    // core, so it must match column-for-column too, be present exactly when
    // the raw score is, and stay bounded in [-1, 1].
    let relScored = 0;
    for (const [key, vmLink] of vmByKey) {
      const wasmLink = wasmByKey.get(key);
      expect(wasmLink).toBeDefined();
      expect(wasmLink!.polarity).toBe(vmLink.polarity);
      if (vmLink.score === undefined) {
        expect(wasmLink!.score).toBeUndefined();
        expect(vmLink.relativeScore).toBeUndefined();
        expect(wasmLink!.relativeScore).toBeUndefined();
      } else {
        expect(wasmLink!.score).toBeDefined();
        expectScoresClose(wasmLink!.score!, vmLink.score);
        // A scored link always carries a relative series of the same length.
        expect(vmLink.relativeScore).toBeDefined();
        expect(wasmLink!.relativeScore).toBeDefined();
        expect(vmLink.relativeScore!.length).toBe(vmLink.score.length);
        expectScoresClose(wasmLink!.relativeScore!, vmLink.relativeScore!);
        for (const v of vmLink.relativeScore!) {
          if (Number.isFinite(v)) {
            expect(Math.abs(v)).toBeLessThanOrEqual(1 + 1e-9);
          }
        }
        relScored++;
      }
    }
    expect(relScored).toBeGreaterThan(0);

    await vmSim.dispose();
    await wasmSim.dispose();
  });

  // The wasm blob's results region is allocated for the full nChunks capacity,
  // but G_SAVED records how many rows the sim has actually written.  Mid-run
  // (via runTo) getLinks() must marshal only the saved rows, not the entire
  // capacity -- otherwise the from-wasm analyzer would see uninit/stale tail
  // rows and getLinks()/Run.links would diverge from getSeries(), which
  // already truncates to saved_steps.  This test pins that contract: a
  // partial run produces per-link score arrays whose length equals
  // getStepCount(), and whose values match the first getStepCount() elements
  // of the VM oracle's full run.
  it('wasm getLinks after partial run matches VM prefix (no stale tail)', async () => {
    const model = await project.mainModel();
    const wasmSim = await model.simulate({}, { engine: 'wasm' });
    // logistic_growth.stmx is t in [0, 100] dt=1 -> 101 saved samples.
    // Halfway through the run exercises the saved_steps < nChunks path.
    await wasmSim.runTo(50);
    const savedSteps = await wasmSim.getStepCount();
    expect(savedSteps).toBeGreaterThan(0);
    expect(savedSteps).toBeLessThan(101);

    const wasmLinks = await wasmSim.getLinks();
    const scored = wasmLinks.filter((l) => l.score !== undefined);
    expect(scored.length).toBeGreaterThan(0);
    for (const link of scored) {
      // The score array length is bounded by saved_steps, not nChunks;
      // a regression to the full-capacity slab would surface as
      // link.score!.length === 101 here.
      expect(link.score!.length).toBe(savedSteps);
      // No stale tail: every value is a finite f64 produced by the blob,
      // not uninit garbage.
      for (let i = 0; i < link.score!.length; i++) {
        expect(Number.isFinite(link.score![i])).toBe(true);
      }
    }

    // The partial-run wasm scores must match the first savedSteps elements
    // of the VM oracle's full-run scores: same model, same inputs, same
    // analytic core -- the difference is purely how many rows are passed
    // through the from-wasm FFI.  This is the strongest assertion against
    // stale-tail data because uninit slab bytes would produce arbitrary
    // values that the VM oracle does not.
    const vmSim = await model.simulate({}, { engine: 'vm' });
    await vmSim.runToEnd();
    const vmLinks = await vmSim.getLinks();

    const vmByKey = linksByKey(vmLinks);
    const wasmByKey = linksByKey(wasmLinks);
    for (const [key, vmLink] of vmByKey) {
      const wasmLink = wasmByKey.get(key);
      expect(wasmLink).toBeDefined();
      if (vmLink.score === undefined) {
        expect(wasmLink!.score).toBeUndefined();
      } else {
        expect(wasmLink!.score).toBeDefined();
        expect(wasmLink!.score!.length).toBe(savedSteps);
        // VM score is the full-run series; take its first savedSteps to
        // compare against the partial-run wasm series.
        expectScoresClose(wasmLink!.score!, vmLink.score.subarray(0, savedSteps));
      }
    }

    await wasmSim.dispose();
    await vmSim.dispose();
  });

  it('Run.links populated for wasm LTM run', async () => {
    const model = await project.mainModel();
    const vmRun = await model.run({}, { engine: 'vm' });
    const wasmRun = await model.run({}, { engine: 'wasm' });

    expect(wasmRun).toBeInstanceOf(Run);
    const [vmLinks, wasmLinks] = await Promise.all([vmRun.links(), wasmRun.links()]);
    expect(wasmLinks.length).toBeGreaterThan(0);

    // The Run-level link set, polarities, and scores match the VM run.
    const vmByKey = linksByKey(vmLinks);
    const wasmByKey = linksByKey(wasmLinks);
    expect(wasmByKey.size).toBe(vmByKey.size);
    expect([...wasmByKey.keys()].sort()).toEqual([...vmByKey.keys()].sort());

    for (const [key, vmLink] of vmByKey) {
      const wasmLink = wasmByKey.get(key);
      expect(wasmLink).toBeDefined();
      expect(wasmLink!.polarity).toBe(vmLink.polarity);
      if (vmLink.score === undefined) {
        expect(wasmLink!.score).toBeUndefined();
      } else {
        expect(wasmLink!.score).toBeDefined();
        expectScoresClose(wasmLink!.score!, vmLink.score);
      }
    }
  });
});

// AC3.2 (TS side): an LTM model the wasm backend cannot compile rejects from
// Model.simulate({engine:'wasm'}) as a thrown Error -- the
// DirectBackend deliberately has no VM fallback (see src/engine/CLAUDE.md).
// The fixture in test/ltm_dynamic_range_unsupported/ is the same XMILE the
// engine/FFI Rust tests use (single source of truth), combining a feedback
// loop (so LTM is genuinely enabled) with SUM(source[lo:hi]) which the
// fully-unrolled wasm emitter cannot lower (GH #612). The VM still handles
// the dynamic-range subscript, so the same model still simulates on
// engine:'vm' -- confirming this is a wasm-only limitation.
function loadDynamicRangeUnsupportedXmile(): Uint8Array {
  const xmilePath = path.join(__dirname, '..', '..', '..', 'test', 'ltm_dynamic_range_unsupported', 'model.stmx');
  if (!fs.existsSync(xmilePath)) {
    throw new Error('Required test XMILE model not found: ' + xmilePath);
  }
  return fs.readFileSync(xmilePath);
}

describe('LTM on the wasm engine: unsupported model', () => {
  let project: Project;

  beforeAll(async () => {
    await loadWasm();
    project = await Project.open(loadDynamicRangeUnsupportedXmile());
  });

  afterAll(async () => {
    await project.dispose();
  });

  it('unsupported LTM model rejects on wasm but runs on vm', async () => {
    const model = await project.mainModel();

    // The wasm path rejects: the compile FFI returns a SimlinError that the
    // DirectBackend surfaces as a thrown Error (no silent VM fallback, no
    // silently-wrong result slab). We do not pin the exact error text -- the
    // message is allowed to evolve -- only that simulate rejects.
    await expect(model.simulate({}, { engine: 'wasm' })).rejects.toThrow();

    // The same model simulates fine on the VM with LTM enabled: confirming
    // the limitation is wasm-backend-specific, not a structural model error.
    const vmSim = await model.simulate({}, { engine: 'vm' });
    await vmSim.runToEnd();
    const stepCount = await vmSim.getStepCount();
    expect(stepCount).toBeGreaterThan(0);

    // The VM analyzer must have produced at least one causal link on the
    // model (the feedback loop in the fixture); this is the secondary AC3.2
    // sanity check that LTM is genuinely on.
    const links = await vmSim.getLinks();
    expect(links.length).toBeGreaterThan(0);

    await vmSim.dispose();
  });
});
