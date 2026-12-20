// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The synchronous document against the real engine. The planning rules are
 * tested where they are written (`src/simlin-edit/src/editing`); this holds the
 * binding: that each field of a press reaches the engine, that what a drag shows
 * is what letting go lands, that a refusal throws and changes nothing, and that
 * nothing is kept.
 */

import { describe, it, expect, beforeAll, afterEach } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { getMemory } from '@simlin/engine/internal/wasm';

import { Project, configureWasm, ready, resetWasm } from '../src';
import type { JsonProject } from '../src';
import { DiagramDocument, type Drag, type Press } from '../src/diagram-document';
import type { SceneElement } from '../src/scene';

const at = (element: SceneElement): { x: number; y: number } => {
  const shape = element.shapes.find((s) => s.type === 'circle' || s.type === 'rect')!;
  return shape.type === 'circle'
    ? { x: shape.cx, y: shape.cy }
    : shape.type === 'rect'
      ? { x: shape.x + shape.width / 2, y: shape.y + shape.height / 2 }
      : { x: NaN, y: NaN };
};

describe('DiagramDocument', () => {
  let stored: Uint8Array;
  let open: Array<DiagramDocument | Drag> = [];

  beforeAll(async () => {
    await resetWasm();
    configureWasm({ source: fs.readFileSync(path.join(__dirname, '..', 'core', 'libsimlin.wasm')) });
    await ready();
    const model = path.join(__dirname, '..', '..', '..', 'default_projects', 'fishbanks', 'model.xmile');
    const project = await Project.open(fs.readFileSync(model));
    stored = await project.serializeProtobuf();
    await project.dispose();
  });

  afterEach(() => {
    open.forEach((held) => held.dispose());
    open = [];
  });

  function fishbanks(): DiagramDocument {
    const document = DiagramDocument.open(stored);
    open.push(document);
    return document;
  }

  function named(document: DiagramDocument, ident: string): SceneElement {
    return document.scene('main').elements.find((el) => el.ident === ident && el.kind !== 'alias')!;
  }

  const press = (over: Partial<Press>): Press => ({
    x: 0,
    y: 0,
    hit: undefined,
    tool: undefined,
    selection: [],
    toggle: false,
    pointer: 'mouse',
    targetSlop: 0,
    ...over,
  });

  /** A press where an element is, as the engine finds it there. */
  function pressOn(document: DiagramDocument, element: SceneElement, over: Partial<Press> = {}): Press {
    const p = at(element);
    return press({ ...p, hit: document.hitTest('main', p.x, p.y, 0), ...over });
  }

  function drag(document: DiagramDocument, from: Press): Drag {
    const begun = document.drag('main', from)!;
    expect(begun).toBeDefined();
    open.push(begun);
    return begun;
  }

  it('opens a stored project, draws it, and stores it again', async () => {
    const document = fishbanks();
    const scene = document.scene('main');
    expect(scene.modelName).toBe('main');
    expect(scene.elements.length).toBeGreaterThan(20);
    expect(Buffer.compare(document.serialize(), stored)).toBe(0);
    expect(() => document.scene('no such model')).toThrow(/no such model/);
    expect(() => DiagramDocument.open(new Uint8Array([1, 2, 3]))).toThrow();
  });

  it('gives the engine`s own picture, as a file gets it', async () => {
    const project = await Project.openProtobuf(stored);
    expect(fishbanks().svg('main')).toBe(await project.renderSvgString('main'));
    await project.dispose();
    expect(() => fishbanks().svg('no such model')).toThrow(/no such model/);
  });

  describe('a press reaches the engine whole:', () => {
    it('where it is, and what it is on', () => {
      const document = fishbanks();
      const stock = named(document, 'fish_stock');
      const { x, y } = at(stock);
      expect(document.hitTest('main', x, y, 0)).toEqual({ uid: stock.uid, part: 'body' });
      const { x: labelX, y: labelY } = stock.label!.lines[0];
      expect(document.hitTest('main', labelX, labelY - 3, 0)).toEqual({ uid: stock.uid, part: 'label' });
      expect(document.hitTest('main', -5000, -5000, 4)).toBeUndefined();
      // The part decides what a drag from it is.
      expect(drag(document, pressOn(document, stock)).frame(x + 30, y).kind).toBe('moveSelection');
      const onLabel = press({ x: labelX, y: labelY - 3, hit: { uid: stock.uid, part: 'label' } });
      expect(drag(document, onLabel).frame(x + 60, y).kind).toBe('label');
      const flow = named(document, 'harvest_rate');
      for (const part of ['source', 'arrowhead'] as const) {
        const from = press({ ...at(flow), hit: { uid: flow.uid, part }, selection: [flow.uid] });
        expect(drag(document, from).frame(x, y + 200).kind, part).toBe('flowEndpoint');
      }
    });

    it('the tool in hand', () => {
      const document = fishbanks();
      for (const [tool, name] of [
        ['stock', 'New Stock'],
        ['aux', 'New Variable'],
        ['module', 'New Module'],
      ] as const) {
        const outcome = document.tap('main', press({ x: 900, y: 900, tool }));
        expect(outcome.commit).toBe('edit');
        document.apply(outcome.patch!);
        const made = document.scene('main').elements.find((el) => el.uid === outcome.handoff)!;
        expect([made.kind, made.label!.lines[0].text]).toEqual([tool, name]);
        expect(Math.hypot(at(made).x - 900, at(made).y - 900)).toBeLessThan(1);
      }
      const stock = named(document, 'fish_stock');
      expect(drag(document, pressOn(document, stock, { tool: 'flow' })).frame(900, 100).kind).toBe('createFlow');
      const aux = document.scene('main').elements.find((el) => el.kind === 'aux')!;
      expect(drag(document, pressOn(document, aux, { tool: 'link' })).frame(900, 100).kind).toBe('createLink');
    });

    it('the selection, and whether to add to it', () => {
      const document = fishbanks();
      const [a, b, c] = document.scene('main').elements.filter((el) => el.kind === 'aux');
      const selection = [a.uid, b.uid];
      expect(document.tap('main', pressOn(document, c, { selection })).selection).toEqual([c.uid]);
      const added = document.tap('main', pressOn(document, c, { selection, toggle: true })).selection;
      expect([...added].sort()).toEqual([a.uid, b.uid, c.uid].sort());
      const p = at(a);
      const moved = drag(document, pressOn(document, a, { selection })).frame(p.x + 40, p.y);
      expect(moved.elements.map((el) => el.uid)).toEqual(expect.arrayContaining(selection));
    });

    it('the pointer: a finger on nothing leaves the drag to the host', () => {
      const document = fishbanks();
      const nowhere = { x: -5000, y: -5000 };
      expect(document.drag('main', press({ ...nowhere, pointer: 'touch' }))).toBeUndefined();
      for (const pointer of ['mouse', 'pencil'] as const) {
        expect(drag(document, press({ ...nowhere, pointer })).frame(0, 0).kind).toBe('rubberBand');
      }
    });

    it('how near counts as on a drop target', () => {
      const document = fishbanks();
      const flow = named(document, 'harvest_rate');
      const stock = named(document, 'ships_in_harbor');
      const from = press({ ...at(flow), hit: { uid: flow.uid, part: 'arrowhead' }, selection: [flow.uid] });
      // A stock is 45 wide.
      const beside = { x: at(stock).x - 22.5 - 10, y: at(stock).y };
      expect(drag(document, from).frame(beside.x, beside.y).target).toBeNull();
      expect(drag(document, { ...from, targetSlop: 12 }).frame(beside.x, beside.y).target?.uid).toBe(stock.uid);
    });
  });

  it('what a drag shows is what letting go lands', () => {
    const document = fishbanks();
    const stock = named(document, 'fish_stock');
    const { x, y } = at(stock);
    const moving = drag(document, pressOn(document, stock));
    moving.frame(x + 10, y - 200);
    const shown = moving.frame(x + 60, y - 70);
    expect(shown.hidden.length).toBeGreaterThan(1);
    const { commit, patch } = moving.release(x + 60, y - 70);
    expect(commit).toBe('edit');
    document.apply(patch!);
    const drawn = new Map(document.scene('main').elements.map((el) => [el.uid, el]));
    for (const element of shown.elements) {
      expect(drawn.get(element.uid)).toEqual(element);
    }
    // Back where it was: nothing to land.
    const again = pressOn(document, named(document, 'fish_stock'));
    expect(drag(document, again).release(again.x, again.y)).toMatchObject({ commit: 'none', patch: null });
  });

  it('renames and deletes, and refuses a name that is taken without changing anything', async () => {
    const document = fishbanks();
    document.apply(document.planRename('main', 'fish_stock', 'Fish'));
    expect(named(document, 'fish').label!.lines[0].text).toBe('Fish');
    const before = document.serialize();
    expect(() => document.apply(document.planRename('main', 'fish', 'Harvest Rate'))).toThrow(/exists/);
    expect(Buffer.compare(document.serialize(), before)).toBe(0);

    document.apply(document.planDelete('main', [named(document, 'fish').uid]));
    expect(named(document, 'fish')).toBeUndefined();
    // The variable went with its element.
    const project = await Project.openProtobuf(document.serialize());
    const json = JSON.parse(await project.serializeJson()) as JsonProject;
    expect(json.models[0].stocks.map((s) => s.name)).not.toContain('Fish');
    await project.dispose();
  });

  it('a copy stands apart from what it was copied from, and can be put back in its place', () => {
    const document = fishbanks();
    const before = document.copy();
    open.push(before);
    document.apply(document.tap('main', press({ x: 900, y: 900, tool: 'aux' })).patch!);
    expect(Buffer.compare(before.serialize(), stored)).toBe(0);
    document.replace(before);
    expect(Buffer.compare(document.serialize(), stored)).toBe(0);
  });

  it('shows a library model that the project uses, which is not stored with it', async () => {
    const project = await Project.openJson(
      JSON.stringify({
        name: 'delay',
        simSpecs: { startTime: 0, endTime: 1 },
        models: [
          {
            name: 'main',
            auxiliaries: [{ name: 'a', equation: '1' }],
            modules: [{ name: 'delayed', modelName: 'stdlib\u205asmth1' }],
            views: [{ elements: [{ type: 'aux', uid: 1, name: 'a', x: 50, y: 50 }] }],
          },
        ],
      }),
    );
    const document = DiagramDocument.open(await project.serializeProtobuf());
    open.push(document);
    await project.dispose();
    const before = document.serialize();
    const look = (): void => {
      const { elements } = document.scene('stdlib\u205asmth1');
      const stock = elements.find((el) => el.kind === 'stock')!;
      const { x, y } = at(stock);
      const hit = document.hitTest('stdlib\u205asmth1', x, y, 0);
      expect(hit).toEqual({ uid: stock.uid, part: 'body' });
      expect(document.tap('stdlib\u205asmth1', press({ x, y, hit })).selection).toEqual([stock.uid]);
    };
    look();
    expect(() => document.scene('stdlib\u205adelay3')).toThrow(/delay3/);
    // Looking changed nothing, and an edit of the project's own leaves it to be seen.
    expect(Buffer.compare(document.serialize(), before)).toBe(0);
    document.apply(document.planRename('main', 'a', 'b'));
    look();
    expect(document.scene('main').elements[0].ident).toBe('b');
  });

  it('keeps nothing: memory stays level over many documents, drags and edits', () => {
    const session = (): void => {
      for (let i = 0; i < 50; i++) {
        const document = DiagramDocument.open(stored);
        const stock = named(document, 'fish_stock');
        const { x, y } = at(stock);
        const moving = document.drag('main', pressOn(document, stock))!;
        for (let step = 1; step < 10; step++) {
          moving.frame(x + step * 5, y);
        }
        document.apply(moving.release(x + 45, y).patch!);
        moving.dispose();
        if (i % 10 === 0) {
          expect(() => document.scene('no such model')).toThrow();
        }
        document.dispose();
      }
    };
    session();
    const before = getMemory().buffer.byteLength;
    for (let i = 0; i < 10; i++) {
      session();
    }
    expect(getMemory().buffer.byteLength).toBe(before);
  });
});
