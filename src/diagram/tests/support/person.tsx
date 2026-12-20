// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/**
 * A person at the Editor, on either canvas: what their hands do, what they see
 * on the diagram, and what is saved. The engine is real; only its answers can
 * be held back, or an edit refused.
 *
 * jsdom lays nothing out, so on the SVG canvas a press has to be given the node
 * it lands on (`nodeOf`), where a browser finds it; the painted canvas has one
 * node, and finds what is under a point itself. Both are given the same points.
 */

import * as React from 'react';
import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { Editor as SlateEditor, Transforms } from 'slate';
import { ELEMENT_TO_NODE } from 'slate-dom';
import { expect, rs } from '@rstest/core';

import type { JsonProject, JsonProjectPatch, JsonViewElement } from '@simlin/engine';
import type { DiagramDocument, Drag } from '@simlin/engine/diagram-document';

import { Editor, type EditorProps } from '../../Editor';
import { ProjectController, type EngineApi } from '../../project-controller';
import type { Picture } from '../../scene-canvas/picture';
import { DiagramSession } from '../../scene-canvas/session';
import { installCanvasPolyfills, installFakeClock, triggerResize, type FakeClock } from '../canvas-gesture-harness';
import { recordedContext, RecordedPath, type RecordedContext } from './recorded-context';
import { installWaits } from './waits';

export type CanvasKind = 'svg' | 'scene';

export interface Place {
  readonly x: number;
  readonly y: number;
}
export type Part = 'body' | 'label' | 'arrowhead' | 'source' | 'pipe';
export interface Spot extends Place {
  /** What is there: an element's name or uid. */
  readonly on?: string | number;
  readonly part?: Part;
}
export interface Held {
  readonly shift?: boolean;
  readonly command?: boolean;
  readonly touch?: boolean;
  readonly pen?: boolean;
  readonly finger?: number;
  /** The mouse's button, when it is not the first: 1 is the wheel, 2 the right one. */
  readonly button?: number;
}

/** What is drawn of a name. */
export interface Seen {
  readonly x: number;
  readonly y: number;
  readonly selected: boolean;
}

/** What the painted canvas's session keeps to itself. */
interface Inside {
  readonly picture: Picture;
  readonly drag: Drag | undefined;
  readonly modelName: string;
  readonly disposed: boolean;
  readonly document: DiagramDocument | undefined;
}

const SIZE = 1000;
const round = (n: number): number => Math.round(n * 1e6) / 1e6 + 0;
// Each colour is its own name, so what is painted says which it is.
const TOKENS = ['black', 'white', 'selected', 'target-good', 'target-bad', 'indicator-warning', 'drag-selection'];

export class Person {
  readonly saves: JsonProject[] = [];
  readonly patches: JsonProjectPatch[] = [];
  readonly errors: string[] = [];
  readonly selections: string[][] = [];
  readonly windows: Array<{ x: number; y: number; zoom: number }> = [];
  readonly controller: ProjectController;
  readonly root: HTMLElement;
  readonly clock: FakeClock;
  private readonly waits: ReturnType<typeof installWaits>;
  /** While set, the engine takes no edit. */
  private waiting: Promise<void> | undefined;
  private refusals = 0;
  private session: DiagramSession | undefined;
  /** Whether the window is a hand's to move, of which the host has not been told yet. */
  private moving = false;
  /** How many times what is drawn was held to what the engine draws afresh. */
  checks = 0;
  private readonly painted: RecordedContext;
  private readonly rerender: (over: Partial<EditorProps>) => void;
  private at: { target: Element; x: number; y: number } | undefined;

  private constructor(
    public canvas: CanvasKind,
    parts: Pick<Person, 'controller' | 'root' | 'clock'> & {
      waits: ReturnType<typeof installWaits>;
      painted: RecordedContext;
      rerender: (over: Partial<EditorProps>) => void;
    },
  ) {
    this.controller = parts.controller;
    this.root = parts.root;
    this.clock = parts.clock;
    this.waits = parts.waits;
    this.painted = parts.painted;
    this.rerender = parts.rerender;
  }

