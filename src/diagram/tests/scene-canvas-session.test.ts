// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The copy that a person's hand edits, beside the real controller and the real
 * engine, which can be made slow or to refuse an edit. After every step, what
 * is drawn is what the copy draws afresh; and once nothing is under way, the
 * copy is what the controller has.
 *
 * Both copies are in one engine here, and in two in the app; the app's browser
 * journeys cover that.
 */

import { describe, it, expect, beforeAll, beforeEach, afterEach, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { canonicalize } from '@simlin/core/canonicalize';
import type { StockFlowView } from '@simlin/core/datamodel';
import { Project, type JsonProjectPatch } from '@simlin/engine';
import { DiagramDocument, SimlinError, type Press, type Tool } from '@simlin/engine/diagram-document';
import { SimlinErrorCode } from '@simlin/engine/internal/types';
import type { SceneElement } from '@simlin/engine/scene';

import { isStdlibModel } from '../module-navigation';
import { ProjectController, type EngineApi } from '../project-controller';
import { DiagramSession } from '../scene-canvas/session';
import { loadEngine } from './support/engine';
import { editView } from './support/view-edit';

const repo = path.join(__dirname, '..', '..', '..');

interface Desk {
  readonly controller: ProjectController;
  readonly session: DiagramSession;
  readonly errors: string[];
  readonly lost: () => number;
  /** Whether the last of these said that something was not done. */
  readonly undone: () => boolean | undefined;
  /** How often what a gesture was planned on was replaced. */
  readonly replaced: () => number;
  readonly show: (modelName: string) => void;
  /** While set, edits wait in the engine. */
  hold: Promise<void> | undefined;
  /** The next edits that the engine refuses. */
  refuse: number;
  /** Every patch that reached the engine. */
  readonly patches: JsonProjectPatch[];
}

const place = ({ shapes }: SceneElement): { x: number; y: number } => {
  const shape = shapes.find((s) => s.type !== 'path')!;
  return shape.type === 'circle'
    ? { x: shape.cx, y: shape.cy }
    : shape.type === 'rect'
      ? { x: shape.x + shape.width / 2, y: shape.y + shape.height / 2 }
      : { x: NaN, y: NaN };
};

describe('DiagramSession', () => {
  let desks: Desk[] = [];

  beforeAll(async () => {
    await loadEngine();
  });

  afterEach(async () => {
    for (const desk of desks) {
      desk.hold = undefined;
      desk.session.dispose();
      await desk.controller.dispose();
    }
    desks = [];
    rs.restoreAllMocks();
  });

  async function stored(file: string): Promise<Uint8Array> {
    const imported = await Project.open(fs.readFileSync(path.join(repo, file)));
    const data = await imported.serializeProtobuf();
    await imported.dispose();
    return data;
  }

  /** A project with a module of its own and one of the library's. */
  async function withDelay(): Promise<Uint8Array> {
    const aux = (uid: number, name: string): object => ({ type: 'aux', uid, name, x: uid * 80, y: 90 });
    const child = {
      name: 'child',
      stocks: [],
      flows: [],
      auxiliaries: ['a', 'b'].map((name) => ({ name, equation: '1' })),
      views: [{ elements: [aux(1, 'a'), aux(2, 'b')] }],
    };
    const project = await Project.openJson(
      JSON.stringify({
        name: 'delay',
        simSpecs: { startTime: 0, endTime: 1 },
        models: [
          {
            ...child,
            name: 'main',
            views: [{ elements: [aux(3, 'a')] }],
            modules: [
              { name: 'own', modelName: 'child' },
              { name: 'delayed', modelName: 'stdlib\u205asmth1' },
            ],
          },
          child,
        ],
      }),
    );
    const data = await project.serializeProtobuf();
    await project.dispose();
    return data;
  }

  async function open(file: string | Uint8Array): Promise<Desk> {
    const data = typeof file === 'string' ? await stored(file) : file;
    const errors: string[] = [];
    let lost = 0;
    let undone: boolean | undefined;
    let replaced = 0;
    let shown: string | undefined;
    const controller = new ProjectController({
      initialProjectVersion: 1,
      input: { format: 'protobuf', data },
      openProtobuf: async (bytes) => {
        const project = await Project.openProtobuf(bytes);
        const applyPatch = project.applyPatch.bind(project);
        project.applyPatch = async (patch, options) => {
          await desk.hold;
          desk.patches.push(patch);
          if (desk.refuse > 0) {
            desk.refuse--;
            throw new Error('refused');
          }
          return applyPatch(patch, options);
        };
        return project as unknown as EngineApi;
      },
      openJson: () => Promise.reject(new Error('unused')),
      save: async (_project, version) => version + 1,
      onError: (e) => errors.push(e.message),
    });
    await controller.openInitialProject();
    await controller.whenIdle();
    const session = new DiagramSession(
      {
        submit: (edit) => controller.enqueueEnginePatch(edit),
        onError: (message) => errors.push(message),
        onLost: (notDone) => {
          lost++;
          undone = notDone;
        },
        onUnsent: () => {},
      },
      controller.getSnapshot().committed!,
      'main',
    );
    controller.subscribe(() => {
      const { committed, modelName, editsQueued } = controller.getSnapshot();
      session.follow(committed!, shown ?? modelName, editsQueued);
    });
    session.onChange = (change) => {
      replaced += change === 'replaced' ? 1 : 0;
    };
    const desk: Desk = {
      controller,
      session,
      errors,
      lost: () => lost,
      undone: () => undone,
      replaced: () => replaced,
      show: (modelName) => {
        shown = modelName;
        const { committed, editsQueued } = controller.getSnapshot();
        session.follow(committed!, modelName, editsQueued);
      },
      hold: undefined,
      refuse: 0,
      patches: [],
    };
    desks.push(desk);
    return desk;
  }

  const drawn = (desk: Desk): SceneElement[] => [...desk.session.picture.elements()];
  const names = (desk: Desk): string[] =>
    drawn(desk).flatMap((el) =>
      el.label && el.kind !== 'alias' ? [el.label.lines.map((l) => l.text).join('\n')] : [],
    );
  const named = (desk: Desk, ident: string): SceneElement =>
    drawn(desk).find((el) => el.ident === ident && el.kind !== 'alias')!;

  /** The controller's project, drawn afresh. */
  function committed(desk: Desk): readonly SceneElement[] {
    const document = DiagramDocument.open(desk.controller.getSnapshot().committed as Uint8Array);
    const { elements } = document.scene('main');
    document.dispose();
    return elements;
  }

  /** Waits for everything under way, and holds the two copies to each other. */
  async function settled(desk: Desk): Promise<void> {
    await desk.controller.whenIdle();
    await Promise.resolve();
    expect(drawn(desk)).toEqual(committed(desk));
  }

  const press = (desk: Desk, x: number, y: number, over: Partial<Press> = {}): Press => ({
    x,
    y,
    hit: desk.session.hitTest(x, y, 4),
    tool: undefined,
    selection: [],
    toggle: false,
    pointer: 'mouse',
    targetSlop: 4,
    ...over,
  });

  function drag(desk: Desk, from: { x: number; y: number }, to: { x: number; y: number }, tool?: Tool): void {
    expect(desk.session.begin(press(desk, from.x, from.y, { tool }))).toBe(true);
    desk.session.move((from.x + to.x) / 2, (from.y + to.y) / 2);
    desk.session.release(to.x, to.y);
  }
  const by = (p: { x: number; y: number }, x: number, y: number): { x: number; y: number } => ({
    x: p.x + x,
    y: p.y + y,
  });

  function gate(desk: Desk): () => void {
    let release!: () => void;
    desk.hold = new Promise((resolve) => {
      release = () => {
        desk.hold = undefined;
        resolve();
      };
    });
    return release;
  }

  const FISH = 'default_projects/fishbanks/model.xmile';

  it('lands a drag at once, and the project follows', async () => {
    const desk = await open(FISH);
    const release = gate(desk);
    const before = place(named(desk, 'fish_stock'));
    drag(desk, before, by(before, 40, -30));
    expect(place(named(desk, 'fish_stock'))).toEqual(by(before, 40, -30));
    expect(committed(desk)).not.toEqual(drawn(desk));
    // What the panels read follows at once as well.
    const shown = desk.controller.getView()!.elements.find((el) => el.uid === named(desk, 'fish_stock').uid);
    expect(shown).toMatchObject(by(before, 40, -30));
    release();
    await settled(desk);
    expect(place(named(desk, 'fish_stock'))).toEqual(by(before, 40, -30));
    expect(desk.replaced()).toBe(0);
    expect(desk.patches).toHaveLength(1);
  });

  it('lands several edits before the first one is through, and ends in step', async () => {
    const desk = await open(FISH);
    const release = gate(desk);
    for (const ident of ['fish_stock', 'ships_in_harbor', 'fish_stock', 'ships_at_sea']) {
      const at = place(named(desk, ident));
      drag(desk, at, by(at, 25, 15));
    }
    const mine = drawn(desk);
    release();
    await settled(desk);
    expect(drawn(desk)).toEqual(mine);
    expect(desk.replaced()).toBe(0);
  });

  it('takes back an edit the engine refuses, and those made after it, and says so', async () => {
    const desk = await open(FISH);
    const before = drawn(desk);
    const release = gate(desk);
    desk.refuse = 1;
    const at = place(named(desk, 'fish_stock'));
    drag(desk, at, by(at, 40, -30));
    drag(desk, by(at, 40, -30), by(at, 90, -30));
    release();
    await settled(desk);
    expect(drawn(desk)).toEqual(before);
    expect(desk.errors).toEqual(['refused (1 later edit discarded)']);
    expect(desk.replaced()).toBe(1);
    // And goes on from there.
    drag(desk, at, by(at, 10, 10));
    await settled(desk);
    expect(place(named(desk, 'fish_stock'))).toEqual(by(at, 10, 10));
  });

  it('follows undo and redo', async () => {
    const desk = await open(FISH);
    const before = drawn(desk);
    const at = place(named(desk, 'fish_stock'));
    drag(desk, at, by(at, 40, -30));
    const after = drawn(desk);
    await settled(desk);
    desk.controller.undoRedo('undo');
    await settled(desk);
    expect(drawn(desk)).toEqual(before);
    desk.controller.undoRedo('redo');
    await settled(desk);
    expect(drawn(desk)).toEqual(after);
  });

  it('takes back an edit that comes while an undo is on its way, which it was not made for', async () => {
    const desk = await open(FISH);
    const before = drawn(desk);
    const at = place(named(desk, 'fish_stock'));
    drag(desk, at, by(at, 40, -30));
    await settled(desk);
    desk.controller.undoRedo('undo');
    drag(desk, by(at, 40, -30), by(at, 90, -30));
    await settled(desk);
    expect(drawn(desk)).toEqual(before);
    expect(desk.patches).toHaveLength(1);
    expect(desk.controller.canRedo()).toBe(true);
    // The person did nothing wrong, and is told of nothing.
    expect(desk.errors).toEqual([]);
  });

  it('takes an edit made in a panel, and drops a drag that was planned without it', async () => {
    const desk = await open(FISH);
    const at = place(named(desk, 'fish_stock'));
    const view = desk.controller.getView()!;
    const moved: StockFlowView = {
      ...view,
      elements: view.elements.map((el) => (el.type === 'aux' ? { ...el, x: el.x + 60 } : el)),
    };
    desk.session.begin(press(desk, at.x, at.y));
    desk.session.move(at.x + 30, at.y);
    await editView(desk.controller, 'elsewhere', moved);
    expect(desk.replaced()).toBe(1);
    expect(desk.session.release(at.x + 30, at.y)).toBeUndefined();
    await settled(desk);
    expect(place(named(desk, 'fish_stock'))).toEqual(at);
  });

  it('keeps a drag going through a change that is not drawn', async () => {
    const desk = await open(FISH);
    const at = place(named(desk, 'fish_stock'));
    desk.session.begin(press(desk, at.x, at.y));
    desk.session.move(at.x + 30, at.y);
    desk.controller.setViewport('main', { viewBox: { x: 5, y: 6, width: 700, height: 500 }, zoom: 2 });
    await desk.controller.enqueueModelEdit({
      label: 'units',
      buildPatch: () => ({
        models: [{ name: 'main', ops: [{ type: 'setUnits', payload: { ident: 'fish_stock', units: 'fish' } }] }],
      }),
    });
    expect(desk.replaced()).toBe(0);
    desk.session.release(at.x + 30, at.y);
    await settled(desk);
    expect(place(named(desk, 'fish_stock'))).toEqual(by(at, 30, 0));
    expect(desk.replaced()).toBe(0);
  });

  it('takes back what its own engine refuses, and says why', async () => {
    const desk = await open(FISH);
    const before = drawn(desk);
    const refuse = (): void => {
      rs.spyOn(DiagramDocument.prototype, 'apply').mockImplementationOnce(() => {
        throw new SimlinError('no room for it', SimlinErrorCode.Generic);
      });
    };
    const at = place(named(desk, 'fish_stock'));
    for (const edit of [
      () => drag(desk, at, by(at, 40, -30)),
      () => desk.session.tap(press(desk, 900, 700, { tool: 'aux' })),
      () => desk.session.delete([named(desk, 'fish_stock').uid]),
    ]) {
      refuse();
      edit();
      expect(drawn(desk)).toEqual(before);
      expect(desk.session.waiting).toBeUndefined();
    }
    expect(desk.errors).toEqual(['no room for it', 'no room for it', 'no room for it']);
    await settled(desk);
    expect(desk.patches).toEqual([]);
  });

  describe('a new element', () => {
    const spot = { x: 900, y: 700 };

    it('is drawn at once, sent with its first name, and is one step of undo', async () => {
      const desk = await open(FISH);
      const before = drawn(desk);
      const outcome = desk.session.tap(press(desk, spot.x, spot.y, { tool: 'aux' }))!;
      expect(outcome.selection).toEqual([outcome.handoff]);
      expect(desk.session.waiting).toBe(outcome.handoff);
      expect(names(desk)).toContain('New Variable');
      await desk.controller.whenIdle();
      expect(desk.patches).toEqual([]);

      expect(desk.session.name(outcome.handoff!, 'Price of fish')).toBeUndefined();
      expect(desk.session.waiting).toBeUndefined();
      expect(names(desk)).toContain('Price of fish');
      await settled(desk);
      expect(desk.patches).toHaveLength(1);
      expect(desk.controller.getModel()!.variables.has('price_of_fish')).toBe(true);
      desk.controller.undoRedo('undo');
      await settled(desk);
      expect(drawn(desk)).toEqual(before);
      expect(desk.controller.canUndo()).toBe(false);
    });

    it('keeps the name it was offered when that is what is entered', async () => {
      const desk = await open(FISH);
      const { handoff } = desk.session.tap(press(desk, spot.x, spot.y, { tool: 'stock' }))!;
      expect(desk.session.name(handoff!, desk.session.nameOf(handoff!)!)).toBeUndefined();
      await settled(desk);
      expect(names(desk)).toContain('New Stock');
    });

    for (const [how, giveUp] of [
      ['Escape', (desk: Desk): unknown => desk.session.cancelName()],
      ['an empty name', (desk: Desk, uid: number): unknown => desk.session.name(uid, '  ')],
    ] as const) {
      it(`leaves nothing when ${how} gives up its name`, async () => {
        const desk = await open(FISH);
        const before = drawn(desk);
        const stock = place(named(desk, 'fish_stock'));
        desk.session.begin(press(desk, stock.x, stock.y, { tool: 'flow' }));
        const { handoff } = desk.session.release(900, 700)!;
        expect(drawn(desk).length).toBeGreaterThan(before.length);
        giveUp(desk, handoff!);
        expect(drawn(desk)).toEqual(before);
        await settled(desk);
        expect(desk.patches).toEqual([]);
        expect(desk.controller.canUndo()).toBe(false);
      });
    }

    it('goes when an edit it was made on top of is refused', async () => {
      const desk = await open(FISH);
      const before = drawn(desk);
      const release = gate(desk);
      desk.refuse = 1;
      const at = place(named(desk, 'fish_stock'));
      drag(desk, at, by(at, 40, -30));
      desk.session.tap(press(desk, spot.x, spot.y, { tool: 'aux' }));
      release();
      await settled(desk);
      expect(desk.session.waiting).toBeUndefined();
      expect(drawn(desk)).toEqual(before);
      expect(desk.replaced()).toBe(1);
    });

    it('stays through an edit that lands meanwhile', async () => {
      const desk = await open(FISH);
      const at = place(named(desk, 'fish_stock'));
      drag(desk, at, by(at, 40, -30));
      const { handoff } = desk.session.tap(press(desk, spot.x, spot.y, { tool: 'aux' }))!;
      await desk.controller.whenIdle();
      expect(desk.replaced()).toBe(0);
      expect(desk.session.name(handoff!, 'Price')).toBeUndefined();
      await settled(desk);
      expect(names(desk)).toContain('Price');
    });

    it('has a name of its own beside one still on its way', async () => {
      const desk = await open(FISH);
      const release = gate(desk);
      for (const x of [900, 1000]) {
        const { handoff } = desk.session.tap(press(desk, x, 700, { tool: 'aux' }))!;
        desk.session.name(handoff!, desk.session.nameOf(handoff!)!);
      }
      expect(names(desk)).toEqual(expect.arrayContaining(['New Variable', 'New Variable 1']));
      release();
      await settled(desk);
    });
  });

  it('renames, keeps the spelling, and refuses a name that is taken without changing anything', async () => {
    const desk = await open(FISH);
    const { uid } = named(desk, 'fish_stock');
    expect(desk.session.nameOf(uid)).toBe('Fish stock');
    const before = drawn(desk);
    expect(desk.session.name(uid, 'Harvest Rate')).toBe("A variable named 'Harvest Rate' already exists");
    expect(drawn(desk)).toEqual(before);
    // As it was: nothing to send.
    expect(desk.session.name(uid, 'Fish stock')).toBeUndefined();
    await settled(desk);
    expect(desk.patches).toEqual([]);

    for (const [typed, stored] of [
      ['Fish\nin the sea', 'Fish\\nin the sea'],
      ['FISH in the sea', 'FISH in the sea'],
      ['Goal 1.5', '"Goal 1.5"'],
    ] as const) {
      expect(desk.session.name(uid, typed)).toBeUndefined();
      expect(desk.session.nameOf(uid)).toBe(typed);
      await settled(desk);
      expect(desk.controller.getModel()!.variables.has(canonicalize(stored))).toBe(true);
      expect(desk.controller.getView()!.elements.find((el) => el.uid === uid)).toMatchObject({ name: stored });
    }
  });

  it('deletes what is selected, and what cannot be without it', async () => {
    const desk = await open(FISH);
    const stock = named(desk, 'fish_stock');
    const release = gate(desk);
    desk.session.delete([stock.uid]);
    expect(named(desk, 'fish_stock')).toBeUndefined();
    // And at once for what reads the controller's view.
    expect(desk.controller.getView()!.elements.some(({ uid }) => uid === stock.uid)).toBe(false);
    release();
    await settled(desk);
    expect(desk.controller.getModel()!.variables.has('fish_stock')).toBe(false);
  });

  it('is told of no simulation to run by an edit that only moves something, and of one by an edit that does not', async () => {
    const desk = await open(FISH);
    const ran = rs.spyOn(desk.controller as unknown as { runSim: () => Promise<void> }, 'runSim');
    const at = place(named(desk, 'fish_stock'));
    drag(desk, at, by(at, 40, -30));
    await settled(desk);
    expect(ran).not.toHaveBeenCalled();
    desk.session.delete([named(desk, 'fish_stock').uid]);
    await settled(desk);
    expect(ran).toHaveBeenCalled();
  });

  it('shows the other models of the project, and a library model, which is not stored with it', async () => {
    const desk = await open(await withDelay());
    const own = drawn(desk);
    const models = [...desk.controller.getProject()!.models.keys()].filter((name) => name !== 'main');
    expect(models.some(isStdlibModel)).toBe(true);
    for (const model of [...models, ...models]) {
      desk.show(model);
      const shapes = drawn(desk).filter((el) => el.kind === 'stock' || el.kind === 'aux');
      expect(shapes.length).toBeGreaterThan(1);
      expect(drawn(desk)).not.toEqual(own);
      const { x, y } = place(shapes[0]);
      expect(desk.session.hitTest(x, y, 0)?.uid).toBeDefined();
      expect(desk.session.tap(press(desk, x, y))?.selection).toHaveLength(1);
    }
    // A drag does not go over to another model.
    const at = place(drawn(desk).find((el) => el.kind === 'stock' || el.kind === 'aux')!);
    desk.session.begin(press(desk, at.x, at.y));
    desk.session.move(at.x + 30, at.y);
    desk.show('main');
    expect(desk.session.move(at.x + 60, at.y)).toBeUndefined();
    expect(drawn(desk)).toEqual(own);
    await settled(desk);
  });

  describe('when the engine breaks down', () => {
    // Read before any is replaced, so that one can break down again.
    const ORIGINALS = { ...Object.getOwnPropertyDescriptors(DiagramDocument.prototype) };
    const breakDown = (method: 'apply' | 'planRename' | 'planDelete' | 'scene' | 'hitTest', times: number): void => {
      const prototype = DiagramDocument.prototype as unknown as Record<string, unknown>;
      const original = ORIGINALS[method].value as (...args: unknown[]) => unknown;
      let left = times;
      rs.spyOn(prototype as never, method as never).mockImplementation(function (this: unknown, ...args: unknown[]) {
        if (left-- > 0) {
          throw new WebAssembly.RuntimeError('unreachable');
        }
        return original.apply(this, args);
      } as never);
    };

    const NOT_DONE =
      'Something went wrong in the diagram, and the last thing you did there was not done. Everything before it is kept.';
    beforeEach(() => void rs.spyOn(console, 'error').mockImplementation(() => {}));
    const made = (desk: Desk): string[] => names(desk).filter((name) => /^(Price|New Variable)/.test(name));

    /** Has an element made, and most of its name typed. */
    function begin(desk: Desk, name = 'Price of fish', y = 700): void {
      const { handoff } = desk.session.tap(press(desk, 900, y, { tool: 'aux' }))!;
      expect(desk.session.naming!.uid).toBe(handoff);
      desk.session.typeName(name);
    }

    for (const [when, breaks] of [
      ['while it waits', (desk: Desk) => (breakDown('hitTest', 1), desk.session.hitTest(0, 0, 0))],
      ['over its name', (desk: Desk) => (breakDown('apply', 1), desk.session.finishName())],
      ['over a delete, which finishes the name', (desk: Desk) => (breakDown('apply', 1), desk.session.leaveName())],
    ] as const) {
      for (const busy of [false, true]) {
        it(`makes the new element good, ${when}${busy ? ', once the edit on its way is through' : ''}`, async () => {
          const desk = await open(FISH);
          const go = busy ? gate(desk) : () => {};
          const at = place(named(desk, 'fish_stock'));
          if (busy) {
            drag(desk, at, by(at, 40, -30));
          }
          begin(desk);
          breaks(desk);
          expect(desk.session.naming).toBeUndefined();
          expect(desk.session.unsent).toBe(busy);
          go();
          await settled(desk);
          await settled(desk);
          expect(made(desk)).toEqual(['Price of fish']);
          expect([desk.errors, desk.lost(), desk.session.unsent]).toEqual([[], 0, false]);
          expect(desk.patches).toHaveLength(busy ? 2 : 1);
          desk.controller.undoRedo('undo');
          await settled(desk);
          expect(made(desk)).toEqual([]);
        });
      }
    }

    it('makes it under the name it was drawn with when the one that was typed is taken, or cannot be given', async () => {
      const desk = await open(FISH);
      begin(desk, 'Fish stock');
      breakDown('hitTest', 1);
      desk.session.hitTest(0, 0, 0);
      await settled(desk);
      expect(made(desk)).toEqual(['New Variable']);
      expect(desk.errors).toEqual([]);

      begin(desk, 'Price of fish', 800);
      breakDown('planRename', 2);
      desk.session.finishName();
      await settled(desk);
      expect(made(desk).sort()).toEqual(['New Variable', 'New Variable 1']);
      expect([desk.errors, desk.lost()]).toEqual([[NOT_DONE], 0]);
    });

    it('makes it in its own model when another is shown by then', async () => {
      const desk = await open(await withDelay());
      const go = gate(desk);
      const at = place(named(desk, 'a'));
      drag(desk, at, by(at, 40, 0));
      begin(desk);
      breakDown('hitTest', 1);
      desk.session.hitTest(0, 0, 0);
      desk.show('child');
      expect(desk.session.leaveName()).toBe(false);
      go();
      await desk.controller.whenIdle();
      await desk.controller.whenIdle();
      expect(names(desk).sort()).toEqual(['a', 'b']);
      const { models } = desk.controller.getProject()!;
      expect(models.get('main')!.variables.has('price_of_fish')).toBe(true);
      expect(models.get('child')!.variables.has('price_of_fish')).toBe(false);
    });

    it('sends it as it is when there is no diagram any more, or the project is left', async () => {
      for (const end of ['lost', 'left'] as const) {
        const desk = await open(FISH);
        const go = gate(desk);
        const at = place(named(desk, 'fish_stock'));
        drag(desk, at, by(at, 40, 0));
        begin(desk);
        breakDown('hitTest', 1);
        desk.session.hitTest(0, 0, 0);
        if (end === 'lost') {
          breakDown('scene', 1);
        } else {
          desk.session.dispose();
        }
        go();
        await desk.controller.whenIdle();
        await desk.controller.whenIdle();
        expect(desk.controller.getModel()!.variables.has('new_variable'), end).toBe(true);
        expect(desk.lost()).toBe(end === 'lost' ? 1 : 0);
        rs.restoreAllMocks();
        rs.spyOn(console, 'error').mockImplementation(() => {});
      }
    });

    it('gives an element that was there the name that was being typed for it', async () => {
      const desk = await open(FISH);
      desk.session.openName(named(desk, 'fish_stock').uid);
      desk.session.typeName('Price of fish');
      breakDown('hitTest', 1);
      desk.session.hitTest(0, 0, 0);
      await settled(desk);
      expect(names(desk)).toContain('Price of fish');
      expect(desk.controller.getModel()!.variables.has('fish_stock')).toBe(false);
      expect(desk.errors).toEqual([]);
    });

    it('is over after a few in a row, also when nobody did anything', async () => {
      const desk = await open(FISH);
      breakDown('hitTest', 99);
      for (let i = 0; i < 9; i++) {
        desk.session.hitTest(i, i, 4);
      }
      expect([desk.lost(), desk.undone(), desk.errors]).toEqual([1, false, []]);
    });

    it('and is over, says of what was not done only when nothing was done since', async () => {
      for (const since of [false, true]) {
        const desk = await open(FISH);
        breakDown('planDelete', 1);
        desk.session.delete([named(desk, 'fish_stock').uid]);
        expect(desk.errors).toEqual([NOT_DONE]);
        if (since) {
          desk.session.delete([named(desk, 'fish_stock').uid]);
          await settled(desk);
        }
        breakDown('hitTest', 9);
        for (let i = 0; i < 9; i++) {
          desk.session.hitTest(i, i, 4);
        }
        expect([desk.lost(), desk.undone()]).toEqual([1, !since]);
        rs.restoreAllMocks();
        rs.spyOn(console, 'error').mockImplementation(() => {});
      }
    });

    it('is not over while things are done between them', async () => {
      const desk = await open(FISH);
      for (let i = 0; i < 5; i++) {
        breakDown('hitTest', 1);
        desk.session.hitTest(0, 0, 4);
        const at = place(named(desk, 'fish_stock'));
        drag(desk, at, by(at, 5, 0));
        await settled(desk);
      }
      expect([desk.lost(), desk.errors, desk.patches.length]).toEqual([0, [], 5]);
    });

    it('opens the project again, and says so', async () => {
      const desk = await open(FISH);
      const before = drawn(desk);
      breakDown('apply', 1);
      desk.session.delete([named(desk, 'fish_stock').uid]);
      expect(drawn(desk)).toEqual(before);
      expect(desk.errors).toEqual([NOT_DONE]);
      expect(desk.replaced()).toBe(1);
      expect(desk.lost()).toBe(0);
      const at = place(named(desk, 'fish_stock'));
      drag(desk, at, by(at, 40, -30));
      await settled(desk);
      expect(place(named(desk, 'fish_stock'))).toEqual(by(at, 40, -30));
    });

    it('shows an edit that was on its way once it lands', async () => {
      const desk = await open(FISH);
      const release = gate(desk);
      const at = place(named(desk, 'fish_stock'));
      drag(desk, at, by(at, 40, -30));
      breakDown('hitTest', 1);
      expect(desk.session.hitTest(at.x, at.y, 40)).toBeUndefined();
      // What was drawn stays, and there is no copy to do anything with.
      expect(place(named(desk, 'fish_stock'))).toEqual(by(at, 40, -30));
      expect(desk.session.hitTest(at.x + 40, at.y - 30, 0)).toBeUndefined();
      expect(desk.session.begin(press(desk, at.x + 40, at.y - 30))).toBe(false);
      desk.session.delete([named(desk, 'fish_stock').uid]);
      expect(desk.lost()).toBe(0);
      release();
      await settled(desk);
      expect(place(named(desk, 'fish_stock'))).toEqual(by(at, 40, -30));
      expect(desk.session.hitTest(at.x + 40, at.y - 30, 0)?.uid).toBe(named(desk, 'fish_stock').uid);
      expect(desk.patches).toHaveLength(1);
    });

    it('gives up when the project cannot be drawn again', async () => {
      const desk = await open(FISH);
      breakDown('scene', 2);
      desk.session.delete([named(desk, 'fish_stock').uid]);
      expect([desk.lost(), desk.undone(), desk.errors]).toEqual([1, true, []]);
      // Nothing more is asked of it.
      expect(desk.session.hitTest(0, 0, 0)).toBeUndefined();
      expect(desk.lost()).toBe(1);
    });
  });

  it('gives back what it held', async () => {
    const desk = await open(FISH);
    const { getMemory } = await import('@simlin/engine/internal/wasm');
    const committedBytes = desk.controller.getSnapshot().committed!;
    const sitting = (): void => {
      for (let i = 0; i < 40; i++) {
        const session = new DiagramSession(
          { submit: () => Promise.resolve(true), onError: () => {}, onLost: () => {}, onUnsent: () => {} },
          committedBytes,
          'main',
        );
        const { handoff } = session.tap({ ...press(desk, 900, 700), tool: 'aux', hit: undefined })!;
        expect(session.name(handoff!, 'x')).toBeUndefined();
        const at = place(named(desk, 'fish_stock'));
        session.begin({ ...press(desk, at.x, at.y), hit: session.hitTest(at.x, at.y, 0) });
        session.release(at.x + 50, at.y);
        session.tap({ ...press(desk, 990, 700), tool: 'stock', hit: undefined });
        session.dispose();
      }
    };
    sitting();
    const before = getMemory().buffer.byteLength;
    for (let i = 0; i < 10; i++) {
      sitting();
    }
    expect(getMemory().buffer.byteLength).toBe(before);
  });
});
