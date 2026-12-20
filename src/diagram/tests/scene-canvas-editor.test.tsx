// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * The life of a diagram in the Editor: how it opens, what is seen when it cannot
 * be drawn, what a screen reader is told, how near is on something, what becomes
 * of a name being typed, and that nothing is left behind. What a person can do
 * on it is in diagram-behaviours.test.tsx.
 */

import { describe, it, expect, beforeAll, beforeEach, afterEach, rs } from '@rstest/core';

import { act, fireEvent } from '@testing-library/react';

import type { JsonProject, JsonView } from '@simlin/engine';
import { DiagramDocument } from '@simlin/engine/diagram-document';

import * as painter from '../scene-canvas/open';
import { DiagramSession } from '../scene-canvas/session';
import { aux, B, by, M, NOTHING, PROJECT, X, Y } from './support/behaviour-project';
import { loadEngine } from './support/engine';
import { named, Person, type Place } from './support/person';

describe('the diagram in the Editor', () => {
  beforeAll(async () => {
    await loadEngine();
  });
  afterEach(() => Person.leave());

  describe('when the engine on this thread breaks down', () => {
    const notice = (p: Person): HTMLElement | null => p.root.querySelector('[class*="persistentNotice"]');
    const breaks = (): never => {
      throw new WebAssembly.RuntimeError('unreachable');
    };
    /** Waits until something is so. */
    const until = async (is: () => boolean): Promise<void> => {
      for (let i = 0; i < 200 && !is(); i++) {
        await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
      }
      expect(is()).toBe(true);
    };
    beforeEach(() => void rs.spyOn(console, 'error').mockImplementation(() => {}));

    it('and it cannot be drawn again, that is said in its place, with what was not done, and an undo brings it back', async () => {
      const p = await Person.open(PROJECT);
      const go = p.holdEngine();
      p.drag(Y, by(Y, 30, 0));
      p.click(X);
      const scene = rs.spyOn(DiagramDocument.prototype, 'scene').mockImplementation(breaks);
      p.key('Delete');
      // Whether the project can be opened again shows once the edit is through.
      expect(notice(p)).toBeNull();
      go();
      await until(() => notice(p) !== null);
      expect(p.surface()).toBeNull();
      expect(notice(p)!.textContent).toContain('The diagram cannot be shown');
      // The drag landed, and the Delete did not.
      expect(notice(p)!.textContent).toContain('The last thing you did in it was not done. Everything before it is ');
      expect(p.hasButton('hide or show editor tools')).toBe(false);
      await act(() => p.controller.whenIdle());
      expect(notice(p)!.textContent).toContain(
        'Everything before it is saved. If your last change brought this about, undo it.',
      );
      expect(p.saves[p.saves.length - 1].models[0].views![0].elements).toContainEqual(
        expect.objectContaining({ name: 'y', x: 480 }),
      );

      // Nothing is asked of the diagram that is gone.
      p.search('B');
      p.key('Delete', {}, p.root.firstElementChild!);
      expect(document.body.textContent).toContain('Nothing can be deleted while the diagram is not shown');

      // It is not tried again on what it could not draw.
      scene.mockClear();
      p.controller.setViewport('main', { viewBox: { x: 0, y: 0, width: 1000, height: 1000 }, zoom: 1 });
      await act(() => p.controller.whenIdle());
      expect(scene).not.toHaveBeenCalled();

      scene.mockRestore();
      p.button('Undo');
      await until(() => p.surface() !== null);
      await p.untilDrawn();
      expect(notice(p)).toBeNull();
      expect(p.names().has('x')).toBe(true);
      p.drag(Y, by(Y, 0, 40));
      expect(await p.element('y')).toMatchObject({ x: 450, y: 240 });
    });

    it('when the project is opened, the panels, the search and saving go on without it', async () => {
      rs.spyOn(DiagramDocument, 'open').mockImplementation(breaks);
      const reloads: string[] = [];
      const p = await Person.openUndrawn(PROJECT, { onReload: () => reloads.push('reload') });
      await until(() => notice(p) !== null);
      expect(notice(p)!.textContent).toContain('All your work is saved. Reload to try again.');
      p.search('y');
      expect(p.details()).toContain('Equation');
      p.button('Delete');
      expect(document.body.textContent).toContain('Nothing can be deleted while the diagram is not shown');
      const go = p.holdEngine();
      const ops = [{ type: 'setEquation' as const, payload: { ident: 'y', equation: '7' } }];
      act(() => {
        void p.controller.enqueueModelEdit({ label: 'eq', buildPatch: () => ({ models: [{ name: 'main', ops }] }) });
      });
      expect(notice(p)!.textContent).toContain('All your work is being saved.');
      expect(notice(p)!.querySelector('button')).toBeNull();
      go();
      await act(() => p.controller.whenIdle());
      expect(p.saves[p.saves.length - 1].models[0].auxiliaries).toContainEqual(
        expect.objectContaining({ name: 'y', equation: '7' }),
      );
      act(() => notice(p)!.querySelector('button')!.click());
      expect(reloads).toEqual(['reload']);
    });

    it('over and over without a press, it says so once, in the notice', async () => {
      const p = await Person.open(PROJECT);
      rs.spyOn(DiagramDocument.prototype, 'hitTest').mockImplementation(breaks);
      for (let i = 0; i < 9 && p.surface() !== null; i++) {
        p.hover(by(Y, i, 0));
      }
      await until(() => notice(p) !== null);
      expect(notice(p)!.textContent).toContain('All your work is saved. Reload to try again.');
      expect(document.body.textContent).not.toContain('Something went wrong');
    });

    it('with a new element`s name half typed, the element is made under it, and one undo takes it back', async () => {
      const p = await Person.open(PROJECT);
      p.tool('Variable');
      p.click(NOTHING);
      p.type('price');
      rs.spyOn(DiagramDocument.prototype, 'hitTest').mockImplementationOnce(breaks);
      p.hover({ x: 700, y: 700 });
      expect(p.naming()).toBeUndefined();
      await p.settled();
      expect(p.names().has('price')).toBe(true);
      expect((await p.project()).models[0].auxiliaries.map(({ name }) => name)).toContain('price');
      expect(document.body.textContent).not.toContain('Something went wrong');
      expect(p.patches).toHaveLength(1);
      p.button('Undo');
      await p.settled();
      expect(p.names().has('price')).toBe(false);
      expect(p.hasButton('Undo') && p.controller.canUndo()).toBe(false);
    });

    it('for good with a name half typed, the new element is saved all the same', async () => {
      const p = await Person.open(PROJECT);
      p.tool('Variable');
      p.click(NOTHING);
      p.type('price');
      rs.spyOn(DiagramDocument.prototype, 'scene').mockImplementation(breaks);
      rs.spyOn(DiagramDocument.prototype, 'hitTest').mockImplementation(breaks);
      p.hover({ x: 700, y: 700 });
      await until(() => notice(p) !== null);
      await act(() => p.controller.whenIdle());
      expect(p.saves[p.saves.length - 1].models[0].auxiliaries).toHaveLength(4);
      // It is there, and its name is not what was typed.
      expect(notice(p)!.textContent).toContain(
        'The last thing you did in it was not done. Everything before it is saved.',
      );
    });

    it('or cannot be loaded, that is said too', async () => {
      rs.spyOn(painter, 'loadEngine').mockRejectedValue(new TypeError('Failed to fetch'));
      const p = await Person.openUndrawn(PROJECT);
      await until(() => notice(p) !== null);
      expect(notice(p)!.textContent).toContain('The diagram cannot be shown');
      expect(p.root.querySelector('[class*="diagramLoads"]')).toBeNull();
    });

    it('over one model, the others are drawn', async () => {
      const p = await Person.open(PROJECT);
      const { scene } = DiagramDocument.prototype;
      rs.spyOn(DiagramDocument.prototype, 'scene').mockImplementation(function (this: DiagramDocument, name) {
        return name === 'child' ? breaks() : scene.call(this, name);
      });
      p.doubleClick(M);
      await until(() => notice(p) !== null);
      p.button('Back');
      await until(() => p.surface() !== null);
      expect(notice(p)).toBeNull();
      await p.untilDrawn();
      expect(p.names().has('A')).toBe(true);
    });

    it('the project is opened again only once no edit is on its way, and nothing is made meanwhile', async () => {
      const p = await Person.open(PROJECT);
      const go = p.holdEngine();
      p.tool('Variable');
      p.click(NOTHING);
      p.name('first');
      rs.spyOn(DiagramDocument.prototype, 'hitTest').mockImplementationOnce(() => {
        throw new WebAssembly.RuntimeError('unreachable');
      });
      p.hover({ x: 700, y: 700 });
      // Nothing was asked of it that was not done.
      expect(document.body.textContent).not.toContain('Something went wrong');
      // Nor when the controller has something else to say meanwhile.
      p.wheel(NOTHING, { x: 1, y: 0 });
      p.rest();
      // It stays as it was seen, and takes nothing that would land beside it.
      expect(p.names().has('first')).toBe(true);
      p.click({ x: 900, y: 500 });
      expect(p.naming()).toBeUndefined();
      const window = p.window();
      p.drag(Y, by(Y, 0, 90));
      p.drag(Y, by(Y, 0, 90), { touch: true });
      expect(p.names().get('y')).toMatchObject({ x: 463, y: 203 });
      expect(p.window()).toEqual(window);

      go();
      await p.settled();
      expect(p.names().has('first')).toBe(true);
      p.click({ x: 900, y: 500 });
      p.name('second');
      await p.settled();
      const elements = await p.elements();
      expect(['first', 'second'].map((name) => elements.find((el) => named(el) === name)?.uid)).toEqual([22, 23]);
      expect(await p.element('y')).toMatchObject({ x: 450, y: 200 });
    });
  });

  it('says that it loads, until it is drawn', async () => {
    const { loadEngine: load } = painter;
    let go!: () => void;
    const line = new Promise<void>((resolve) => (go = resolve));
    rs.spyOn(painter, 'loadEngine').mockImplementation(() => line.then(load));
    const p = await Person.openUndrawn(PROJECT);
    const says = (): string | undefined => p.root.querySelector('[class*="diagramLoads"]')?.textContent ?? undefined;
    expect(says()).toBe('Loading model');
    expect(p.surface()).toBeNull();
    go();
    await p.untilDrawn();
    expect(says()).toBeUndefined();
  });

  it('goes on paper as the engine draws it: what the window shows, with its results and warnings', async () => {
    const project = JSON.parse(JSON.stringify(PROJECT).replace('no such thing', '3')) as typeof PROJECT;
    const p = await Person.open(project);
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
    const p = await Person.open(PROJECT);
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
    // The middle of the diagram is at 209.5, 150.
    for (const [what, view, over, seen] of [
      ['V8: with no window stored, in the middle', {}, {}, [290.5, 350, 1]],
      [
        // It was at 249.5, 240 of a window half as wide and 0.4 as high.
        'V8: stored for another size, at the same part of this one',
        { viewBox: { x: 40, y: 90, width: 500, height: 400 } },
        {},
        [289.5, 450, 1],
      ],
      ['V8: as it was stored', { viewBox: { x: 40, y: 90, ...size }, zoom: 1.5 }, {}, [40, 90, 1.5]],
      ['V9: far out of sight, in the middle', { viewBox: { x: -9000, y: 90, ...size } }, {}, [290.5, 350, 1]],
      [
        'V9: far out of sight, where the host carried it',
        { viewBox: { x: 0, y: 0, ...size } },
        { initialViewport: { viewBox: { x: -9000, y: 90, ...size }, zoom: 1 } },
        [-9000, 90, 1],
      ],
      ['V5: with a zoom that cannot be, at 1', { viewBox: { x: 40, y: 90, ...size }, zoom: 200 }, {}, [40, 90, 1]],
      ['V9: empty', { elements: [], viewBox: { x: 40, y: 90, ...size } }, {}, [40, 90, 1]],
    ] as const) {
      it(what, async () => {
        const p = await Person.open(at(view as Partial<JsonView>), over as object);
        await p.settled();
        const { viewBox, zoom } = p.controller.getView()!;
        expect(viewBox).toMatchObject(size);
        expect([viewBox.x, viewBox.y, zoom]).toEqual(seen);
        expect(p.window()).toEqual({ x: seen[0], y: seen[1], zoom: seen[2] });
      });
    }
  });

  it('P7: a double click on an alias`s name renames what it stands for', async () => {
    const p = await Person.open(PROJECT);
    // The alias is at 600, 300, with its name to the right of it.
    p.doubleClick({ x: 615, y: 302 });
    expect(p.naming()).toBe('y');
    p.name('why');
    expect(await p.element(9)).toMatchObject({ type: 'aux', name: 'why' });
    expect(await p.element(12)).toMatchObject({ type: 'alias', aliasOfUid: 9 });
    expect((await p.project()).models[0].auxiliaries.map(({ name }) => name).sort()).toEqual(['why', 'x', 'z']);
  });

  it('P15: the wheel`s button pans', async () => {
    const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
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
    const p = await Person.open(PROJECT);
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
    const label = (p: Person, name: string): Place => {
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
      p.type(text);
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
          const p = await Person.open(PROJECT);
          await typed(p, what);
          go(p);
          expect(p.naming()).toBeUndefined();
          expect(p.names().has('typed')).toBe(true);
          expect(await names(p)).toEqual(with_[what]);
        });
      }

      it(`${what} is what Undo takes back, and Redo gives again`, async () => {
        const p = await Person.open(PROJECT);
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

      it(`${what} is kept in its own model by the Back button`, async () => {
        const p = await Person.open(PROJECT);
        p.doubleClick(M);
        await p.settled();
        if (what === 'a name') {
          p.doubleClick(label(p, 'inner'));
        } else {
          p.tool('Variable');
          p.click(NOTHING);
        }
        p.type('typed');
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
      const p = await Person.open(PROJECT);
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
        const p = await Person.open(PROJECT);
        p.doubleClick(M);
        await p.settled();
        p.doubleClick(label(p, 'inner'));
        p.type('typed');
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
        const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
      await typed(p, 'a name');
      // The browser says so, and the field is still the active element.
      act(() => {
        fireEvent.blur(document.activeElement!);
      });
      expect(p.naming()).toBe('typed');
    });

    it('that is taken stays open to be put right, and gives way to an edit, with the element as it was drawn', async () => {
      const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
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
        const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT, { onUnsaved: (unsaved) => said.push(unsaved) });
      p.doubleClick(label(p, 'x'));
      expect(said).toEqual([]);
      p.type('w');
      expect(said).toEqual([true]);
      p.type('x');
      expect(said).toEqual([true, false]);
      p.type('w');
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
        const p = await Person.open(PROJECT, { onClose: (end) => (closed = end) });
        // One that is refused leaves the element as it was drawn.
        await typed(p, what, what === 'a name' ? 'typed' : 'X');
        p.leaveEditor();
        expect(await closed).toBe(true);
        expect(p.saves[p.saves.length - 1].models[0].auxiliaries.map((aux) => aux.name)).toContain(name);
        Person.leave();
      }
    });

    it('opened and left as it was stands in the way of nothing', async () => {
      const p = await Person.open(PROJECT);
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
      const p = await Person.open(PROJECT);
      p.tool('Flow');
      p.drag(B, { x: 420, y: 60 });
      p.type('waits');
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
    const p = await Person.open(PROJECT, {}, true);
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
    p.rest();
    expect(follow).not.toHaveBeenCalled();
    expect(p.paints()).toBe(paints);
  });
});