  static async open(
    canvas: CanvasKind,
    project: JsonProject,
    over: Partial<EditorProps> = {},
    strict = false,
  ): Promise<Person> {
    installCanvasPolyfills();
    if (typeof (globalThis as { Path2D?: unknown }).Path2D !== 'function') {
      (globalThis as { Path2D?: unknown }).Path2D = RecordedPath;
    }
    for (const side of ['clientWidth', 'clientHeight'] as const) {
      rs.spyOn(Element.prototype, side, 'get').mockReturnValue(SIZE);
    }
    const painted = recordedContext();
    rs.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(painted.ctx as never);
    const tokens = document.createElement('style');
    tokens.textContent = `.simlin-canvas { ${TOKENS.map((name) => `--color-${name}: ${name};`).join(' ')} }`;
    document.head.append(tokens);
    const clock = installFakeClock();
    const waits = installWaits();

    let controller: ProjectController | undefined;
    const openProject = ProjectController.prototype.openInitialProject;
    const meet = (opening: ProjectController): void => {
      controller = opening;
    };
    rs.spyOn(ProjectController.prototype, 'openInitialProject').mockImplementation(function (this: ProjectController) {
      meet(this);
      return openProject.call(this);
    });
    let person: Person | undefined;
    const props = (more: Partial<EditorProps>): EditorProps =>
      ({
        inputFormat: 'json',
        initialProjectJson: JSON.stringify(project),
        initialProjectVersion: 1,
        name: 'test',
        moduleCreationEnabled: true,
        oldDiagramEditor: canvas === 'svg',
        onSave: (saved: { data: string }, version: number) => {
          person?.saves.push(JSON.parse(saved.data) as JsonProject);
          return Promise.resolve(version + 1);
        },
        onSelectionChanged: (idents: string[]) => person?.selections.push(idents),
        onViewportChange: (_model: string, { viewBox, zoom }: { viewBox: Place; zoom: number }) => {
          if (person !== undefined) {
            person.windows.push({ x: viewBox.x, y: viewBox.y, zoom });
            person.moving = false;
          }
        },
        ...over,
        ...more,
      }) as unknown as EditorProps;
    let session: DiagramSession | undefined;
    const inside = DiagramSession.prototype as unknown as { redraw: (document: DiagramDocument) => void };
    const { redraw } = inside;
    const join = (opened: DiagramSession): void => {
      session = opened;
      if (person !== undefined) {
        person.session = opened;
      }
    };
    rs.spyOn(inside, 'redraw').mockImplementation(function (this: unknown, document) {
      join(this as DiagramSession);
      redraw.call(this, document);
    });
    const wrapper = strict ? React.StrictMode : undefined;
    const result = render(<Editor {...props({})} />, { wrapper });
    await act(async () => {
      await controller!.whenIdle();
    });
    person = new Person(canvas, {
      controller: controller!,
      root: result.container,
      clock,
      waits,
      painted,
      rerender: (more) => act(() => result.rerender(<Editor {...props(more)} />)),
    });
    await person.controller.query((engine) => person.slow(engine));
    await person.untilDrawn();
    person.session = session;
    person.windows.length = 0;
    return person;
  }

  /** The Editor goes from the page. */
  leaveEditor(): void {
    cleanup();
  }

  static leave(): void {
    cleanup();
    document.head.querySelectorAll('style').forEach((style) => style.remove());
    rs.restoreAllMocks();
  }

  private slow(engine: EngineApi): Promise<void> {
    const apply = engine.applyPatch.bind(engine);
    engine.applyPatch = async (patch, options) => {
      await this.waiting;
      if (this.refusals > 0) {
        this.refusals--;
        throw new Error('refused');
      }
      const windowOnly = patch.models?.every((m) => m.ops.every((op) => op.type === 'upsertView'));
      if (this.canvas === 'scene' ? !windowOnly : true) {
        this.patches.push(patch);
      }
      return apply(patch, options);
    };
    return Promise.resolve();
  }

  /** Waits for the canvas, which the painted one opens after a moment. */
  async untilDrawn(): Promise<void> {
    for (let i = 0; i < 200 && this.surface() === null; i++) {
      await act(() => new Promise((resolve) => setTimeout(resolve, 10)));
    }
    if (this.surface() === null) {
      throw new Error('no canvas appeared');
    }
    // A browser reports the size of what it begins to observe.
    triggerResize(SIZE, SIZE);
    this.frame();
  }

