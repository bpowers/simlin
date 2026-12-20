// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// What becomes of an edit when the project is closed right after it, and when
// the controller says that something is not saved: against the fake engine,
// whose patches and saves wait for as long as a test likes. The Editor's and
// the host's part is in hosted-web-editor-leaving.test.tsx, and all of it in a
// browser in src/app/e2e/leaving.spec.ts.

import { describe, it, expect } from '@rstest/core';

import type { StockFlowView } from '@simlin/core/datamodel';
import type { JsonProjectPatch } from '@simlin/engine';

import { ProjectController, type ProjectControllerConfig } from '../project-controller';
import {
  makeControllerConfig,
  makeFakeEngine,
  makeGate,
  validProjectJson,
  type FakeEngine,
  type FakeEngineOptions,
} from './fake-engine';
import { editView } from './support/view-edit';

type Save = ProjectControllerConfig['save'];

interface Desk {
  readonly controller: ProjectController;
  readonly engine: FakeEngine;
  readonly errors: Error[];
  /** The equation of `a` in each save, in turn. */
  readonly saved: string[];
}

/** A project of one variable, `a`, whose equation the tests edit. */
async function desk(
  options: FakeEngineOptions = {},
  save: Save = async (_project, version) => version + 1,
  over: Partial<ProjectControllerConfig> = {},
): Promise<Desk> {
  let [equation, x] = ['1', 0];
  const engine = makeFakeEngine({
    json: () =>
      validProjectJson({
        auxiliaries: [{ name: 'a', equation }],
        mainViewElements: [{ type: 'aux', uid: 1, name: 'a', x, y: 0 }],
      }),
    onApplyPatch: (patch) => {
      for (const op of patch.models?.[0].ops ?? []) {
        if (op.type === 'upsertAux') {
          equation = op.payload.aux.equation!;
        } else if (op.type === 'upsertView') {
          ({ x } = op.payload.view.elements[0] as { x: number });
        }
      }
    },
    ...options,
  });
  const saved: string[] = [];
  const { config, errors } = makeControllerConfig({
    engine,
    format: 'json',
    save: (project, version) => {
      saved.push(/"equation":"(.*?)"/.exec(project.data as string)![1]);
      return save(project, version);
    },
  });
  const controller = new ProjectController({ ...config, ...over });
  await controller.openInitialProject();
  await controller.whenIdle();
  return { controller, engine, errors, saved };
}

function edit({ controller }: Desk, equation: string): Promise<boolean> {
  const ops = [{ type: 'upsertAux' as const, payload: { aux: { name: 'a', equation } } }];
  return controller.enqueueModelEdit({
    label: 'equation',
    buildPatch: () => ({ models: [{ name: 'main', ops }] }) as JsonProjectPatch,
  });
}

function move({ controller }: Desk, dx: number): Promise<boolean> {
  const view = controller.getView() as StockFlowView;
  const elements = view.elements.map((el) => ('x' in el ? { ...el, x: el.x + dx } : el));
  return editView(controller, 'move', { ...view, elements } as StockFlowView);
}

const unsaved = ({ controller }: Desk): boolean => controller.getSnapshot().unsaved;
const pause = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 5));
/** Waits until so many saves were sent. */
async function sent(d: Desk, saves: number): Promise<void> {
  while (d.saved.length < saves) {
    await pause();
  }
}

