// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What a person can do on a diagram, on both canvases: the Editor, a real
 * engine, and hands (`support/person.tsx`). Each test is named by its entry in
 * `docs/design-plans/2026-12-18-diagram-canvas-behaviours.md`, and asks only
 * what is drawn, what is told to the host, and what the engine ends up with.
 *
 * What it does not establish: that a browser finds under a pointer what jsdom
 * is told is there (the SVG canvas), or how anything looks. The app's browser
 * journeys do.
 */

import { describe, it, expect, afterAll, beforeAll, afterEach } from '@rstest/core';

import { act } from '@testing-library/react';

import { DiagramDocument } from '@simlin/engine/diagram-document';

import { loadEngine } from './support/engine';
import {
  A,
  ALIAS,
  B,
  by,
  C,
  CLOUD,
  F_END,
  LINK,
  M,
  NOTHING,
  PIPE,
  PROJECT,
  VALVE,
  X,
  Y,
} from './support/behaviour-project';
import { named, Person, type CanvasKind, type Place, type Spot } from './support/person';

for (const canvas of ['svg', 'scene'] as readonly CanvasKind[]) {
  describe(`the diagram on the ${canvas} canvas`, () => {
    beforeAll(async () => {
      await loadEngine();
    });
    afterEach(() => {
      checks += person?.checks ?? 0;
      Person.leave();
    });
    afterAll(() => {
      // So the driver's check was made.
      expect(checks > 0).toBe(canvas === 'scene');
    });

    let checks = 0;
    let person: Person | undefined;
    const open = async (over: Parameters<typeof Person.open>[2] = {}): Promise<Person> => {
      person = await Person.open(canvas, PROJECT, over);
      return person;
    };
    const label = (p: Person, name: string): Spot => {
      const { x, y } = p.names().get(name)!;
      return { on: name, part: 'label', x: x + 2, y: y - 2 };
    };

    it('D3, D4, D6: draws the names, and a dot on what has an error', async () => {
      const p = await open();
      expect([...p.names().keys()].sort()).toEqual(['A', 'B', 'C', 'f', 'h', 'm', 'x', 'y', 'z']);
      expect(p.warnings()).toBe(1);
    });

    it('D6: a dot goes when what was wrong is put right, and an alias has none', async () => {
      const text = JSON.stringify(PROJECT).replace('"equation":"2"', '"equation":"not there"');
      const p = await Person.open(canvas, JSON.parse(text) as typeof PROJECT);
      // y and z are wrong. y has an alias.
      expect(p.warnings()).toBe(2);
      for (const [ident, left] of [
        ['z', 1],
        ['y', 0],
      ] as const) {
        const ops = [{ type: 'setEquation' as const, payload: { ident, equation: '3' } }];
        await p.controller.enqueueModelEdit({
          label: 'equation',
          buildPatch: () => ({ models: [{ name: 'main', ops }] }),
        });
        await p.settled();
        expect(p.warnings()).toBe(left);
      }
    });

    it('D5: draws the results of a run in what has them, and none where nothing runs', async () => {
      const p = await open();
      expect(p.results()).toBe(0);
      Person.leave();
      const text = JSON.stringify(PROJECT).replace('no such thing', '3');
      const runs = await Person.open(canvas, JSON.parse(text) as typeof PROJECT);
      // Three stocks, two flows, three variables, and an alias of one of them.
      expect(runs.results()).toBe(9);
      expect(runs.warnings()).toBe(0);
    });

    it('V1, V2: keeps the page from zooming, at the end of the wheel`s zoom and with Safari`s own pinch', async () => {
      const p = await open();
      const surface = p.surface()!;
      const taken = (event: Event): boolean => {
        act(() => void surface.dispatchEvent(event));
        return event.defaultPrevented;
      };
      for (let i = 0; i < 2; i++) {
        expect(taken(new WheelEvent('wheel', { deltaY: -1000, ctrlKey: true, bubbles: true, cancelable: true }))).toBe(
          true,
        );
      }
      for (const name of ['gesturestart', 'gesturechange', 'gestureend']) {
        expect(taken(new Event(name, { bubbles: true, cancelable: true })), name).toBe(true);
      }
    });

    it('P1, P3: a drag on nothing selects what its box holds, and shows it on the way', async () => {
      const p = await open();
      p.press({ x: 420, y: 170 });
      p.move({ x: 480, y: 320 });
      expect(p.selectionBox()).toBe(true);
      expect(p.selectedNames().sort()).toEqual(['y', 'z']);
      expect(p.selections).toEqual([]);
      p.release({ x: 480, y: 320 });
      expect(p.selections).toEqual([['y', 'z']]);
      expect(p.selectionBox()).toBe(false);
      expect(p.selectedNames().sort()).toEqual(['y', 'z']);
    });

    it('P2, P4, P6: a click selects and opens the details, also when the hand wobbles; one on nothing closes them', async () => {
      const p = await open();
      p.press(Y);
      p.move(by(Y, 3, 2));
      p.release(by(Y, 3, 2));
      expect(p.selections).toEqual([['y']]);
      expect(p.selectedNames()).toEqual(expect.arrayContaining(['y']));
      expect(p.details()).toContain('Equation');
      p.click(NOTHING);
      expect(p.selections).toEqual([['y'], []]);
      expect(p.details()).toBeUndefined();
      await p.settled();
      expect(p.patches).toEqual([]);
    });

    it('P4: a click on what is selected already opens its details, as after a drag', async () => {
      const p = await open();
      p.drag(Y, by(Y, 30, 40));
      expect(p.selectedNames()).toContain('y');
      expect(p.details()).toBeUndefined();
      p.click({ ...Y, ...by(Y, 30, 40) });
      expect(p.details()).toContain('Equation');
      expect(p.selections).toEqual([['y']]);
    });

    it('P2: a click on nothing closes the errors, with nothing selected', async () => {
      const p = await open();
      p.clickOn(p.root.querySelector('[class*="status"]')!);
      expect(p.details()).toContain('error');
      p.click(NOTHING);
      expect(p.details()).toBeUndefined();
    });

    it('G9: a drag that comes to nothing leaves what is open as it is', async () => {
      const p = await open();
      p.clickOn(p.root.querySelector('[class*="status"]')!);
      p.tool('Link');
      p.drag(X, NOTHING);
      expect(p.details()).toContain('error');
      expect(p.selections).toEqual([]);
      expect(p.patches).toEqual([]);
    });

    it('P11: a click, a drag and a finished name leave the keyboard with the canvas', async () => {
      const p = await open();
      const field = document.body.appendChild(document.createElement('input'));
      const own = p.root.querySelector('.simlin-canvas');
      p.doubleClick(label(p, 'x'));
      expect(own!.contains(document.activeElement)).toBe(true);
      await p.name('w');
      expect(document.activeElement).toBe(own);
      for (const act of [
        () => p.click(Y),
        () => p.click(NOTHING),
        () => p.drag(Y, by(Y, 10, 10)),
        () => p.drag(NOTHING, by(NOTHING, 10, 10), { shift: true }),
      ]) {
        field.focus();
        act();
        expect(document.activeElement).toBe(own);
      }
      field.remove();
    });

    it('P5: a click with Shift or Command adds to the selection, and takes out of it', async () => {
      const p = await open();
      p.click(X);
      p.click(Y, { shift: true });
      expect(p.selections[1].sort()).toEqual(['x', 'y']);
      p.click(X, { command: true });
      expect(p.selections[2]).toEqual(['y']);
    });

    it('P4: a click on one of several selects it alone', async () => {
      const p = await open();
      p.click(X);
      p.click(Y, { shift: true });
      p.click(X);
      expect(p.selections[2]).toEqual(['x']);
    });

    it('G1: what is selected moves together, and a flow follows its stock', async () => {
      const p = await open();
      p.click(A);
      p.click(X, { shift: true });
      p.drag(A, by(A, -20, 60));
      expect(await p.element('A')).toMatchObject({ x: 80, y: 160 });
      expect(await p.element('x')).toMatchObject({ x: 180, y: 260 });
      expect(await p.element('B')).toMatchObject({ x: 300, y: 100 });
      const flow = (await p.element('f')) as unknown as { points: Place[] };
      expect(flow.points[flow.points.length - 1]).toMatchObject({ x: 277.5, y: 100 });
      expect(p.selections[p.selections.length - 1].sort()).toEqual(['a', 'x']);
    });

    it('G1, G12: a drag shows on the way, stays while the engine is busy, and is one edit', async () => {
      const p = await open();
      const at = p.names().get('y')!;
      const go = p.holdEngine();
      p.press(Y);
      p.move(by(Y, 30, 40));
      expect(p.names().get('y')).toMatchObject(by(at, 30, 40));
      p.release(by(Y, 30, 40));
      expect(p.names().get('y')).toMatchObject(by(at, 30, 40));
      go();
      expect(await p.element('y')).toMatchObject(by(Y, 30, 40));
      expect(p.names().get('y')).toMatchObject(by(at, 30, 40));
      expect(p.patches).toHaveLength(1);
      expect(p.saves).toHaveLength(1);
    });

    it('G12: a refused edit goes back, and so do those made after it', async () => {
      const p = await open();
      const at = p.names().get('y')!;
      const go = p.holdEngine();
      p.refuseNext();
      p.drag(Y, by(Y, 30, 40));
      p.drag(X, by(X, 0, 60));
      go();
      await p.settled();
      expect(p.names().get('y')).toMatchObject({ x: at.x, y: at.y });
      expect(await p.element('x')).toMatchObject({ x: 200, y: 200 });
      expect(document.body.textContent).toContain('1 later edit discarded');
    });

    it('G2: a selected flow`s valve slides along its pipe', async () => {
      const p = await open();
      p.click(VALVE);
      p.drag(VALVE, by(VALVE, 30, 4));
      expect(await p.element('f')).toMatchObject({ x: 230, y: 100 });
    });

    it('G3: a selected flow`s pipe pushed across itself bends', async () => {
      const p = await open();
      p.click(PIPE);
      p.drag(PIPE, by(PIPE, 2, 60));
      const { points } = (await p.element('f')) as unknown as { points: Place[] };
      expect(points.length).toBeGreaterThan(2);
      expect(points.some(({ y }) => y === 160)).toBe(true);
    });

    it('G4, D8: an end let go on a stock joins it, and is shown to be allowed', async () => {
      const p = await open();
      p.press(F_END);
      p.move({ x: 290, y: 200 });
      expect(p.offered()).toBeUndefined();
      p.move({ x: 300, y: 300 });
      expect(p.offered()).toBe('allowed');
      p.release({ x: 300, y: 300 });
      const { points } = (await p.element('f')) as unknown as { points: Array<{ attachedToUid: number }> };
      expect(points[points.length - 1].attachedToUid).toBe(3);
      const { stocks } = (await p.project()).models[0];
      expect(stocks.find(({ name }) => name === 'C')!.inflows!.sort()).toEqual(['f', 'h']);
      expect(stocks.find(({ name }) => name === 'B')!.inflows ?? []).toEqual([]);
    });

    it('G4: an end let go on nothing makes a cloud', async () => {
      const p = await open();
      p.drag(F_END, { x: 240, y: 100 });
      const elements = await p.elements();
      expect(elements.filter(({ type }) => type === 'cloud')).toHaveLength(2);
      expect((await p.project()).models[0].stocks.find(({ name }) => name === 'B')!.inflows ?? []).toEqual([]);
    });

    it('G4: a flow`s cloud let go on a stock joins it, and the cloud is gone', async () => {
      const p = await open();
      p.drag(CLOUD, { x: 100, y: 100 });
      expect((await p.elements()).some(({ type }) => type === 'cloud')).toBe(false);
      expect((await p.project()).models[0].stocks.find(({ name }) => name === 'A')!.outflows!.sort()).toEqual([
        'f',
        'h',
      ]);
    });

    it('G4: a flow`s source end is let go on another stock, or on nothing', async () => {
      const p = await open();
      const source: Spot = { on: 'f', part: 'source', x: 124, y: 100 };
      p.drag(source, { x: 300, y: 300 });
      const flow = (await p.element('f')) as unknown as { points: Array<{ attachedToUid: number }> };
      expect(flow.points[0].attachedToUid).toBe(3);
      p.button('Undo');
      await p.settled();
      p.drag(source, { x: 160, y: 100 });
      expect((await p.elements()).filter(({ type }) => type === 'cloud')).toHaveLength(2);
    });

    it('G5: a cloud in a larger selection moves with it', async () => {
      const p = await open();
      p.click(C);
      // A click on a cloud selects its flow; the box takes the cloud itself.
      p.drag({ x: 100, y: 260 }, { x: 340, y: 340 });
      p.drag(C, by(C, 40, 50));
      expect(await p.element('C')).toMatchObject(by(C, 40, 50));
      expect(await p.element(21)).toMatchObject(by(CLOUD, 40, 50));
      expect(await p.element('h')).toMatchObject({ x: 250, y: 350 });
    });

    it('G6: a link`s arrowhead is let go on another variable, and goes back from nothing', async () => {
      const p = await open();
      const end: Spot = { on: 8, part: 'arrowhead', x: 200, y: 109 };
      p.drag(end, { x: 350, y: 400 });
      await p.settled();
      expect(p.patches).toEqual([]);
      p.drag(end, { x: 450, y: 200 });
      expect(await p.element(8)).toMatchObject({ fromUid: 7, toUid: 9 });
    });

    it('G9, D8: a flow let go on its own source is refused, and nothing changes', async () => {
      const p = await open();
      p.press(F_END);
      p.move({ x: 180, y: 100 });
      p.move({ x: 100, y: 100 });
      expect(p.offered()).toBe('refused');
      p.release({ x: 100, y: 100 });
      await p.settled();
      expect(p.patches).toEqual([]);
      expect(p.offered()).toBeUndefined();
    });

    it('G7: a selected link bends by its line', async () => {
      const p = await open();
      p.click(LINK);
      p.drag(LINK, by(LINK, 40, 0));
      expect(((await p.element(8)) as unknown as { arc?: number }).arc).toBeDefined();
    });

    it('G8: a label goes to the side the pointer is on', async () => {
      const p = await open();
      p.drag(label(p, 'y'), { x: 450, y: 250 });
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200, labelSide: 'bottom' });
    });

    it('G10: Escape gives a drag up, and so does a cancelled pointer', async () => {
      const p = await open();
      const at = p.names().get('y')!;
      const end = by(Y, 40, 40);
      for (const giveUp of [() => p.key('Escape'), () => p.cancel(end)]) {
        p.press(Y);
        p.move(end);
        expect(p.names().get('y')).toMatchObject(end.x === 0 ? at : by(at, 40, 40));
        giveUp();
        expect(p.names().get('y')).toMatchObject({ x: at.x, y: at.y });
        p.release(end);
      }
      await p.settled();
      expect(p.patches).toEqual([]);
    });

    it('G10: a release that the page did not see gives the drag up', async () => {
      const p = await open();
      p.press(Y);
      p.move(by(Y, 40, 40));
      p.hover(by(Y, 60, 60));
      p.release(by(Y, 60, 60));
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
      p.drag(Y, by(Y, 10, 10));
      expect(await p.element('y')).toMatchObject(by(Y, 10, 10));
    });

    it('N10: a name whose element went with a refused edit closes quietly', async () => {
      const p = await open();
      const go = p.holdEngine();
      p.refuseNext();
      p.drag(Y, by(Y, 30, 40));
      p.tool('Flow');
      p.drag(B, { x: 420, y: 60 });
      expect(p.naming()).toBe('New Flow');
      go();
      await p.settled();
      expect(p.naming()).toBeUndefined();
      expect(await p.elements()).toHaveLength(12);
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });

    it('G11: scrolling during a drag keeps what is dragged under the pointer', async () => {
      const p = await open();
      p.press(Y);
      p.move(by(Y, 20, 20));
      p.wheel(Y, { y: 50 });
      p.release(by(Y, 20, 20));
      expect(await p.element('y')).toMatchObject(by(Y, 20, 70));
    });

    for (const [tool, type, given] of [
      ['Stock', 'stock', 'New Stock'],
      ['Variable', 'aux', 'New Variable'],
      ['Module', 'module', 'New Module'],
    ] as const) {
      it(`N1, N5, N6: the ${tool.toLowerCase()} tool makes one where it is pressed, and asks for its name`, async () => {
        const p = await open();
        p.click(X);
        expect(p.details()).toBeDefined();
        p.tool(tool);
        p.click(NOTHING);
        expect(p.naming()).toBe(given);
        expect(p.details()).toBeUndefined();
        expect(p.names().has(given)).toBe(false);
        expect(p.hasTool(tool)).toBe(true);
        await p.name('Fresh one');
        expect(p.naming()).toBeUndefined();
        expect(p.names().has('Fresh one')).toBe(true);
        expect(await p.element('Fresh one')).toMatchObject({ type, ...{ x: 800, y: 700 } });
        // One step of undo takes it away whole.
        p.button('Undo');
        await p.settled();
        expect(p.names().has('Fresh one')).toBe(false);
        expect((await p.elements()).some((el) => named(el) === given)).toBe(false);
      });
    }

    it('N1: a tool`s press can be dragged to where the element goes', async () => {
      const p = await open();
      p.tool('Variable');
      p.drag(NOTHING, by(NOTHING, 60, -50));
      await p.name('Placed');
      expect(await p.element('Placed')).toMatchObject(by(NOTHING, 60, -50));
    });

    it('N2: the flow tool draws from a stock to a stock, and asks for a name', async () => {
      const p = await open();
      p.tool('Flow');
      p.drag(B, { x: 300, y: 300 });
      expect(p.naming()).toBe('New Flow');
      await p.name('down');
      expect(await p.element('down')).toMatchObject({ type: 'flow' });
      const { stocks } = (await p.project()).models[0];
      expect(stocks.find(({ name }) => name === 'B')!.outflows).toEqual(['down']);
      expect(stocks.find(({ name }) => name === 'C')!.inflows!.sort()).toEqual(['down', 'h']);
    });

    it('N3: the link tool draws from a variable to a variable, and stays in hand after a press on nothing', async () => {
      const p = await open();
      p.tool('Link');
      p.click(NOTHING);
      expect(p.hasTool('Link')).toBe(true);
      p.drag(Y, { x: 450, y: 300 });
      expect(p.hasTool('Link')).toBe(true);
      const links = (await p.elements()).filter(({ type }) => type === 'link');
      expect(links).toHaveLength(2);
      expect(links[1]).toMatchObject({ fromUid: 9, toUid: 10 });
    });

    it('N3: the link tool dragged by a mouse from nothing draws a selection box', async () => {
      const p = await open();
      p.tool('Link');
      p.press({ x: 420, y: 170 });
      p.move({ x: 480, y: 320 });
      expect(p.selectionBox()).toBe(true);
      p.release({ x: 480, y: 320 });
      expect(p.selections).toEqual([['y', 'z']]);
      expect(p.windows).toEqual([]);
      expect(p.hasTool('Link')).toBe(true);
      // A finger pans, as it does with no tool.
      p.drag(NOTHING, by(NOTHING, 50, 20), { touch: true });
      expect(p.windows).toEqual([{ x: 50, y: 20, zoom: 1 }]);
      expect(p.hasTool('Link')).toBe(true);
    });

    it('P12: a group`s outline is drawn, and is nothing to a press', async () => {
      const [main, child] = PROJECT.models;
      const [view] = main.views!;
      const group = { type: 'group', uid: 40, name: 'sector', x: 700, y: 400, width: 200, height: 160 };
      const p = await Person.open(canvas, {
        ...PROJECT,
        models: [{ ...main, views: [{ ...view, elements: [...view.elements, group as never] }] }, child],
      });
      const document = DiagramDocument.open(p.controller.getSnapshot().committed as Uint8Array);
      const drawnAs = document.scene('main').elements.find(({ kind }) => kind === 'group')!.shapes[0];
      document.dispose();
      const { x, y, width } = drawnAs as unknown as { x: number; y: number; width: number };
      const outline = { x: x + width / 2, y };
      p.click(X);
      p.click(outline);
      expect(p.selections).toEqual([['x'], []]);
      p.key('Delete');
      p.press(outline);
      p.move(by(outline, 40, 40));
      expect(p.selectionBox()).toBe(true);
      p.release(by(outline, 40, 40));
      p.tool('Variable');
      p.click(outline);
      expect(p.naming()).toBe('New Variable');
      expect(p.hasTool('Variable')).toBe(true);
      p.escape();
      expect(await p.element(40)).toMatchObject(group);
      expect(await p.elements()).toHaveLength(13);
    });

    it('P13: a right click selects, and drags nothing', async () => {
      const p = await open();
      p.press(Y, { button: 2 });
      // The browser's own menu takes the release, and this is the next the page hears.
      p.hover(by(Y, 60, 60));
      expect(p.selections).toEqual([['y']]);
      p.click(NOTHING, { button: 2 });
      expect(p.selections).toEqual([['y'], []]);
      p.tool('Variable');
      p.press(X, { button: 2 });
      p.hover(by(X, 60, 60));
      expect(p.selections[2]).toEqual(['x']);
      expect(await p.element('x')).toMatchObject({ x: 200, y: 200 });
      expect(p.patches).toEqual([]);
    });

    it('N4: a tool pressed where it means nothing is put down, and the press is an ordinary one', async () => {
      const p = await open();
      p.tool('Variable');
      p.click(A);
      expect(p.hasTool('Variable')).toBe(false);
      expect(p.selections).toEqual([['a']]);
      expect(p.naming()).toBeUndefined();
    });

    it('N7: Escape on the first name leaves no element, and nothing to undo', async () => {
      const p = await open();
      for (const make of [
        () => (p.tool('Variable'), p.click(NOTHING)),
        () => (p.tool('Flow'), p.drag(B, { x: 420, y: 60 })),
      ]) {
        make();
        expect(p.naming()).toBeDefined();
        p.escape();
        expect(p.naming()).toBeUndefined();
        await p.settled();
        expect([...p.names().keys()].some((name) => name.startsWith('New'))).toBe(false);
        expect(await p.elements()).toHaveLength(12);
      }
    });

    it('N5: a default name counts names of edits still on their way', async () => {
      const p = await open();
      const go = p.holdEngine();
      p.tool('Variable');
      for (const x of [800, 900]) {
        p.click({ x, y: 700 });
        p.enter();
      }
      expect([...p.names().keys()]).toEqual(expect.arrayContaining(['New Variable', 'New Variable 1']));
      go();
      await p.settled();
      expect((await p.project()).models[0].auxiliaries.map(({ name }) => name)).toEqual(
        expect.arrayContaining(['New Variable', 'New Variable 1']),
      );
    });

    it('P7, N6, N9: a double click on a name opens it; Enter keeps what was typed', async () => {
      const p = await open();
      p.doubleClick(label(p, 'y'));
      expect(p.naming()).toBe('y');
      await p.name(' Goal 1.5 ');
      expect(p.names().has('Goal 1.5')).toBe(true);
      expect(await p.element(9)).toMatchObject({ name: '"Goal 1.5"' });
      expect(await p.element(12)).toMatchObject({ type: 'alias', aliasOfUid: 9 });
      expect(p.selections[p.selections.length - 1]).toEqual([]);
    });

    it('N6, N9: a name is given up by Escape, and one closed as it was changes nothing', async () => {
      const p = await open();
      for (const [text, close] of [
        ['other', () => p.escape()],
        ['y', () => p.enter()],
        ['  ', () => p.enter()],
      ] as const) {
        p.doubleClick(label(p, 'y'));
        await p.type(text);
        close();
        expect(p.naming()).toBeUndefined();
      }
      await p.settled();
      expect(p.patches).toEqual([]);
      expect(p.names().has('y')).toBe(true);
    });

    it('N6: Shift and Enter breaks the line and does not close; another tool closes', async () => {
      const p = await open();
      p.doubleClick(label(p, 'y'));
      await p.type('two\nlines');
      p.key('Enter', { shift: true }, p.root.querySelector('[contenteditable="true"], textarea')!);
      expect(p.naming()).toBeDefined();
      p.tool('Stock');
      await p.settled();
      await new Promise((resolve) => setTimeout(resolve, 0));
      await p.settled();
      expect(p.naming()).toBeUndefined();
      expect(await p.element(9)).toMatchObject({ name: 'two\\nlines' });
    });

    it('N8: a name that is taken is refused, and the editor stays open for another', async () => {
      const p = await open();
      p.doubleClick(label(p, 'y'));
      await p.name('X');
      expect(p.naming()).toBe('X');
      expect(p.root.querySelector('[role="alert"]')!.textContent).toBe("A variable named 'X' already exists");
      await p.settled();
      expect(p.patches).toEqual([]);
      p.escape();
      expect(p.names().has('y')).toBe(true);
    });

    it('K1: Delete takes what is selected, with its links and aliases', async () => {
      const p = await open();
      p.click(X);
      p.key('Delete');
      expect(p.names().has('x')).toBe(false);
      p.click(Y);
      p.key('Backspace');
      const uids = (await p.elements()).map(({ uid }) => uid);
      expect(uids).toEqual([1, 2, 3, 4, 5, 21, 10, 11]);
      expect((await p.project()).models[0].auxiliaries.map(({ name }) => name)).toEqual(['z']);
      expect(p.selections[p.selections.length - 1]).toEqual([]);
    });

    it('K1: Delete in the middle of a drag gives the drag up', async () => {
      const p = await open();
      p.click(Y);
      p.press(Y);
      p.move(by(Y, 40, 40));
      p.key('Delete');
      expect(p.names().get('y')).toBeUndefined();
      p.move(by(Y, 60, 60));
      expect(p.names().get('y')).toBeUndefined();
      p.release(by(Y, 60, 60));
      expect((await p.elements()).map(({ uid }) => uid)).toEqual([1, 2, 3, 4, 5, 21, 7, 8, 10, 11]);
    });

    it('K1: a flow that lost its stock gets a cloud', async () => {
      const p = await open();
      p.click(A);
      p.key('Delete');
      expect((await p.elements()).filter(({ type }) => type === 'cloud')).toHaveLength(2);
    });

    it('K2: Escape puts the tool down, and then clears the selection', async () => {
      const p = await open();
      p.click(X);
      p.tool('Stock');
      p.key('Escape');
      expect(p.hasTool('Stock')).toBe(false);
      expect(p.selections).toEqual([['x']]);
      p.key('Escape');
      expect(p.selections).toEqual([['x'], []]);
    });

    it('K3, V11: undo and redo take an edit back and forth, and leave the window alone', async () => {
      const p = await open();
      const at = p.names().get('y')!;
      p.drag(Y, by(Y, 30, 40));
      await p.settled();
      p.wheel(NOTHING, { x: 25, y: 10 });
      await new Promise((resolve) => setTimeout(resolve, 250));
      await p.settled();
      const window = p.windows[p.windows.length - 1];
      expect(window).toMatchObject({ x: -25, y: -10 });
      p.key('z', { command: true });
      await p.settled();
      expect(p.names().get('y')).toMatchObject({ x: at.x, y: at.y });
      expect(p.windows[p.windows.length - 1]).toEqual(window);
      p.button('Redo');
      await p.settled();
      expect(p.names().get('y')).toMatchObject(by(at, 30, 40));
      expect(p.windows[p.windows.length - 1]).toEqual(window);
    });

    it('P10: presses do nothing while an undo is under way', async () => {
      const p = await open();
      p.drag(Y, by(Y, 30, 40));
      await p.settled();
      p.button('Undo');
      p.drag(X, by(X, 0, 60));
      p.click(A);
      await p.settled();
      expect(p.selections).toEqual([['y']]);
      expect(await p.element('x')).toMatchObject({ x: 200, y: 200 });
    });

    it('P8: a double click on a module opens its model, and back shows the first again', async () => {
      const p = await open();
      p.doubleClick(M);
      await p.settled();
      expect([...p.names().keys()]).toEqual(['inner']);
      p.drag({ on: 'inner', x: 100, y: 100 }, { x: 160, y: 130 });
      const project = await p.project();
      expect(project.models.find(({ name }) => name === 'child')!.views![0].elements[0]).toMatchObject({
        x: 160,
        y: 130,
      });
      p.button('Back');
      await p.settled();
      expect(p.names().has('A')).toBe(true);
    });

    it('P1, V6: a drag with Shift pans, tells the host once, and is no edit', async () => {
      const p = await open();
      p.click(X);
      p.drag(NOTHING, by(NOTHING, 50, 20), { shift: true });
      expect(p.windows).toEqual([{ x: 50, y: 20, zoom: 1 }]);
      expect(p.selections).toEqual([['x']]);
      await p.settled();
      expect(p.saves).toEqual([]);
      expect(p.controller.canUndo()).toBe(false);
    });

    it('P1, P2: one finger pans, and its tap on nothing clears', async () => {
      const p = await open();
      p.click(X);
      p.drag(NOTHING, by(NOTHING, 50, 20), { touch: true });
      expect(p.windows).toEqual([{ x: 50, y: 20, zoom: 1 }]);
      if (canvas === 'scene') {
        // On the SVG canvas a finger's tap on nothing leaves the selection.
        p.click({ x: 850, y: 720 }, { touch: true });
        expect(p.selections).toEqual([['x'], []]);
      }
    });

    it('V3, P9: two fingers zoom and move what is under them, and give up what one was doing', async () => {
      const p = await open();
      p.press(Y, { touch: true });
      p.move(by(Y, 40, 0), { touch: true });
      const { x } = p.names().get('y')!;
      p.press({ x: 610, y: 200 }, { touch: true, finger: 2 });
      expect(p.names().get('y')!.x).toBe(x - 40);
      p.move({ x: 730, y: 200 }, { touch: true, finger: 2 });
      expect(p.names().get('y')!.x).toBe(x - 40);
      // A third finger is nothing.
      p.press({ x: 300, y: 700 }, { touch: true, finger: 3 });
      p.move({ x: 100, y: 400 }, { touch: true, finger: 3 });
      p.release({ x: 730, y: 200 }, { touch: true, finger: 2 });
      p.release(by(Y, 40, 0), { touch: true });
      expect(p.windows).toHaveLength(1);
      // From 120 apart to 240, about the middle: 550 was under it, and 610 is.
      expect(p.windows[0].zoom).toBeCloseTo(2, 6);
      expect((550 + p.windows[0].x) * 2).toBeCloseTo(610, 6);
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });

    it('V4: a pan let go in motion runs on, and is told of once', async () => {
      const p = await open();
      p.press(NOTHING, { shift: true });
      for (let i = 1; i <= 5; i++) {
        p.move(by(NOTHING, 10 * i, 0), { shift: true });
      }
      p.release(by(NOTHING, 50, 0), { shift: true });
      expect(p.windows).toEqual([]);
      p.clock.flush();
      expect(p.windows).toHaveLength(1);
      expect(p.windows[0].x).toBeGreaterThan(80);
    });

    it('V4, V6: a press takes over from a pan that runs on, and a pan from the wheel, and the host is told once', async () => {
      const p = await open();
      const rest = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 250));
      p.press(NOTHING, { shift: true });
      for (let i = 1; i <= 5; i++) {
        p.move(by(NOTHING, 10 * i, 0), { shift: true });
      }
      p.release(by(NOTHING, 50, 0), { shift: true });
      p.frame();
      p.frame();
      p.click(NOTHING, { shift: true });
      p.clock.flush();
      await rest();
      expect(p.windows).toHaveLength(1);
      const { x } = p.windows[0];
      expect(x).toBeGreaterThan(50);
      expect(x).toBeLessThan(120);

      p.wheel(NOTHING, { x: 10, y: 0 });
      p.press(NOTHING, { shift: true });
      p.move(by(NOTHING, 100, 0), { shift: true });
      await rest();
      expect(p.windows).toHaveLength(1);
      p.clock.tick(100);
      p.release(by(NOTHING, 100, 0), { shift: true });
      expect(p.windows).toHaveLength(2);
      expect(p.windows[1].x).toBeCloseTo(x - 10 + 100, 6);
    });

    it('V10: a resize during a pan leaves it alone', async () => {
      const p = await open();
      p.press(NOTHING, { shift: true });
      p.move(by(NOTHING, 50, 20), { shift: true });
      p.resize(1200, 900);
      p.clock.tick(100);
      p.release(by(NOTHING, 50, 20), { shift: true });
      expect(p.windows).toEqual([{ x: 50, y: 20, zoom: 1 }]);
      expect(p.controller.getView()!.viewBox).toMatchObject({ width: 1200, height: 900 });
    });

    it('V1, V6: the wheel pans and zooms about the pointer, and tells the host once it rests', async () => {
      const p = await open();
      p.wheel(NOTHING, { x: 10, y: 20 });
      p.wheel(NOTHING, { x: 10, y: 20 });
      p.wheel({ x: 400, y: 400 }, { y: -100, zoom: true });
      expect(p.windows).toEqual([]);
      await new Promise((resolve) => setTimeout(resolve, 250));
      p.frame();
      expect(p.windows).toHaveLength(1);
      const { x, y, zoom } = p.windows[0];
      expect(zoom).toBeCloseTo(2, 6);
      // 420, 440 of the diagram was under the pointer, and is.
      expect((420 + x) * zoom).toBeCloseTo(400, 6);
      expect((440 + y) * zoom).toBeCloseTo(400, 6);
    });

    it('V6: a window the engine will not keep goes back to the one it has', async () => {
      const p = await open();
      p.refuseNext();
      p.wheel(NOTHING, { x: 25, y: 10 });
      await new Promise((resolve) => setTimeout(resolve, 250));
      await p.settled();
      expect(p.window()).toEqual({ x: 0, y: 0, zoom: 1 });
    });

    it('V6: an edit that lands while the window is being moved does not move it back', async () => {
      const p = await open();
      p.wheel(NOTHING, { x: 25, y: 10 });
      const ops = [{ type: 'setEquation' as const, payload: { ident: 'z', equation: '3' } }];
      await p.controller.enqueueModelEdit({
        label: 'equation',
        buildPatch: () => ({ models: [{ name: 'main', ops }] }),
      });
      await p.settled();
      expect(p.windows).toEqual([]);
      expect(p.window()).toEqual({ x: -25, y: -10, zoom: 1 });
      await new Promise((resolve) => setTimeout(resolve, 250));
      await p.settled();
      expect(p.windows).toEqual([{ x: -25, y: -10, zoom: 1 }]);
      expect(p.window()).toEqual({ x: -25, y: -10, zoom: 1 });
    });

    it('V7: a window the host moves is taken at once, and ends a pan', async () => {
      const p = await open();
      p.press(NOTHING, { shift: true });
      p.move(by(NOTHING, 50, 20), { shift: true });
      p.controller.setViewport('main', { viewBox: { x: 7, y: 8, width: 1000, height: 1000 }, zoom: 1 });
      await p.settled();
      p.move(by(NOTHING, 90, 20), { shift: true });
      p.release(by(NOTHING, 90, 20), { shift: true });
      p.clock.flush();
      expect(p.windows).toEqual([{ x: 7, y: 8, zoom: 1 }]);
    });

    it('V7: what is searched for is selected and brought to the middle of what the panel leaves', async () => {
      const p = await open();
      p.search('y');
      expect(p.selections).toEqual([['y']]);
      expect(p.details()).toBeDefined();
      // The panel is 420 wide in a window of 1024.
      expect(p.windows).toEqual([{ x: (1000 - 420) / 2 - 450, y: 500 - 200, zoom: 1 }]);
      expect(p.names().get('y')!.selected).toBe(true);
    });

    it('V7: the zoom`s buttons zoom, and the window comes back with the model it is of', async () => {
      const p = await open();
      p.wheel(NOTHING, { x: 25, y: 10 });
      await new Promise((resolve) => setTimeout(resolve, 250));
      await p.settled();
      p.button('Zoom In');
      await p.settled();
      const window = p.window();
      expect(window.zoom).toBeGreaterThan(1);
      p.clickOn(p.root.querySelector<HTMLElement>('.simlin-canvas')!);
      const m = { x: (M.x + window.x) * window.zoom, y: (M.y + window.y) * window.zoom };
      p.doubleClick({ ...M, ...m });
      await p.settled();
      expect([...p.names().keys()]).toEqual(['inner']);
      expect(p.window()).toEqual({ x: 0, y: 0, zoom: 1 });
      p.button('Back');
      await p.settled();
      expect(p.window()).toEqual(window);
    });

    it('V10: a canvas that is hidden, or on its way off the page, leaves the window as it is', async () => {
      const p = await open();
      p.wheel(NOTHING, { x: 25, y: 10 });
      await new Promise((resolve) => setTimeout(resolve, 250));
      await p.settled();
      for (const [width, height] of [
        [0, 0],
        [1000, 1000],
        [1000, 0],
        [0, 1000],
        [1000, 1000],
      ]) {
        p.resize(width, height);
        await p.settled();
        expect(p.window()).toEqual({ x: -25, y: -10, zoom: 1 });
        expect(p.controller.getView()!.viewBox).toEqual({ x: -25, y: -10, width: 1000, height: 1000 });
      }
    });

    it('V10: a resize moves the diagram by a quarter of the change', async () => {
      const p = await open();
      p.resize(1200, 900);
      expect(p.windows).toEqual([{ x: 50, y: -25, zoom: 1 }]);
    });

    it('R1: a viewer can select, look around and open modules, and change nothing', async () => {
      const p = await open({ readOnlyMode: true });
      p.click(Y);
      expect(p.selections).toEqual([['y']]);
      const at = p.names().get('y')!;
      p.press(Y);
      p.move(by(Y, 40, 40));
      expect(p.names().get('y')).toMatchObject({ x: at.x, y: at.y });
      p.release(by(Y, 40, 40));
      p.doubleClick(label(p, 'x'));
      expect(p.naming()).toBeUndefined();
      p.key('Delete');
      await p.settled();
      expect(p.patches).toEqual([]);
      p.doubleClick(M);
      await p.settled();
      expect([...p.names().keys()]).toEqual(['inner']);
    });

    it('D9: a label under its editor is not drawn, and the element is selected meanwhile', async () => {
      const p = await open();
      p.doubleClick(label(p, 'z'));
      expect(p.names().has('z')).toBe(false);
    });

    if (canvas === 'scene') {
      // The SVG canvas sets a style on the source end's own node.
      it('D14: the pointer becomes a hand over an end that can be taken hold of', async () => {
        const p = await open();
        const cursors = [{ x: 124, y: 100 }, F_END, { x: 200, y: 110 }, VALVE, NOTHING].map((at) => {
          p.hover(at);
          return (p.surface() as HTMLCanvasElement).style.cursor;
        });
        expect(cursors).toEqual(['grab', 'grab', 'grab', '', '']);
        p.set({ readOnlyMode: true });
        p.hover(F_END);
        expect((p.surface() as HTMLCanvasElement).style.cursor).toBe('');
      });
    }

    it('P4: an alias selects itself, and names what it stands for', async () => {
      const p = await open();
      p.click(ALIAS);
      expect(p.selections).toHaveLength(1);
      p.drag(ALIAS, by(ALIAS, 30, 30));
      expect(await p.element(12)).toMatchObject({ x: 630, y: 330 });
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });
  });
}