  surface(): Element | null {
    return this.root.querySelector(this.canvas === 'svg' ? 'svg.simlin-canvas' : '.simlin-canvas canvas');
  }

  /** The pointer moves with no button down: it was let go where the page did not see. */
  hover(to: Place): void {
    act(() => {
      fireEvent.pointerMove(this.surface()!, {
        pointerId: 1,
        pointerType: 'mouse',
        buttons: 0,
        clientX: to.x,
        clientY: to.y,
      });
    });
    this.frame();
  }

  // --- the engine

  /** Holds the engine back until what is returned is called. */
  holdEngine(): () => void {
    let release!: () => void;
    this.waiting = new Promise((resolve) => {
      release = () => {
        this.waiting = undefined;
        resolve();
      };
    });
    return release;
  }

  refuseNext(): void {
    this.refusals = 1;
  }

  /** Waits until nothing is on its way. */
  async settled(): Promise<void> {
    await act(async () => {
      await this.controller.whenIdle();
      // The canvas hears of it in a microtask of its own.
      await Promise.resolve();
    });
    this.frame();
    // What is shown is the window the controller has, whoever moved it.
    if (!this.moving) {
      const { viewBox, zoom } = this.controller.getView()!;
      expect(this.window()).toEqual({ x: round(viewBox.x), y: round(viewBox.y), zoom });
    }
  }

  /** The window as it is shown. */
  window(): { x: number; y: number; zoom: number } {
    if (this.canvas === 'scene') {
      const { scale, x, y } = this.painted.transform();
      return { x: round(x / scale), y: round(y / scale), zoom: scale };
    }
    const [zoom, , , , x, y] = this.root
      .querySelector('svg.simlin-canvas > g[transform]')!
      .getAttribute('transform')!
      .match(/-?[\d.]+(e-?\d+)?/g)!
      .map(Number);
    return { x: round(x / zoom), y: round(y / zoom), zoom };
  }

  /** The project as the engine has it. */
  async project(): Promise<JsonProject> {
    await this.settled();
    const json = await this.controller.query((engine) => engine.serializeJson());
    return JSON.parse(json!) as JsonProject;
  }

  async elements(): Promise<JsonViewElement[]> {
    return (await this.project()).models[0].views![0].elements;
  }

  async element(on: string | number): Promise<JsonViewElement | undefined> {
    return (await this.elements()).find((el) => (typeof on === 'number' ? el.uid === on : named(el) === on));
  }

  // --- what is seen

  /**
   * One frame of the screen. On the painted canvas, what is drawn when nothing
   * is dragged is held to what the engine draws afresh of the same project, so
   * every step of every test is a check of that.
   */
  frame(ms = 16): void {
    this.clock.frame(ms);
    const session = this.session as unknown as Inside | undefined;
    if (session?.document !== undefined && !session.disposed && session.drag === undefined) {
      expect([...session.picture.elements()]).toEqual(session.document.scene(session.modelName).elements);
      this.checks++;
    }
  }

  /** How many lines of results are drawn. */
  results(): number {
    return this.canvas === 'svg'
      ? this.root.querySelectorAll('svg.simlin-canvas .simlin-sparkline-line').length
      : this.painted.marks().filter(({ op, style }) => op === 'stroke' && style === '#2299dd').length;
  }

  /** Nothing is done for as long as it takes the editor to notice, after which the window is told of. */
  rest(): void {
    this.clock.tick(250);
    act(() => this.waits.pass(250));
    this.frame();
  }

  /** How often the painted canvas was painted. */
  paints(): number {
    return this.painted.times();
  }