describe('closing a project', () => {
  it('applies and saves the edits that are still on their way, and then lets the engine go', async () => {
    const gate = makeGate();
    const d = await desk({ applyPatchGate: gate.wait });
    const edits = [edit(d, '2'), move(d, 10), edit(d, '3')];
    const closed = d.controller.close();
    await pause();
    expect(d.saved).toEqual([]);
    expect(d.engine.disposeCount).toBe(0);
    gate.open();
    expect(await closed).toBe(true);
    expect(await Promise.all(edits)).toEqual([true, true, true]);
    expect(d.saved.at(-1)).toBe('3');
    expect(d.engine.disposeCount).toBe(1);
    expect(d.errors).toEqual([]);
  });

  it('waits for the save on its way, and for the one behind it', async () => {
    const gates = [makeGate(), makeGate()];
    let saves = 0;
    const d = await desk({}, async (_project, version) => {
      await gates[saves++].wait();
      return version + 1;
    });
    await edit(d, '2');
    await sent(d, 1);
    await edit(d, '3');
    let done = false;
    const closed = d.controller.close().then((all) => {
      done = true;
      return all;
    });
    gates[0].open();
    await sent(d, 2);
    await pause();
    expect([done, d.saved]).toEqual([false, ['2', '3']]);
    gates[1].open();
    expect(await closed).toBe(true);
  });

  it('takes an undo that is on its way, and an edit made while the editor is torn down', async () => {
    const d = await desk();
    await edit(d, '2');
    await d.controller.whenIdle();
    const closed = d.controller.close();
    const late = edit(d, '3');
    expect(await closed).toBe(true);
    expect(await late).toBe(true);
    expect(d.saved).toEqual(['2', '3']);

    const undone = await desk();
    await edit(undone, '2');
    await undone.controller.whenIdle();
    undone.controller.undoRedo('undo');
    expect(await undone.controller.close()).toBe(true);
    expect(undone.saved).toHaveLength(2);
  });

  it('looks nothing up for a person who has left, and lets the engine go once all is saved', async () => {
    const gate = makeGate();
    const d = await desk({ applyPatchGate: gate.wait });
    void edit(d, '2');
    const closed = d.controller.close();
    gate.open();
    await closed;
    const { calls } = d.engine;
    expect(calls.slice(calls.lastIndexOf('serializeJson:save'))).toEqual(['serializeJson:save', 'dispose']);
  });

  it('does not wait, and saves nothing, when all is saved', async () => {
    const d = await desk();
    await edit(d, '2');
    await d.controller.whenIdle();
    d.controller.setViewport('main', { viewBox: { x: 5, y: 5, width: 100, height: 100 }, zoom: 1 });
    expect(await d.controller.close()).toBe(true);
    expect(d.saved).toEqual(['2']);
    expect(d.engine.disposeCount).toBe(1);

    // Nor for a project that is still being opened.
    const { config } = makeControllerConfig({ engine: makeFakeEngine(), format: 'json' });
    const opening = new ProjectController(config);
    void opening.openInitialProject();
    expect(await opening.close()).toBe(true);
    expect(opening.getSnapshot().project).toBeUndefined();
  });

  it('says when it could not save, after one more try at a save that had failed', async () => {
    const answers: Array<number | undefined> = [undefined, 7];
    const again = await desk({}, async () => answers.shift());
    await edit(again, '2');
    await again.controller.whenIdle();
    expect(await again.controller.close()).toBe(true);
    expect(again.saved).toEqual(['2', '2']);

    for (const fails of [async () => undefined, () => Promise.reject(new Error('no network'))]) {
      const d = await desk({}, fails);
      void edit(d, '2');
      expect(await d.controller.close()).toBe(false);
      expect(d.engine.disposeCount).toBe(1);
    }

    const unreadable = await desk();
    unreadable.engine.serializeJson = (_format, includeStdlib) =>
      includeStdlib ? Promise.resolve(validProjectJson()) : Promise.reject(new Error('cannot be read'));
    void edit(unreadable, '2');
    expect(await unreadable.controller.close()).toBe(false);
  });
});

describe('what is not saved', () => {
  it('is an edit from when it is made until a save that has it is acknowledged', async () => {
    const [applied, first, second] = [makeGate(), makeGate(), makeGate()];
    const gates = [first, second];
    const d = await desk({ applyPatchGate: applied.wait }, async (_project, version) => {
      await gates.shift()!.wait();
      return version + 1;
    });
    const heard: boolean[] = [];
    d.controller.subscribe(() => heard.push(unsaved(d)));
    expect(unsaved(d)).toBe(false);
    void edit(d, '2');
    expect(heard).toEqual([true]);
    applied.open();
    await sent(d, 1);
    // It has landed, and is on its way to the host. Another lands meanwhile.
    expect([d.saved, unsaved(d)]).toEqual([['2'], true]);
    await edit(d, '3');
    first.open();
    await sent(d, 2);
    expect([d.saved, unsaved(d)]).toEqual([['2', '3'], true]);
    second.open();
    await d.controller.whenIdle();
    expect(unsaved(d)).toBe(false);
    expect(heard.at(-1)).toBe(false);
    await d.controller.dispose();
  });

  it('is an edit whose save failed, until the next one that goes well', async () => {
    const answers: Array<number | undefined> = [undefined, 7];
    const d = await desk({}, async () => answers.shift());
    await edit(d, '2');
    await d.controller.whenIdle();
    expect(unsaved(d)).toBe(true);
    await edit(d, '3');
    await d.controller.whenIdle();
    expect(unsaved(d)).toBe(false);
    await d.controller.dispose();
  });

  it('is not a window that was moved, nor an edit that was refused', async () => {
    const d = await desk({
      applyPatchThrows: (patch) => (patch.models?.[0].ops[0].type === 'upsertAux' ? new Error('no') : undefined),
    });
    d.controller.setViewport('main', { viewBox: { x: 5, y: 5, width: 100, height: 100 }, zoom: 1 });
    expect(unsaved(d)).toBe(false);
    await d.controller.whenIdle();
    void edit(d, '2');
    expect(unsaved(d)).toBe(true);
    await d.controller.whenIdle();
    expect(unsaved(d)).toBe(false);
    expect(d.saved).toEqual([]);
    await d.controller.dispose();
  });

  it('is what the project was opened with, when that was never saved, and it is saved at once', async () => {
    const { config } = makeControllerConfig({ engine: makeFakeEngine(), format: 'json' });
    const controller = new ProjectController({ ...config, initialProjectUnsaved: true });
    expect(controller.getSnapshot().unsaved).toBe(true);
    const d = await desk({}, undefined, { initialProjectUnsaved: true });
    expect(d.saved).toEqual(['1']);
    expect(unsaved(d)).toBe(false);
    await d.controller.dispose();
  });
});
