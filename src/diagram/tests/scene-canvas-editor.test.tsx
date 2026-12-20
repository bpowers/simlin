// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * What only the new diagram editor has: turning it on and off, going back to
 * the other when the engine on this thread breaks down, what a screen reader is
 * told, how a stored window opens, and that it leaves nothing behind. What a
 * person can do on it is in diagram-behaviours.test.tsx.
 */

import { describe, it, expect, beforeAll, afterEach, rs } from '@rstest/core';

import { act, fireEvent } from '@testing-library/react';

import type { JsonProject, JsonView } from '@simlin/engine';
import { DiagramDocument } from '@simlin/engine/diagram-document';

import * as newDiagramEditor from '../scene-canvas/open';
import { DiagramSession } from '../scene-canvas/session';
import { A, aux, B, by, M, NOTHING, PROJECT, X, Y } from './support/behaviour-project';
import { loadEngine } from './support/engine';
import { named, Person, type Spot } from './support/person';

describe('the new diagram editor', () => {
  beforeAll(async () => {
    await loadEngine();
  });
  afterEach(() => Person.leave());

  describe('turned on and off', () => {
    it('keeps the project, the selection, the window and an edit on its way', async () => {
      const p = await Person.open('svg', PROJECT);
      const opened = rs.spyOn(p.controller, 'openInitialProject').mockClear();
      p.drag(NOTHING, by(NOTHING, 50, 20), { shift: true });
      const x = { ...X, x: X.x + 50, y: X.y + 20 };
      const go = p.holdEngine();
      p.drag(x, by(x, 25, 60));
      const seen = p.names().get('x')!;
      expect(p.selectedNames()).toEqual(['x']);

      await p.ask();
      expect(p.selectedNames()).toEqual(['x']);
      go();
      await p.turn('scene');
      await p.settled();
      expect(p.selectedNames()).toEqual(['x']);
      // A line of SVG text is placed by its middle, and one painted by its foot.
      expect(p.names().get('x')!.x).toBe(seen.x);
      expect(p.windows[p.windows.length - 1]).toMatchObject({ x: 50, y: 20 });

      const again = p.holdEngine();
      const y = { ...Y, x: Y.x + 50, y: Y.y + 20 };
      p.drag(y, by(y, 30, 0));
      const moved = p.names().get('y')!;
      await p.turn('svg');
      expect(p.names().get('y')!.x).toBe(moved.x);
      expect(p.selectedNames()).toContain('y');
      again();
      expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
      expect(await p.element('x')).toMatchObject({ x: 225, y: 260 });
      expect(p.selections).toEqual([['x'], ['y']]);
      expect(opened).not.toHaveBeenCalled();
      p.button('Undo');
      await p.settled();
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });

    // A copy opened from a project that an edit is still on its way to lacks
    // that edit: what it makes next takes the uid of what the edit made, and a
    // flow it routes goes to where a stock was.
    describe('while an edit is on its way', () => {
      const waits = (p: Person): string | undefined =>
        p.root.querySelector('[role="status"][class*="diagramWaits"]')?.textContent ?? undefined;
      /** Asks for it with the engine held back; the diagram stays, and says why it answers to nothing until the edit is through. */
      async function asked(p: Person, go: () => void): Promise<void> {
        const before = p.names();
        await p.ask();
        expect(p.root.querySelector('.simlin-canvas canvas')).toBeNull();
        expect(p.names()).toEqual(before);
        expect(waits(p)).toMatch(/^The new diagram editor opens when your last change is done\./);
        p.drag(Y, by(Y, 0, 90));
        p.click({ x: 850, y: 600 });
        expect(p.naming()).toBeUndefined();
        expect(p.names()).toEqual(before);
        go();
        await p.turn('scene');
        expect(waits(p)).toBeUndefined();
        await p.settled();
        expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
      }

      it('waits for it, and then has it', async () => {
        const p = await Person.open('svg', PROJECT);
        const go = p.holdEngine();
        p.tool('Variable');
        p.click(NOTHING);
        await p.name('first');
        await asked(p, go);
        expect(p.names().has('first')).toBe(true);
        p.click({ x: 900, y: 500 });
        await p.name('second');
        const elements = await p.elements();
        const uids = ['first', 'second'].map((name) => elements.find((el) => named(el) === name)?.uid);
        expect(uids).toEqual([22, 23]);
      });

      it('can be turned off again when that never ends, and the diagram answers', async () => {
        const p = await Person.open('svg', PROJECT);
        const go = p.holdEngine();
        p.drag(Y, by(Y, 30, 0));
        await p.ask();
        expect(waits(p)).toContain('go back to the old one in the menu');
        await p.turn('svg');
        expect(waits(p)).toBeUndefined();
        p.drag(X, by(X, 0, 40));
        go();
        expect(await p.element('x')).toMatchObject({ x: 200, y: 240 });
        expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
      });

      it('routes from where a stock has gone, not from where it was', async () => {
        const p = await Person.open('svg', PROJECT);
        const go = p.holdEngine();
        p.drag(A, by(A, 0, 120));
        await asked(p, go);
        p.drag(B, by(B, 40, 0));
        const { points } = (await p.element('f')) as unknown as { points: Array<{ x: number; y: number }> };
        expect(points[0].x).toBe(122.5);
        expect(Math.abs(points[0].y - 220)).toBeLessThan(17.5);
      });

      it('is so when it was only turned off and on again', async () => {
        const p = await Person.open('scene', PROJECT);
        const go = p.holdEngine();
        p.tool('Variable');
        p.click(NOTHING);
        await p.name('first');
        await p.turn('svg');
        expect(p.names().has('first')).toBe(true);
        await asked(p, go);
        p.click({ x: 900, y: 500 });
        await p.name('second');
        await p.settled();
        expect([...p.names().keys()]).toEqual(expect.arrayContaining(['first', 'second']));
        expect((await p.elements()).filter((el) => /first|second/.test(named(el) ?? ''))).toHaveLength(2);
      });
    });

    it('is offered in the menu when the host can remember it, and not otherwise', async () => {
      const chosen: boolean[] = [];
      const p = await Person.open('scene', PROJECT, { onOldDiagramEditorChange: (on) => chosen.push(on) });
      const choice = (): HTMLInputElement | null => document.querySelector('input[type="checkbox"]');
      p.root.querySelectorAll('button').forEach((b) => b.getAttribute('aria-label') === 'Menu' && fireEvent.click(b));
      expect(choice()!.closest('label')!.textContent).toBe('Use the old diagram editor');
      expect(choice()!.checked).toBe(false);
      fireEvent.click(choice()!);
      expect(chosen).toEqual([true]);
      p.set({ oldDiagramEditor: true });
      expect(choice()!.checked).toBe(true);
      p.set({ onOldDiagramEditorChange: undefined });
      expect(choice()).toBeNull();
    });

    it('gives back what it held', async () => {
      const p = await Person.open('svg', PROJECT);
      const [opened, closed] = [rs.spyOn(DiagramDocument, 'open'), rs.spyOn(DiagramDocument.prototype, 'dispose')];
      await p.turn('scene');
      await p.turn('svg');
      expect(opened).toHaveBeenCalledTimes(1);
      expect(closed).toHaveBeenCalledTimes(1);
    });

    it('is not mounted for an embed', async () => {
      const p = await Person.open('svg', PROJECT, { embedded: true, oldDiagramEditor: false });
      expect(p.surface()).not.toBeNull();
    });
  });

  describe('when the engine on this thread breaks down', () => {
    it('the old editor is shown, and says so, with nothing lost', async () => {
      rs.spyOn(console, 'error').mockImplementation(() => {});
      const p = await Person.open('scene', PROJECT);
      const go = p.holdEngine();
      p.drag(Y, by(Y, 30, 0));
      p.click(X);
      rs.spyOn(DiagramDocument.prototype, 'scene').mockImplementation(() => {
        throw new WebAssembly.RuntimeError('unreachable');
      });
      p.key('Delete');
      // Whether the project can be opened again shows once the edit is through.
      go();
      p.canvas = 'svg';
      await p.untilDrawn();
      expect(document.body.textContent).toContain('so you have the old one until you reload');
      expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
      p.drag(X, by(X, 0, 60));
      expect(await p.element('x')).toMatchObject({ x: 200, y: 260 });
      // Nothing is asked of the diagram that is gone.
      p.key('Delete');
      expect(await p.element('x')).toBeUndefined();
    });

    it('the project is opened again only once no edit is on its way, and nothing is made meanwhile', async () => {
      rs.spyOn(console, 'error').mockImplementation(() => {});
      const p = await Person.open('scene', PROJECT);
      const go = p.holdEngine();
      p.tool('Variable');
      p.click(NOTHING);
      await p.name('first');
      rs.spyOn(DiagramDocument.prototype, 'hitTest').mockImplementationOnce(() => {
        throw new WebAssembly.RuntimeError('unreachable');
      });
      p.hover({ x: 700, y: 700 });
      expect(document.body.textContent).toContain('Something went wrong in the diagram');
      // Nor when the controller has something else to say meanwhile.
      p.wheel(NOTHING, { x: 1, y: 0 });
      await act(() => new Promise((resolve) => setTimeout(resolve, 250)));
      // It stays as it was seen, and takes nothing that would land beside it.
      expect(p.names().has('first')).toBe(true);
      p.click({ x: 900, y: 500 });
      expect(p.naming()).toBeUndefined();
      p.drag(Y, by(Y, 0, 90));
      expect(p.names().get('y')).toMatchObject({ x: 463, y: 203 });

      go();
      await p.settled();
      expect(p.names().has('first')).toBe(true);
      p.click({ x: 900, y: 500 });
      await p.name('second');
      await p.settled();
      const elements = await p.elements();
      expect(['first', 'second'].map((name) => elements.find((el) => named(el) === name)?.uid)).toEqual([22, 23]);
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });

    it('that is also so when it cannot be loaded', async () => {
      rs.spyOn(console, 'error').mockImplementation(() => {});
      const p = await Person.open('svg', PROJECT);
      rs.spyOn(newDiagramEditor, 'loadEngine').mockRejectedValue(new TypeError('Failed to fetch'));
      p.set({ oldDiagramEditor: false });
      await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
      await p.untilDrawn();
      expect(document.body.textContent).toContain('so you have the old one until you reload');
      p.drag(X, by(X, 0, 60));
      expect(await p.element('x')).toMatchObject({ x: 200, y: 260 });
    });

    it('that is also so when it cannot open the project at all', async () => {
      rs.spyOn(console, 'error').mockImplementation(() => {});
      const p = await Person.open('svg', PROJECT);
      rs.spyOn(DiagramDocument, 'open').mockImplementation(() => {
        throw new WebAssembly.RuntimeError('memory access out of bounds');
      });
      p.set({ oldDiagramEditor: false });
      await p.untilDrawn();
      expect(document.body.textContent).toContain('so you have the old one until you reload');
    });
  });

  it('says that it loads, until it is drawn', async () => {
    const p = await Person.open('svg', PROJECT);
    const says = (): string | undefined => p.root.querySelector('[class*="diagramLoads"]')?.textContent ?? undefined;
    expect(says()).toBeUndefined();
    const { loadEngine: load } = newDiagramEditor;
    let go!: () => void;
    const line = new Promise<void>((resolve) => (go = resolve));
    rs.spyOn(newDiagramEditor, 'loadEngine').mockImplementation(() => line.then(load));
    await p.ask();
    expect(says()).toBe('Loading model');
    expect(p.surface()).toBeNull();
    go();
    await p.turn('scene');
    expect(says()).toBeUndefined();
  });

  it('goes on paper as the engine draws it: what the window shows, with its results and warnings', async () => {
    const project = JSON.parse(JSON.stringify(PROJECT).replace('no such thing', '3')) as typeof PROJECT;
    const p = await Person.open('scene', project);
    p.wheel(NOTHING, { x: 30, y: -40 });
    const ops = [{ type: 'setUnits' as const, payload: { ident: 'x', units: 'no such ((' } }];
    act(() => {
      void p.controller.enqueueModelEdit({ label: 'u', buildPatch: () => ({ models: [{ name: 'main', ops }] }) });
    });
    await p.settled();
    const { x, y, zoom } = p.window();
    expect([p.results(), p.warnings()]).toEqual([9, 1]);
    const paper = p.surface()!.previousElementSibling!;
    expect(paper.childNodes).toHaveLength(0);
    fireEvent(window, new Event('beforeprint'));
    const svg = paper.querySelector('svg')!;
    const box = p.root.querySelector('.simlin-canvas')!;
    expect(svg.getAttribute('viewBox')).toBe([-x, -y, box.clientWidth / zoom, box.clientHeight / zoom].join(' '));
    expect(svg.getAttribute('style')).toBeNull();
    expect(new Set([...svg.querySelectorAll('text')].map((text) => text.textContent))).toEqual(
      new Set([...p.names().keys()]),
    );
    expect(svg.querySelectorAll('path[stroke="#2299dd"]')).toHaveLength(9);
    expect(svg.querySelectorAll(':scope > circle')).toHaveLength(1);
    fireEvent(window, new Event('afterprint'));
    expect(paper.childNodes).toHaveLength(0);
  });

  it('tells a screen reader what is in the diagram, as it changes', async () => {
    const p = await Person.open('scene', PROJECT);
    const told = (): string[] =>
      [...p.root.querySelectorAll('ul[aria-label="In this diagram"] li')].map((li) => li.textContent!);
    await p.settled();
    expect(told().sort()).toEqual([
      'A, stock',
      'B, stock',
      'C, stock',
      'f, flow',
      'h, flow',
      'm, module',
      'x, variable',
      'y, variable',
      'z, variable',
    ]);
    p.click(X);
    p.key('Delete');
    await p.settled();
    expect(told()).not.toContain('x, variable');
    expect(p.surface()!.getAttribute('aria-hidden')).toBe('true');
  });

  describe('opening', () => {
    const at = (view: Partial<JsonView>, elements = [aux(1, 'a', 100, 100), aux(2, 'b', 300, 200)]): JsonProject =>
      ({
        name: 'windows',
        simSpecs: { startTime: 0, endTime: 1 },
        models: [
          {
            name: 'main',
            stocks: [],
            flows: [],
            auxiliaries: ['a', 'b'].map((name) => ({ name, equation: '1' })),
            views: [{ elements, ...view }],
          },
        ],
      }) as unknown as JsonProject;
    const size = { width: 1000, height: 1000 };
    // What each case comes to is what the SVG canvas makes of it.
    for (const [what, view, over] of [
      ['V8: with no window stored, in the middle', {}, {}],
      [
        'V8: stored for another size, at the same part of this one',
        { viewBox: { x: 40, y: 90, width: 500, height: 400 } },
        {},
      ],
      ['V8: as it was stored', { viewBox: { x: 40, y: 90, ...size }, zoom: 1.5 }, {}],
      ['V9: far out of sight, in the middle', { viewBox: { x: -9000, y: 90, ...size } }, {}],
      [
        'V9: far out of sight, where the host carried it',
        { viewBox: { x: 0, y: 0, ...size } },
        { initialViewport: { viewBox: { x: -9000, y: 90, ...size }, zoom: 1 } },
      ],
      ['V5: with a zoom that cannot be, at 1', { viewBox: { x: 40, y: 90, ...size }, zoom: 200 }, {}],
      ['V9: empty', { elements: [], viewBox: { x: 40, y: 90, ...size } }, {}],
    ] as const) {
      it(what, async () => {
        const opened = async (canvas: 'svg' | 'scene'): Promise<unknown> => {
          const project = at(view as Partial<JsonView>);
          const p = await Person.open(canvas, project, over as object);
          await p.settled();
          const { viewBox, zoom } = p.controller.getView()!;
          Person.leave();
          return { viewBox, zoom };
        };
        const painted = await opened('scene');
        expect(painted).toEqual(await opened('svg'));
        expect((painted as { viewBox: object }).viewBox).toMatchObject(size);
      });
    }
  });

  it('P7: a double click on an alias`s name renames what it stands for', async () => {
    const p = await Person.open('scene', PROJECT);
    // The alias is at 600, 300, with its name to the right of it.
    p.doubleClick({ x: 615, y: 302 });
    expect(p.naming()).toBe('y');
    await p.name('why');
    expect(await p.element(9)).toMatchObject({ type: 'aux', name: 'why' });
    expect(await p.element(12)).toMatchObject({ type: 'alias', aliasOfUid: 9 });
    expect((await p.project()).models[0].auxiliaries.map(({ name }) => name).sort()).toEqual(['why', 'x', 'z']);
  });

  it('P13: the wheel`s button pans', async () => {
    const p = await Person.open('scene', PROJECT);
    p.drag(Y, by(Y, 50, 20), { button: 1 });
    expect(p.windows).toEqual([{ x: 50, y: 20, zoom: 1 }]);
    expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    expect(p.selections).toEqual([]);
  });

  describe('is painted again', () => {
    const size = (p: Person): number[] => {
      const { width, height } = p.surface() as HTMLCanvasElement;
      return [width, height];
    };
    /** Holds that an event on something has the diagram painted once more, and that nothing else does. */
    const again = (p: Person, from: EventTarget, name: string): void => {
      p.frame();
      const paints = p.paints();
      p.frame();
      expect(p.paints()).toBe(paints);
      from.dispatchEvent(new Event(name));
      p.frame();
      expect(p.paints()).toBe(paints + 1);
    };

    it('D3: when a font has come, which it asks for', async () => {
      const asked = new Map<string, () => void>();
      const load = (font: string): Promise<void> => new Promise((come) => asked.set(font, come));
      const fonts = Object.assign(new EventTarget(), { load });
      Object.defineProperty(document, 'fonts', { configurable: true, value: fonts });
      const p = await Person.open('scene', PROJECT);
      again(p, fonts, 'loadingdone');
      // What names, and what groups, are written in.
      expect([...asked.keys()].map((font) => font.slice(0, font.indexOf(',')))).toEqual([
        "300 12px 'Roboto'",
        "500 12px 'Roboto'",
      ]);
      for (const come of asked.values()) {
        const paints = p.paints();
        come();
        await Promise.resolve();
        p.frame();
        expect(p.paints()).toBe(paints + 1);
      }
      delete (document as unknown as Record<string, unknown>).fonts;
    });

    it('D15: when the browser took what was painted, or the page is seen again', async () => {
      const p = await Person.open('scene', PROJECT);
      again(p, p.surface()!, 'contextrestored');
      again(p, document, 'visibilitychange');
    });

    it('D15: as fine as the screen it is on, and again on another', async () => {
      const screens: Array<{ query: string; listeners: EventTarget }> = [];
      const matchMedia = (query: string): EventTarget => {
        const listeners = new EventTarget();
        screens.push({ query, listeners });
        return listeners;
      };
      Object.defineProperty(window, 'matchMedia', { configurable: true, value: matchMedia });
      const ratio = rs.spyOn(window, 'devicePixelRatio', 'get').mockReturnValue(2);
      const p = await Person.open('scene', PROJECT);
      expect(size(p)).toEqual([2000, 2000]);
      for (const [from, to] of [
        [2, 1.5],
        [1.5, 1],
      ]) {
        ratio.mockReturnValue(to);
        const { query, listeners } = screens[screens.length - 1];
        expect(query).toBe(`(resolution: ${from}dppx)`);
        again(p, listeners, 'change');
        expect(size(p)).toEqual([1000 * to, 1000 * to]);
      }
      delete (window as unknown as Record<string, unknown>).matchMedia;
    });
  });

  for (const [what, held, reach] of [
    ['a mouse', {}, 4],
    ['a pen', { pen: true }, 8],
    ['a finger', { touch: true }, 22],
  ] as const) {
    it(`P4: ${what} is on what is within ${reach} pixels of it, at any zoom`, async () => {
      const p = await Person.open('scene', PROJECT);
      // There is nothing else above y, whose circle has a radius of 9.
      for (const zoom of [1, 2]) {
        p.controller.setViewport('main', { viewBox: { x: 0, y: 0, width: 1000, height: 1000 }, zoom });
        await p.settled();
        for (const [off, on] of [
          [reach - 1, true],
          [reach + 1, false],
        ] as const) {
          p.click({ x: Y.x * zoom, y: (Y.y - 9) * zoom - off }, held);
          expect(p.names().get('y')!.selected, `${off} off at ${zoom}`).toBe(on);
          p.click(NOTHING, held);
        }
      }
    });
  }

  it('P7: two clicks far apart in time are not a double click', async () => {
    const p = await Person.open('scene', PROJECT);
    const { x, y } = p.names().get('y')!;
    const label = { x: x + 2, y: y - 2 };
    p.click(label);
    p.clock.tick(600);
    p.click(label);
    expect(p.naming()).toBeUndefined();
    p.click(label);
    expect(p.naming()).toBe('y');
  });

  describe('a name being typed', () => {
    const label = (p: Person, name: string): Spot => {
      const { x, y } = p.names().get(name)!;
      return { x: x + 2, y: y - 2 };
    };
    /** Opens x's name, or makes an element and opens its first one, and types without finishing. */
    const typed = async (p: Person, what: 'a name' | 'a first name', text = 'typed'): Promise<void> => {
      if (what === 'a name') {
        p.doubleClick(label(p, 'x'));
      } else {
        // It stays in hand after the first.
        if (!p.hasTool('Variable')) {
          p.tool('Variable');
        }
        p.click(NOTHING);
      }
      await p.type(text);
      expect(p.naming()).toBe(text);
    };
    const names = async (p: Person, model = 0): Promise<string[]> =>
      (await p.project()).models[model].auxiliaries.map(({ name }) => name).sort();
    const with_ = { 'a name': ['typed', 'y', 'z'], 'a first name': ['typed', 'x', 'y', 'z'] } as const;

    for (const what of ['a name', 'a first name'] as const) {
      for (const [where, go] of [
        ['the menu', (p: Person) => p.button('Menu')],
        ['the search box', (p: Person) => p.search('y')],
        ['the zoom', (p: Person) => p.button('Zoom In')],
        ['another tool', (p: Person) => p.tool('Stock')],
        ['Undo`s neighbour, the errors', (p: Person) => p.clickOn(p.root.querySelector('[class*="status"]')!)],
      ] as const) {
        it(`${what} is finished by a click on ${where}, which also does what it does`, async () => {
          const p = await Person.open('scene', PROJECT);
          await typed(p, what);
          go(p);
          expect(p.naming()).toBeUndefined();
          expect(p.names().has('typed')).toBe(true);
          expect(await names(p)).toEqual(with_[what]);
        });
      }

      it(`${what} is what Undo takes back, and Redo gives again`, async () => {
        const p = await Person.open('scene', PROJECT);
        p.drag(Y, by(Y, 30, 0));
        await p.settled();
        await typed(p, what);
        p.button('Undo');
        expect(p.naming()).toBeUndefined();
        await p.settled();
        expect(await names(p)).toEqual(['x', 'y', 'z']);
        expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
        expect(await p.elements()).toHaveLength(12);
        p.button('Redo');
        await p.settled();
        expect(await names(p)).toEqual(with_[what]);
        expect(p.names().has('typed')).toBe(true);
      });

      it(`${what} is kept when the setting is turned off`, async () => {
        const p = await Person.open('scene', PROJECT);
        await typed(p, what);
        await p.turn('svg');
        expect(p.names().has('typed')).toBe(true);
        expect(await names(p)).toEqual(with_[what]);
      });

      it(`${what} is kept in its own model by the Back button`, async () => {
        const p = await Person.open('scene', PROJECT);
        p.doubleClick(M);
        await p.settled();
        if (what === 'a name') {
          p.doubleClick(label(p, 'inner'));
        } else {
          p.tool('Variable');
          p.click(NOTHING);
        }
        await p.type('typed');
        p.button('Back');
        await p.settled();
        const project = await p.project();
        const child = project.models.find(({ name }) => name === 'child')!;
        expect(child.auxiliaries.map(({ name }) => name).sort()).toEqual(
          what === 'a name' ? ['typed'] : ['inner', 'typed'],
        );
        expect(await names(p)).toEqual(['x', 'y', 'z']);
      });
    }

    it('leaves the panel it was opened beside as it is, for the click that finished it', async () => {
      const p = await Person.open('scene', PROJECT);
      await typed(p, 'a name');
      expect(p.details()).toBeDefined();
      p.clickOn(p.root.querySelector<HTMLElement>('[data-simlin-details-slot] [contenteditable="true"]')!);
      expect(p.naming()).toBeUndefined();
      expect(p.details()).toBeDefined();
      expect(p.selections).toEqual([['x']]);
      expect(p.root.querySelector('[data-simlin-details-slot]')!.contains(document.activeElement)).toBe(true);
    });

    // A browser may leave the keyboard where it is on a click (Safari does, on
    // a button), and so may a screen reader.
    for (const [what, click] of [
      ['Back', (p: Person) => [...p.root.querySelectorAll('button')].find((b) => b.ariaLabel === 'Back')],
      [
        'the first of the models` names',
        (p: Person) => p.root.querySelector('[class*="breadcrumb"] button, button[class*="segment"]'),
      ],
    ] as const) {
      it(`is kept in its own model by ${what} when that does not take the keyboard`, async () => {
        const p = await Person.open('scene', PROJECT);
        p.doubleClick(M);
        await p.settled();
        p.doubleClick(label(p, 'inner'));
        await p.type('typed');
        const found = click(p)!;
        act(() => {
          fireEvent.click(found);
        });
        p.frame();
        await p.settled();
        expect(p.names().has('A')).toBe(true);
        const child = (await p.project()).models.find(({ name }) => name === 'child')!;
        expect(child.auxiliaries.map(({ name }) => name)).toEqual(['typed']);
      });
    }

    // An input method takes Enter for what it offers, and Escape to give that
    // up. Safari says so by the key's code alone: it ends the composition first.
    // https://www.w3.org/TR/uievents/#determine-keydown-keyup-keyCode
    for (const [browser, composing] of [
      ['most browsers', { isComposing: true }],
      ['Safari', { keyCode: 229 }],
    ] as const) {
      it(`is not done or given up by a key of an input method in ${browser}`, async () => {
        const p = await Person.open('scene', PROJECT);
        await typed(p, 'a name');
        for (const key of ['Enter', 'Escape']) {
          act(() => void fireEvent.keyDown(document.activeElement!, { key, ...composing }));
          expect(p.naming()).toBe('typed');
        }
        p.enter();
        expect(p.naming()).toBeUndefined();
        expect(await names(p)).toEqual(['typed', 'y', 'z']);
      });
    }

    it('stays open when it is the window that loses the keyboard', async () => {
      const p = await Person.open('scene', PROJECT);
      await typed(p, 'a name');
      // The browser says so, and the field is still the active element.
      act(() => {
        fireEvent.blur(document.activeElement!);
      });
      expect(p.naming()).toBe('typed');
    });

    it('that is taken stays open to be put right, and gives way to an edit, with the element as it was drawn', async () => {
      const p = await Person.open('scene', PROJECT);
      const taken = async (): Promise<void> => {
        await typed(p, 'a first name', 'X');
        p.button('Zoom In');
        expect(p.naming()).toBe('X');
        expect(p.root.querySelector('[role="alert"]')!.textContent).toBe("A variable named 'X' already exists");
      };
      p.drag(Y, by(Y, 30, 0));
      await p.settled();
      await taken();
      p.button('Undo');
      expect(p.naming()).toBeUndefined();
      expect(await names(p)).toEqual(['x', 'y', 'z']);
      expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });

      await taken();
      p.search('z');
      p.button('Delete');
      expect(p.naming()).toBeUndefined();
      expect(await names(p)).toEqual(['New Variable', 'x', 'y']);
    });

    it('that is taken gets the keyboard back by a press on the diagram, and can be given up', async () => {
      const p = await Person.open('scene', PROJECT);
      await typed(p, 'a first name', 'X');
      const field = document.activeElement;
      const search = p.root.querySelector<HTMLElement>('input[role="combobox"]')!;
      p.clickOn(search);
      expect(document.activeElement).toBe(search);
      p.click({ x: 300, y: 700 });
      expect(p.naming()).toBe('X');
      expect(document.activeElement).toBe(field);
      p.escape();
      expect(p.naming()).toBeUndefined();
      expect(await names(p)).toEqual(['x', 'y', 'z']);
    });

    // Its element is a person's work even when its name could not be given, and
    // the menu is the way out of the project.
    for (const [where, go] of [
      ['the menu is opened', (p: Person) => p.button('Menu')],
      [
        'a model is opened from its panel',
        (p: Person) => {
          p.search('m');
          expect(p.naming()).toBe('X');
          p.button('Open Model');
        },
      ],
    ] as const) {
      it(`that is taken is let go when ${where}, and its new element is kept`, async () => {
        const p = await Person.open('scene', PROJECT);
        await typed(p, 'a first name', 'X');
        go(p);
        expect(p.naming()).toBeUndefined();
        await p.settled();
        expect(await names(p)).toEqual(['New Variable', 'x', 'y', 'z']);
      });
    }

    // The browser asks before a page with something unsaved is closed.
    it('is unsaved while it differs, and so is an element that waits for its first one', async () => {
      const said: boolean[] = [];
      const p = await Person.open('scene', PROJECT, { onUnsaved: (unsaved) => said.push(unsaved) });
      p.doubleClick(label(p, 'x'));
      expect(said).toEqual([]);
      await p.type('w');
      expect(said).toEqual([true]);
      await p.type('x');
      expect(said).toEqual([true, false]);
      await p.type('w');
      p.escape();
      expect(said).toEqual([true, false, true, false]);

      p.tool('Flow');
      p.drag(NOTHING, by(NOTHING, 100, 0));
      expect(p.naming()).toBe('New Flow');
      expect(said).toHaveLength(5);
      p.enter();
      expect(said).toHaveLength(5);
      await p.settled();
      expect(said).toEqual([true, false, true, false, true, false]);
    });

    it('is saved when the project is left', async () => {
      for (const [what, name] of [
        ['a name', 'typed'],
        ['a first name', 'New Variable'],
      ] as const) {
        let closed: Promise<boolean> | undefined;
        const p = await Person.open('scene', PROJECT, { onClose: (end) => (closed = end) });
        // One that is refused leaves the element as it was drawn.
        await typed(p, what, what === 'a name' ? 'typed' : 'X');
        p.leaveEditor();
        expect(await closed).toBe(true);
        expect(p.saves[p.saves.length - 1].models[0].auxiliaries.map((aux) => aux.name)).toContain(name);
        Person.leave();
      }
    });

    it('opened and left as it was stands in the way of nothing', async () => {
      const p = await Person.open('scene', PROJECT);
      p.drag(Y, by(Y, 30, 0));
      await p.settled();
      p.button('Undo');
      await p.settled();
      p.doubleClick(label(p, 'x'));
      p.button('Redo');
      await p.settled();
      expect(p.naming()).toBeUndefined();
      expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
    });

    it('goes with its flow when the stock it was drawn from is deleted, which gives the flow a cloud', async () => {
      const p = await Person.open('scene', PROJECT);
      p.tool('Flow');
      p.drag(B, { x: 420, y: 60 });
      await p.type('waits');
      p.search('B');
      p.button('Delete');
      await p.settled();
      const elements = await p.elements();
      const flow = elements.find((el) => named(el) === 'waits') as unknown as {
        points: Array<{ attachedToUid: number }>;
      };
      const kinds = new Map(elements.map(({ uid, type }) => [uid, type]));
      expect(
        flow.points
          .map(({ attachedToUid }) => attachedToUid)
          .filter((uid) => uid !== undefined)
          .map((uid) => kinds.get(uid)),
      ).toEqual(['cloud', 'cloud']);
      expect((await p.project()).models[0].flows.map(({ name }) => name)).toEqual(['f', 'h', 'waits']);
      expect(p.names().has('New Flow')).toBe(false);
    });
  });

  it('H2: mounts twice, as React`s strict mode has it, and leaves nothing behind', async () => {
    const listens: Array<readonly [EventTarget, string, unknown]> = [];
    for (const target of [document, window]) {
      const [add, remove] = [target.addEventListener.bind(target), target.removeEventListener.bind(target)];
      rs.spyOn(target, 'addEventListener').mockImplementation((type: string, listener: unknown, options?: unknown) => {
        listens.push([target, type, listener]);
        add(type, listener as EventListener, options as boolean);
      });
      rs.spyOn(target, 'removeEventListener').mockImplementation(
        (type: string, listener: unknown, options?: unknown) => {
          const at = listens.findIndex(([t, e, l]) => t === target && e === type && l === listener);
          listens.splice(at, at === -1 ? 0 : 1);
          remove(type, listener as EventListener, options as boolean);
        },
      );
    }
    const [opened, closed] = [rs.spyOn(DiagramDocument, 'open'), rs.spyOn(DiagramDocument.prototype, 'dispose')];
    const p = await Person.open('scene', PROJECT, {}, true);
    p.drag(Y, by(Y, 30, 0));
    expect(await p.element('y')).toMatchObject({ x: 480, y: 200 });
    // Left in the middle of a coast, with the host not yet told.
    p.press(NOTHING, { shift: true });
    for (let i = 1; i < 4; i++) {
      p.move(by(NOTHING, 20 * i, 0), { shift: true });
    }
    p.release(by(NOTHING, 60, 0), { shift: true });
    const follow = rs.spyOn(DiagramSession.prototype, 'follow');
    const live = p.surface()!;
    p.leaveEditor();
    // React listens to this one for as long as there is a page.
    expect(listens.map(([, type]) => type).filter((type) => type !== 'selectionchange')).toEqual([]);
    const paints = p.paints();
    expect(opened.mock.results.length).toBe(closed.mock.calls.length);
    p.clock.flush();
    fireEvent.wheel(live, { deltaY: 10 });
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(follow).not.toHaveBeenCalled();
    expect(p.paints()).toBe(paints);
  });
});