  /** The names on the diagram, where they are, on the canvas. An alias has its variable's, which is drawn first. */
  names(): Map<string, Seen> {
    const out = new Map<string, Seen>();
    const see = (name: string, seen: Seen): void => {
      if (!out.has(name)) {
        out.set(name, seen);
      }
    };
    if (this.canvas === 'svg') {
      for (const text of this.root.querySelectorAll('svg.simlin-canvas g text')) {
        const lines = [...text.querySelectorAll('tspan')];
        const name = (lines.length > 0 ? lines : [text]).map((line) => line.textContent).join(' ');
        const first = lines[0] ?? text;
        see(name, {
          x: Number(first.getAttribute('x')),
          y: Number(text.getAttribute('y') ?? first.getAttribute('y')),
          selected: text.closest('.simlin-selected') !== null,
        });
      }
      return out;
    }
    for (const { op, args, style } of this.painted.marks()) {
      if (op === 'fillText') {
        const [name, x, y] = args as [string, number, number];
        see(name, { x, y, selected: style === 'selected' });
      }
    }
    return out;
  }

  selectedNames(): string[] {
    return [...this.names()].filter(([, { selected }]) => selected).map(([name]) => name);
  }

  /** Whether a drop is offered as allowed, or as refused. */
  offered(): 'allowed' | 'refused' | undefined {
    if (this.canvas === 'svg') {
      const html = this.root.querySelector('svg.simlin-canvas')!;
      return html.querySelector('[class*="targetGood"]')
        ? 'allowed'
        : html.querySelector('[class*="targetBad"]')
          ? 'refused'
          : undefined;
    }
    const styles = this.painted.marks().map(({ style }) => style);
    return styles.includes('target-good') ? 'allowed' : styles.includes('target-bad') ? 'refused' : undefined;
  }

  selectionBox(): boolean {
    return this.canvas === 'svg'
      ? this.root.querySelector('rect.dragRectOverlay') !== null
      : this.painted.marks().some(({ style }) => style === 'drag-selection');
  }

  warnings(): number {
    return this.canvas === 'svg'
      ? this.root.querySelectorAll('svg.simlin-canvas .errorIndicator').length
      : this.painted.marks().filter(({ style }) => style === 'indicator-warning').length;
  }

  /** The variable the details panel is open on. */
  details(): string | undefined {
    const panel = this.root.querySelector('[data-simlin-details-slot]');
    return panel?.textContent === '' ? undefined : (panel?.textContent ?? undefined);
  }

  // --- the hands

  private nodeOf(spot: Spot): Element {
    const surface = this.surface()!;
    if (this.canvas === 'scene' || spot.on === undefined) {
      return surface;
    }
    const part = spot.part ?? 'body';
    const groups = [...surface.querySelectorAll('g[class*="simlin-"]')];
    const { viewBox, zoom } = this.controller.getView()!;
    const [atX, atY] = [spot.x / zoom - viewBox.x, spot.y / zoom - viewBox.y];
    const near = (el: Element, x: string, y: string): boolean =>
      Math.hypot(Number(el.getAttribute(x)) - atX, Number(el.getAttribute(y)) - atY) < 30;
    if (typeof spot.on === 'number') {
      // What has no name is found by where it is: a cloud, an alias, a link.
      const cloud = [...surface.querySelectorAll('.simlin-cloud')];
      const link = [...surface.querySelectorAll('.simlin-connector')];
      const found =
        part === 'arrowhead'
          ? surface.querySelector('.simlin-arrowhead-link')
          : part === 'pipe'
            ? link[0]
            : (groups.find((g) => [...g.querySelectorAll('circle')].some((c) => near(c, 'cx', 'cy'))) ??
              cloud.find((c) => {
                const [x, y] = c
                  .getAttribute('transform')!
                  .match(/-?[\d.]+/g)!
                  .slice(-2)
                  .map(Number);
                return Math.hypot(x + 13 - atX, y + 13 - atY) < 40;
              }));
      if (found === undefined || found === null) {
        throw new Error(`nothing at ${JSON.stringify(spot)}`);
      }
      return found;
    }
    const group = groups.find(
      (g) =>
        !g.classList.contains('simlin-alias') &&
        [...g.querySelectorAll('text')].some(
          (text) =>
            ([...text.querySelectorAll('tspan')].map((t) => t.textContent).join(' ') || text.textContent) === spot.on,
        ),
    );
    if (group === undefined) {
      throw new Error(`no '${spot.on}' on the diagram`);
    }
    const node = {
      // A flow has two circles: the grip at its source, and its valve.
      body: () => [...group.querySelectorAll('circle')].find((c) => near(c, 'cx', 'cy')) ?? group.querySelector('rect'),
      label: () => group.querySelector('text'),
      arrowhead: () => group.querySelector('.simlin-arrowhead-flow'),
      // The grip is the first path of the flow, before its pipe.
      source: () => group.querySelector('circle, rect'),
      pipe: () => group.querySelector('.simlin-outer, .simlin-outer-selected'),
    }[part]();
    if (node === null) {
      throw new Error(`'${spot.on}' has no ${part}`);
    }
    return node;
  }

  private send(
    what: 'pointerDown' | 'pointerMove' | 'pointerUp' | 'pointerCancel',
    target: Element,
    p: Place,
    h: Held,
  ): void {
    const up = what === 'pointerUp' || what === 'pointerCancel';
    // These can pan, or pinch; and so can any drag while the project waits to be
    // opened again, when there is nothing to take hold of.
    const waits = this.session !== undefined && (this.session as unknown as Inside).document === undefined;
    this.moving ||= h.shift === true || h.touch === true || h.button === 1 || waits;
    act(() => {
      fireEvent[what](target, {
        pointerId: h.finger ?? 1,
        pointerType: h.touch ? 'touch' : h.pen ? 'pen' : 'mouse',
        isPrimary: (h.finger ?? 1) === 1,
        button: h.button ?? 0,
        buttons: up ? 0 : [1, 4, 2][h.button ?? 0],
        clientX: p.x,
        clientY: p.y,
        shiftKey: h.shift ?? false,
        metaKey: h.command ?? false,
      });
    });
    this.frame();
  }

  press(spot: Spot, held: Held = {}): void {
    const target = this.nodeOf(spot);
    this.at = { target, x: spot.x, y: spot.y };
    this.send('pointerDown', target, spot, held);
  }

  move(to: Place, held: Held = {}): void {
    this.clock.tick(20);
    // A captured pointer's events go to the canvas; a label holds its own.
    const target = this.at!.target.closest('text') ?? this.surface()!;
    this.send('pointerMove', this.canvas === 'svg' ? target : this.surface()!, to, held);
  }

  release(at: Place, held: Held = {}): void {
    const { target } = this.at!;
    const own = this.canvas === 'svg' && target.isConnected && (target.closest('text') ?? undefined);
    this.send('pointerUp', own || this.surface()!, at, held);
  }

  cancel(at: Place, held: Held = {}): void {
    this.send('pointerCancel', this.surface()!, at, held);
  }

  click(spot: Spot, held: Held = {}): void {
    this.press(spot, held);
    this.release(spot, held);
  }

  doubleClick(spot: Spot): void {
    this.click(spot);
    this.click(spot);
    if (this.canvas === 'svg') {
      act(() => {
        fireEvent.doubleClick(this.nodeOf(spot));
      });
    }
    this.frame();
  }

  /** Drags by way of a point on the way, and stands still before letting go. */
  drag(from: Spot, to: Place, held: Held = {}): void {
    this.press(from, held);
    this.move({ x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 }, held);
    this.move(to, held);
    this.clock.tick(100);
    this.release(to, held);
  }

  wheel(at: Place, by: { x?: number; y?: number; zoom?: boolean }): void {
    this.moving = true;
    act(() => {
      fireEvent.wheel(this.surface()!, {
        deltaX: by.x ?? 0,
        deltaY: by.y ?? 0,
        clientX: at.x,
        clientY: at.y,
        ctrlKey: by.zoom ?? false,
      });
    });
    this.frame();
  }

  resize(width: number, height: number): void {
    rs.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(width);
    rs.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(height);
    triggerResize(width, height);
    this.frame();
  }

  key(key: string, held: Held = {}, target: Element = this.root.querySelector('.simlin-canvas')!): void {
    act(() => {
      fireEvent.keyDown(target, { key, code: key, shiftKey: held.shift, ctrlKey: held.command });
      fireEvent.keyUp(target, { key, code: key, shiftKey: held.shift, ctrlKey: held.command });
    });
    this.frame();
  }

  /** Clicks something beside the diagram. It takes the keyboard, as it does in a browser, unless it says not to. */
  clickOn(found: HTMLElement): void {
    act(() => {
      fireEvent.pointerDown(found);
      if (fireEvent.mouseDown(found)) {
        (found.closest<HTMLElement>('button, input, [contenteditable="true"], [tabindex]') ?? found).focus();
      }
      fireEvent.pointerUp(found);
      fireEvent.mouseUp(found);
      fireEvent.click(found);
    });
    this.frame();
  }

  button(label: string): void {
    const found = [...this.root.querySelectorAll('button')].find(
      (b) => (b.getAttribute('aria-label') ?? b.textContent) === label,
    );
    if (found === undefined) {
      throw new Error(`no button '${label}'`);
    }
    this.clickOn(found);
  }

  tool(name: 'Stock' | 'Flow' | 'Variable' | 'Link' | 'Module'): void {
    if (this.root.querySelector(`button[aria-label="${name}"]`) === null) {
      this.button('hide or show editor tools');
    }
    this.button(name);
  }

  hasTool(name: string): boolean {
    return this.root.querySelector(`button[aria-label="${name}"].actionButtonSelected`) !== null;
  }

  set(over: Partial<EditorProps>): void {
    this.rerender(over);
    this.frame();
  }

  /** Turns the new diagram editor on or off, and waits until it is there. */
  async turn(canvas: CanvasKind): Promise<void> {
    this.rerender({ oldDiagramEditor: canvas === 'svg' });
    this.canvas = canvas;
    if (canvas === 'svg') {
      this.session = undefined;
    }
    await this.untilDrawn();
  }

  /** Turns the new diagram editor on while an edit is on its way, and gives it all the time it could want. */
  async ask(): Promise<void> {
    this.rerender({ oldDiagramEditor: false });
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    this.frame();
  }

  /** Types into the search box, and takes the first thing it offers. */
  search(text: string): void {
    const box = this.root.querySelector<HTMLElement>('input[role="combobox"]')!;
    this.clickOn(box);
    act(() => {
      fireEvent.change(box, { target: { value: text } });
    });
    for (const key of ['ArrowDown', 'Enter']) {
      act(() => {
        fireEvent.keyDown(box, { key });
      });
    }
    this.frame();
  }

  // --- names

  private field(): HTMLElement | null {
    return this.root.querySelector(
      this.canvas === 'svg' ? '.editableLabel [contenteditable]' : 'textarea[aria-label="Name"]',
    );
  }

  /** The text of the name editor, when one is open. */
  naming(): string | undefined {
    const field = this.field();
    return field === null
      ? undefined
      : field instanceof HTMLTextAreaElement
        ? field.value
        : [...field.querySelectorAll('[data-slate-node="element"]')].map((line) => line.textContent).join('\n');
  }

  refusal(): string | undefined {
    return (
      this.field()?.closest('div[style]')?.parentElement?.querySelector('[role="alert"]')?.textContent ?? undefined
    );
  }

  async type(text: string): Promise<void> {
    const field = this.field()!;
    if (field instanceof HTMLTextAreaElement) {
      act(() => {
        fireEvent.change(field, { target: { value: text } });
      });
      return;
    }
    // jsdom has no text input for Slate to hear: typed into its editor, over
    // what is selected, which is all of the name.
    const editor = ELEMENT_TO_NODE.get(field) as unknown as SlateEditor;
    await act(async () => {
      SlateEditor.deleteFragment(editor);
      text.split('\n').forEach((line, i) => {
        if (i > 0) {
          SlateEditor.insertBreak(editor);
        }
        Transforms.insertText(editor, line);
      });
      await Promise.resolve();
    });
  }

  /** Types a name into the open editor, and Enter. */
  async name(text: string): Promise<void> {
    await this.type(text);
    this.enter();
  }

  enter(): void {
    this.key('Enter', {}, this.field()!);
  }

  escape(): void {
    this.key('Escape', {}, this.field() ?? undefined);
  }
}

export function named(el: JsonViewElement): string | undefined {
  return 'name' in el ? el.name : undefined;
}
